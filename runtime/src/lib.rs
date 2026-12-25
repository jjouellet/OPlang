//! The OPlang runtime. Generated programs link against this crate.
//!
//! Every OPlang value is immutable and lives in one arena per request, so every
//! generated Rust type is `Copy` and the arena is released in one step.
#![forbid(unsafe_code)]

mod auth;
mod db;
mod decimal;
mod file;
mod input;
mod json;
mod language;
mod limits;
#[cfg(feature = "outside")]
mod mail;
mod map;
#[cfg(feature = "outside")]
mod outside;
#[cfg_attr(not(feature = "outside"), allow(dead_code))]
mod parse;
#[cfg(feature = "patterns")]
mod pattern;
mod reply;
mod server;
mod settings;
mod time;
mod upload;
mod value;
mod visit;

pub use auth::TOKENS_TABLE;
pub use bumpalo::Bump;
pub use bumpalo::collections::String as Buf;
pub use bumpalo::collections::Vec as List;
pub use db::*;
pub use decimal::*;
pub use file::File;
pub use hyper::Method;
pub use input::*;
pub use json::*;
pub use language::*;
#[cfg(feature = "outside")]
pub use mail::MAIL_TABLE;
pub use map::*;
#[cfg(feature = "outside")]
pub use outside::{as_form, as_json, basic, put_key, HttpAnswer, Sent, Service};
#[cfg(feature = "patterns")]
pub use pattern::*;
pub use reply::*;
pub use server::*;
pub use settings::*;
pub use time::*;
pub use tokio_postgres::Row as DbRow;
pub use upload::*;
pub use value::*;
pub use visit::Signer;

use hyper::body::Incoming;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Everything one request can reach. Generated code only gets at it through
/// methods, and the compiler decides which of those a function may call.
pub struct Ctx<'a> {
    pub arena: &'a Bump,
    pub(crate) req: &'a Req,
    pub(crate) pool: &'a Rc<Pool>,
    pub(crate) tx: RefCell<Option<Tx>>,
    /// To set, if all goes well.
    pub(crate) cookies: RefCell<Vec<String>>,
    pub(crate) private: Cell<bool>,
    /// A form with files, which only its route reads.
    pub(crate) incoming: RefCell<Option<Incoming>>,
    /// The same once it is read, and the memory that is counted for it.
    pub(crate) late: OnceCell<bytes::Bytes>,
    pub(crate) held: RefCell<(limits::Held, Option<auth::Place>)>,
    /// The file to answer with.
    pub(crate) sending: RefCell<Option<upload::Sending>>,
    /// When the request has taken too long.
    pub(crate) until: Cell<tokio::time::Instant>,
    /// Set if how long the answer takes must not say what happened.
    pub(crate) steady: Cell<Option<Instant>>,
    /// Whether there is new mail to send.
    pub(crate) mailed: Cell<bool>,
    /// Whether a service signed this request.
    pub(crate) signed: Cell<bool>,
    /// The last password this request hashed, and the hash.
    pub(crate) made: RefCell<Option<(String, String)>>,
    budget: Cell<u64>,
    /// When the loop that is running now was first looked at.
    looping: Cell<Option<Instant>>,
}

/// Loop iterations one request may run before it is stopped.
const LOOP_BUDGET: u64 = 100_000_000;
/// How long loops may run without a pause. Until then, everyone else on the
/// same thread has to wait.
const LOOP_TIME: Duration = Duration::from_secs(5);

impl<'a> Ctx<'a> {
    pub(crate) fn new(arena: &'a Bump, req: &'a Req, pool: &'a Rc<Pool>) -> Self {
        Ctx {
            arena,
            req,
            pool,
            tx: RefCell::new(None),
            cookies: RefCell::default(),
            private: Cell::new(false),
            incoming: RefCell::default(),
            late: OnceCell::new(),
            held: RefCell::default(),
            sending: RefCell::default(),
            until: Cell::new(tokio::time::Instant::now()),
            steady: Cell::new(None),
            mailed: Cell::new(false),
            signed: Cell::new(false),
            made: RefCell::new(None),
            budget: Cell::new(LOOP_BUDGET),
            looping: Cell::new(None),
        }
    }

    pub fn buf(&self) -> Buf<'a> {
        Buf::with_capacity_in(256, self.arena)
    }

    pub fn list<T>(&self) -> List<'a, T> {
        List::new_in(self.arena)
    }

    /// Called once per loop iteration, so no request can spin forever.
    #[inline]
    pub fn tick(&self) {
        let left = self.budget.get().wrapping_sub(1);
        self.budget.set(left);
        // Looking at the clock costs more than most turns do.
        if left.is_multiple_of(256) {
            self.look(left);
        }
    }
    /// Before something that can take this many steps at once.
    #[cfg(feature = "patterns")]
    pub(crate) fn search(&self, steps: usize) {
        self.tick();
        if steps > 1000 {
            self.look(self.budget.get());
        }
    }
    #[cold]
    fn look(&self, left: u64) {
        if left == 0 {
            panic!("loop budget exceeded");
        }
        let start = self.looping.get().unwrap_or_else(Instant::now);
        if start.elapsed() > LOOP_TIME {
            panic!("a loop ran for more than {LOOP_TIME:?}");
        }
        self.looping.set(Some(start));
    }
    /// The request had to wait for something, so others got their turn.
    pub(crate) fn paused(&self) {
        self.looping.set(None);
    }

    pub fn method(&self) -> &'a Method {
        match self.req.parts.method {
            Method::HEAD => &Method::GET,
            _ => &self.req.parts.method,
        }
    }

    /// Path segments, percent-decoded. "/" has none.
    pub fn path(&self) -> Result<&'a [&'a str], Stop> {
        let mut out = self.list();
        let path = self.req.parts.uri.path();
        for seg in path.trim_start_matches('/').split('/') {
            // Postgres text cannot hold NUL, so no such page can exist.
            out.push(decode(self.arena, seg, false).filter(|s| !s.contains('\0')).ok_or(Stop::NotFound)?);
        }
        if out.len() == 1 && out[0].is_empty() {
            out.clear();
        }
        Ok(out.into_bump_slice())
    }

    pub fn log(&self, message: &str) {
        // Control characters are escaped so a value cannot forge a log line.
        eprintln!("[app] {}", message.escape_debug());
    }
}

/// Ends a text. It gives back the room that it did not need, as long as nothing
/// came into the arena after it. A page can have thousands of short ones.
pub fn done<'a>(mut o: Buf<'a>) -> &'a str {
    o.shrink_to_fit();
    o.into_bump_str()
}

/// Runs something that needs a request, without a server.
pub(crate) fn alone<T>(f: impl FnOnce(&Ctx) -> T) -> T {
    let (parts, _) = hyper::Request::new(()).into_parts();
    let req = Req { parts, body: Default::default(), ip: [127, 0, 0, 1].into() };
    let (arena, pool) = (Bump::new(), Pool::new(tokio_postgres::Config::new(), 1, 0, 1));
    f(&Ctx::new(&arena, &req, &pool))
}
#[cfg(test)]
pub(crate) use alone as testing;

/// Why a request ended early. Only `Invalid` text is ever shown to the client.
#[derive(Debug)]
pub enum Stop {
    NotFound,
    Forbidden,
    SignIn,
    Conflict,
    Busy,
    Invalid(String),
    /// The status and text to answer.
    Refused(u16, &'static str),
    Internal(String),
}
