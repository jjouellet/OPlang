//! The OPlang runtime. Generated programs link against this crate.
//!
//! Every OPlang value is immutable and lives in one arena per request, so every
//! generated Rust type is `Copy` and the arena is released in one step.
#![forbid(unsafe_code)]

/// Writes a line to the log. `eprintln!` would panic if nobody reads that any
/// more, and that is no reason to stop working.
macro_rules! log {
    ($($t:tt)*) => { $crate::write_line(std::io::stderr(), format_args!($($t)*)) };
}
/// The same for what a command says.
macro_rules! say {
    ($($t:tt)*) => { $crate::write_line(std::io::stdout(), format_args!($($t)*)) };
}
pub(crate) fn write_line(mut to: impl std::io::Write, line: std::fmt::Arguments) {
    // In one piece, so that nothing else ends up in the middle of it.
    let _ = to.write_all(harmless(format!("{line}\n")).as_bytes());
}
/// Some of it can be the words of a database, or of another server. What would tell a terminal
/// to do something, or what nobody sees, is written out, like `\u{1b}`.
fn harmless(line: String) -> String {
    if line.bytes().all(|b| matches!(b, b' '..=b'~' | b'\n' | b'\t')) {
        return line;
    }
    // Languages and emoji need some that nobody sees: two that join letters or keep them apart,
    // and those that pick how the one before is drawn.
    let odd = |c| c == '\r' || parse::unseen(c) && !matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}');
    line.chars().fold(String::with_capacity(line.len() + 16), |mut out, c| {
        if odd(c) { out.extend(c.escape_unicode()) } else { out.push(c) }
        out
    })
}
/// For the words of someone else in the middle of a line, so that they do not begin another one.
pub(crate) fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

mod address;
mod auth;
mod cage;
mod markup;
mod offline;
mod visits;
mod work;
mod crash;
mod db;
mod decimal;
mod file;
mod input;
#[cfg(feature = "jobs")]
mod jobs;
mod json;
mod kept;
mod key;
mod language;
mod limits;
mod live;
#[cfg(feature = "outside")]
mod mail;
mod map;
#[cfg(feature = "mysql")]
mod mysql;
#[cfg(test)]
mod noise;
#[cfg(feature = "outside")]
mod outside;
#[cfg_attr(not(feature = "outside"), allow(dead_code))]
mod parse;
mod password;
#[cfg(feature = "patterns")]
mod pattern;
#[cfg(feature = "programs")]
mod hold;
#[cfg(feature = "programs")]
mod programs;
mod reply;
#[cfg(feature = "rs256")]
mod rsa;
mod schema;
mod server;
mod settings;
mod steps;
#[cfg(debug_assertions)]
mod tables;
mod time;
#[cfg(feature = "tls")]
mod tls;
mod upload;
mod value;
mod visit;

pub use bumpalo::Bump;
pub use bumpalo::collections::String as Buf;
pub use bumpalo::collections::Vec as List;
pub use auth::Per;
pub use cage::{guest, Guest, READY_CHART, READY_EDITOR, READY_MAP};
pub use markup::markup;
pub use visits::Visits;
pub use db::*;
pub use crash::Made;
pub use steps::{ended, nothing, unlike, untrue, Seen, Sends, World};
pub use decimal::*;
pub use file::File;
pub use hyper::Method;
pub use password::Kept;
pub use input::*;
#[cfg(feature = "jobs")]
pub use jobs::{Days, Every, JOBS_TABLE};
pub use json::*;
pub use key::*;
pub use language::*;
pub use live::{Follow, Keys, Read, Write};
#[cfg(feature = "outside")]
pub use mail::MAIL_TABLE;
pub use map::*;
#[cfg(feature = "mysql")]
pub use mysql::{added, far, far_email, far_json, give, give_saved, new_uuid, small, Arg, Ask, Away, On, Part, Row as FarRow};
#[cfg(feature = "outside")]
pub use outside::{as_form, as_json, basic, HttpAnswer, Sent, Service};
#[cfg(feature = "patterns")]
pub use pattern::*;
#[cfg(feature = "programs")]
pub use programs::{Ended, More, Runs, Token, PROGRAMS_TABLE};
pub use reply::*;
#[cfg(feature = "rs256")]
pub use rsa::{in_private_key, PrivateKey};
pub use schema::*;
pub use server::*;
pub use settings::*;
pub use time::*;
pub use tokio_postgres::Row as DbRow;
pub use upload::*;
pub use value::*;
pub use visit::Signer;

