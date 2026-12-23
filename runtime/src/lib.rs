//! The OPlang runtime. Generated programs link against this crate.
//!
//! Every OPlang value is immutable and lives in one arena per request, so every
//! generated Rust type is `Copy` and the arena is released in one step.
#![forbid(unsafe_code)]

mod auth;
mod db;
mod server;
mod value;

pub use auth::*;
pub use bumpalo::Bump;
pub use bumpalo::collections::String as Buf;
pub use bumpalo::collections::Vec as List;
pub use db::*;
pub use hyper::Method;
pub use server::*;
pub use tokio_postgres::Row as DbRow;
pub use value::*;


use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Everything one request can reach. Generated code only gets at it through
/// methods, and the compiler decides which of those a function may call.
pub struct Ctx<'a> {
    pub arena: &'a Bump,
    pub(crate) req: &'a Req,
    pub(crate) pool: &'a Rc<Pool>,
    pub(crate) tx: RefCell<Option<Tx>>,
    pub(crate) cookie: RefCell<Option<String>>,
    pub(crate) private: Cell<bool>,
    budget: Cell<u64>,
}

/// Loop iterations one request may run before it is stopped.
const LOOP_BUDGET: u64 = 100_000_000;

impl<'a> Ctx<'a> {
    pub(crate) fn new(arena: &'a Bump, req: &'a Req, pool: &'a Rc<Pool>) -> Self {
        Ctx {
            arena,
            req,
            pool,
            tx: RefCell::new(None),
            cookie: RefCell::new(None),
            private: Cell::new(false),
            budget: Cell::new(LOOP_BUDGET),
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
        let left = self.budget.get();
        if left == 0 {
            panic!("loop budget exceeded");
        }
        self.budget.set(left - 1);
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

/// Why a request ended early. Only `Invalid` text is ever shown to the client.
#[derive(Debug)]
pub enum Stop {
    NotFound,
    Forbidden,
    SignIn,
    Conflict,
    Busy,
    Invalid(String),
    Internal(String),
}

#[derive(Clone, Copy)]
pub enum Reply<'a> {
    Page(&'a str),
    Json(&'a str),
    Redirect(&'a str),
    Error(u16, &'a str),
}