/// A program without tables has no database, and nothing to get to one with.
#[cfg(not(feature = "tls"))]
mod tls {
    use tokio_postgres::{tls::NoTlsStream, Client, Config, Connection, Error, NoTls, Socket};

    #[derive(Clone)]
    pub struct Database {
        pub(crate) config: Config,
    }
    impl Database {
        pub(crate) fn none() -> Database {
            Database { config: Config::new() }
        }
        pub(crate) fn new(_: &str) -> Result<Database, String> {
            Err("this program has no tables, so it has no database".into())
        }
        pub(crate) async fn reach(&self) -> Result<(Client, Connection<Socket, NoTlsStream>), Error> {
            self.config.connect(NoTls).await
        }
        pub(crate) fn trouble(&self, e: &Error) -> String {
            crate::why(e)
        }
    }
}

use hyper::body::Incoming;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Everything one request can reach. Generated code only gets at it through
/// methods, and the compiler decides which of those a function may call.
pub struct Ctx<'a> {
    pub arena: &'a Bump,
    pub(crate) req: &'a Req,
    pub(crate) pool: &'a Rc<Pool>,
    pub(crate) tx: RefCell<Option<Tx>>,
    /// The same in the databases of other programs, with the number of each.
    #[cfg(feature = "mysql")]
    pub(crate) away: RefCell<Vec<(usize, mysql::Tx)>>,
    /// To set, if all goes well.
    pub(crate) cookies: RefCell<Vec<String>>,
    pub(crate) private: Cell<bool>,
    /// A form with files, which only its route reads.
    pub(crate) incoming: RefCell<Option<Incoming>>,
    /// The same once it is read, and the memory that it takes.
    pub(crate) late: OnceCell<bytes::Bytes>,
    pub(crate) room: RefCell<Option<limits::Room>>,
    /// The files that the route could answer with.
    pub(crate) sending: RefCell<Vec<upload::Sending>>,
    /// When the request has taken too long.
    pub(crate) until: Cell<tokio::time::Instant>,
    /// Set if how long the answer takes must not say what happened.
    pub(crate) steady: Cell<Option<Instant>>,
    /// Who is signed in, if the route looked, and with which session. Without one,
    /// this request ended it.
    pub(crate) user: Cell<Option<(Who, Option<[u8; 32]>)>>,
    /// How many mails this request has saved, and whether it has started a job.
    pub(crate) mails: Cell<u32>,
    /// Whether the page has parts that change by themselves, and what stands for all
    /// that is in it.
    pub(crate) live: Cell<bool>,
    /// The path of its route, as the program has it, if visits are counted.
    pub route: Cell<&'static str>,
    pub(crate) print: Cell<u64>,
    /// What it has read, if it is for someone who waits for changes, and
    /// what it has changed.
    pub(crate) read: RefCell<Option<live::Seen>>,
    pub(crate) wrote: RefCell<Vec<live::Change>>,
    /// Whether the answer depends on who asks, or on more than the address.
    pub(crate) mine: Cell<bool>,
    /// If this request makes an answer for others too, and if it has got one of those.
    pub(crate) making: RefCell<Option<kept::Making>>,
    pub(crate) kept: RefCell<Option<Arc<kept::Kept>>>,
    #[cfg(feature = "jobs")]
    pub(crate) started: Cell<bool>,
    /// The job that this is, if nobody has asked for anything.
    #[cfg(feature = "jobs")]
    pub(crate) job: Option<&'a jobs::Taken>,
    /// Whether a service signed this request.
    pub(crate) signed: Cell<bool>,
    /// Whether only some people may use this route.
    pub(crate) chosen: Cell<bool>,
    /// The last password this request hashed, and the hash. Without a password,
    /// it is one that nothing fits.
    pub(crate) made: RefCell<Option<(Option<String>, String)>>,
    budget: Cell<u64>,
    /// Since when this request has had its turn, which is what its loops may
    /// take time from.
    looping: Cell<Option<Instant>>,
    /// The number of turns left at which a loop looks at the clock again, how
    /// many turns that is from the look before, and when that was.
    next: Cell<u64>,
    stride: Cell<u64>,
    looked: Cell<Option<Instant>>,
}

/// Loop iterations one request may run before it is stopped.
const LOOP_BUDGET: u64 = 100_000_000;
/// How long loops may run without a pause. Until then, everyone else on the
/// same thread has to wait.
const LOOP_TIME: Duration = Duration::from_secs(5);
/// The same for a job. Only other jobs wait for that.
const JOB_LOOP_TIME: Duration = Duration::from_secs(60);

impl<'a> Ctx<'a> {
    pub(crate) fn new(arena: &'a Bump, req: &'a Req, pool: &'a Rc<Pool>) -> Self {
        Ctx {
            arena,
            req,
            pool,
            tx: RefCell::new(None),
            #[cfg(feature = "mysql")]
            away: RefCell::default(),
            cookies: RefCell::default(),
            private: Cell::new(false),
            incoming: RefCell::default(),
            late: OnceCell::new(),
            room: RefCell::default(),
            sending: RefCell::default(),
            until: Cell::new(tokio::time::Instant::now()),
            steady: Cell::new(None),
            user: Cell::new(None),
            mails: Cell::new(0),
            live: Cell::new(false),
            route: Cell::new(""),
            print: Cell::new(0),
            read: RefCell::default(),
            wrote: RefCell::default(),
            mine: Cell::new(false),
            making: RefCell::default(),
            kept: RefCell::default(),
            #[cfg(feature = "jobs")]
            started: Cell::new(false),
            #[cfg(feature = "jobs")]
            job: None,
            signed: Cell::new(false),
            chosen: Cell::new(false),
            made: RefCell::new(None),
            budget: Cell::new(LOOP_BUDGET),
            looping: Cell::new(None),
            next: Cell::new(u64::MAX),
            stride: Cell::new(1),
            looked: Cell::new(None),
        }
    }

    /// A part of the page changes by itself.
    pub fn live(&self) {
        self.live.set(true);
    }

    pub fn buf(&self) -> Buf<'a> {
        Buf::with_capacity_in(256, self.arena)
    }

    pub fn list<T>(&self) -> List<'a, T> {
        List::new_in(self.arena)
    }

    /// Called once per loop iteration, so no request can spin forever.
    #[inline]
    #[track_caller]
    pub fn tick(&self) {
        let left = self.budget.get().wrapping_sub(1);
        self.budget.set(left);
        // Looking at the clock costs more than most turns do.
        if left <= self.next.get() {
            self.look(left);
        }
    }
    /// Before something that can take this many steps at once.
    #[cfg(feature = "patterns")]
    #[track_caller]
    pub(crate) fn search(&self, steps: usize) {
        self.tick();
        if steps > 1000 {
            self.look(self.budget.get());
        }
    }
    #[cold]
    #[track_caller]
    fn look(&self, left: u64) {
        if left == 0 {
            panic!("loop budget exceeded");
        }
        let now = Instant::now();
        let start = self.looping.get().unwrap_or(now);
        let most = if self.at_work() { JOB_LOOP_TIME } else { LOOP_TIME };
        if now.duration_since(start) > most {
            panic!("a loop ran for more than {most:?}");
        }
        self.looping.set(Some(start));
        // Quick turns look again after twice as many, up to 256. Slow ones look
        // every time, or 255 of them could go by unseen.
        let quick = self.looked.replace(Some(now)).is_some_and(|last| now.duration_since(last) < Duration::from_millis(1));
        let stride = if quick { (self.stride.get() * 2).min(256) } else { 1 };
        self.stride.set(stride);
        self.next.set(left.saturating_sub(stride));
    }
    /// The request gets its turn, after others had theirs while it waited for
    /// something. The time of its loops counts from here, and not from the first
    /// look at the clock, which comes late when every turn of a loop is slow.
    pub(crate) fn paused(&self) {
        self.looping.set(Some(Instant::now()));
        self.next.set(u64::MAX);
        self.stride.set(1);
        self.looked.set(None);
    }

    /// Whether this request has told a service to do something. Nobody can undo
    /// that, so from then on it goes on to its end, and the program can save what
    /// came out of it. No limit of the server ends it any more, except the last
    /// ones for time and memory.
    pub(crate) fn sure(&self) -> bool {
        self.req.sure.as_ref().is_some_and(|sure| sure.get())
    }
    /// When there is no room for this request: ends it, unless it has to go on.
    pub(crate) fn busy(&self) -> Result<(), Stop> {
        if self.sure() { Ok(()) } else { Err(Stop::Busy) }
    }
    /// Whether this is a job. It gets more time, and connections that no visitor
    /// waits for.
    pub(crate) fn at_work(&self) -> bool {
        #[cfg(feature = "jobs")]
        return self.job.is_some();
        #[cfg(not(feature = "jobs"))]
        false
    }
    /// Once everything is saved: wakes those who go on with what this has left for
    /// them.
    pub(crate) fn pass_on(&self) {
        live::changed(&self.wrote.borrow());
        if self.mails.get() > 0 {
            MAILED.notify_one();
        }
        #[cfg(feature = "jobs")]
        if self.started.get() {
            jobs::STARTED.notify_one();
        }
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
        log!("[app] {}", message.escape_debug());
    }
}

/// Ends a text. It gives back the room that it did not need, as long as nothing
/// came into the arena after it. A page can have thousands of short ones.
pub fn done<'a>(mut o: Buf<'a>) -> &'a str {
    o.shrink_to_fit();
    o.into_bump_str()
}

/// Runs something that needs a request, without a server.
#[cfg(any(test, feature = "outside", feature = "programs"))]
pub(crate) fn alone<T>(f: impl FnOnce(&Ctx) -> T) -> T {
    let (parts, _) = hyper::Request::new(()).into_parts();
    let req = Req::new(parts, [127, 0, 0, 1].into(), None);
    let (arena, pool) = (Bump::new(), Pool::new(tls::Database::none(), 1, 0, 1, 0));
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

#[cfg(test)]
#[test]
fn what_a_terminal_gets() {
    let written = |s: &str| {
        let mut out = vec![];
        write_line(&mut out, format_args!("{s}"));
        String::from_utf8(out).unwrap()
    };
    // What people can read stays as it is, with accents and in any language.
    for fine in ["it's \"fine\"\n\tC:\\x", "caf\u{e9} cafe\u{301} \u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947} \u{65e5}\u{672c} \u{1f468}\u{200d}\u{1f467} \u{645}\u{6cc}\u{200c}\u{62e}"] {
        assert_eq!(written(fine), format!("{fine}\n"));
    }
    assert_eq!(written("a\u{1b}]0;x\u{7}\r\u{9b}2J \u{202e}b"), "a\\u{1b}]0;x\\u{7}\\u{d}\\u{9b}2J \\u{202e}b\n");
    assert_eq!(one_line("a\r\n[error] b"), "a  [error] b");
}
