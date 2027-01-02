//! HTTP/1.1 server: one single-threaded event loop per core. They share next to nothing: what
//! is counted for all of them, and the answers that are kept.
use crate::live::{Line, Seen};
use crate::limits::{address, divide, local, memory, outgoing, outgoing_kept, owner, share, tight, Held, Places, Room, Shares, MEMORY, PROXIES, SMALL};
use crate::file::{self, File, Part};
use crate::tls::Database;
use crate::upload::{Rest, Sending};
use crate::{Buf, Ctx, Kind, Needs, Pool, Reply, Settings, Stop, ToJson};
use bumpalo::Bump;
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, LazyLock, Once};
use std::task::{ready, Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream, UnixListener};
use tokio::sync::{watch, Notify, Semaphore};
use tokio::time::{sleep_until, timeout, timeout_at, Sleep};

const MAX_BODY: usize = 1 << 20;
/// Largest head of a request, and largest piece of an answer that goes out at once.
const PIECE: usize = 32 << 10;
pub(crate) const MAX_ARENA: usize = 64 << 20;
const KEEP_ARENA: usize = 1 << 20;
/// How long something may take to come in, and the speed in bytes a second that
/// gives it more time. A phone on a weak network sends about this much. Whoever
/// sends less runs out of time, so nobody keeps a place with a trickle. What has
/// come in is counted for each visitor, so being slow does not give anyone more
/// memory, only for longer.
const BODY_TIME: Duration = Duration::from_secs(15);
const SLOWEST: f64 = 8_192.0;
/// The longest that this many bytes may take to come in.
pub(crate) fn longest(bytes: usize) -> Duration {
    BODY_TIME + Duration::from_secs_f64(bytes as f64 / SLOWEST)
}
/// What visitors send, other than files.
static BODIES: Places = LazyLock::new(Default::default);
pub(crate) const REQUEST_TIME: Duration = Duration::from_secs(30);
/// Answers that must not say what happened take this long, or twice as long.
const STEADY: Duration = Duration::from_millis(300);
/// Arenas kept for reuse, per thread.
const KEEP_ARENAS: usize = 64;
/// Most connections each thread keeps open, if there may be that many files.
const CONNECTIONS: usize = 8192;
/// How long requests get to finish when the server stops. Docker waits 10 s, if
/// nobody says otherwise.
pub(crate) const STOP_TIME: Duration = Duration::from_secs(8);
/// How much longer for those that told a service to do something. It is as much
/// as any of them can have left.
pub(crate) const LAST_TIME: Duration = Duration::from_secs(70);

/// What the compiler generates for a program.
pub trait App: 'static {
    /// Its tables.
    const NEEDS: &'static Needs;
    /// Whether a query works out the day in a time zone.
    const ZONES: bool;
    /// All its styles, as one file.
    const STYLE: File = File { path: "/_op/style.css", kind: "text/css; charset=utf-8", version: "", data: b"" };
    /// Where to send people who need to sign in, if the app has such a page.
    const LOGIN: Option<&'static str>;
    /// The settings that have to be given, with a value for tests.
    const MADE_UP: &'static [(&'static str, &'static str)] = &[];
    /// Whether pages change by themselves, or have forms that our script sends.
    const SCRIPTED: bool = false;
    /// The tables that can change on pages that do so by themselves, if it has any.
    const LIVE: &'static [crate::live::Follow] = &[];
    /// The same for pages with our own script.
    const LIVE_POLICY: &'static str = "";
    /// The files in the folder `public`, in the order of their paths.
    const FILES: &'static [File] = &[];
    /// Scripts of others, which only run in a cage.
    const GUESTS: &'static [crate::cage::Guest] = &[];
    /// Where visits are counted.
    const VISITS: Option<crate::Visits> = None;
    /// Stands for this program, if it has a page for when there is no connection.
    const OFFLINE: Option<&'static str> = None;
    /// What browsers may do on a page of this site.
    const POLICY: &'static str = "default-src 'none'; style-src 'self'; img-src 'self' https:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
    /// Whether some address is written in full, as in a feed.
    const FULL: bool = false;
    /// How many patterns it looks for in text.
    const PATTERNS: usize = 0;
    /// Whether it sends mail.
    const MAIL: bool = false;
    /// Whether it calls services.
    const CALLS: bool = false;
    /// The names of its jobs, when those run that run by themselves, and what runs
    /// one of them. That gives why it should be tried again later, if it should.
    #[cfg(feature = "jobs")]
    const JOBS: &'static [&'static str] = &[];
    #[cfg(feature = "jobs")]
    fn schedules() -> Vec<(&'static str, crate::Every)> {
        vec![]
    }
    #[cfg(feature = "jobs")]
    fn job<'a>(_: &'a Ctx<'a>, _name: &str) -> impl Future<Output = Result<Option<&'a str>, Stop>> {
        async { Ok(None) }
    }
    /// Gives its settings their values.
    fn settings(_: &Settings) {}
    /// Gets the services that it calls ready.
    fn services(_: &Ctx) -> Result<(), String> {
        Ok(())
    }
    /// The programs of the server that its jobs start.
    #[cfg(feature = "programs")]
    const PROGRAMS: &'static [&'static crate::Runs] = &[];
    /// Says where each of those is, and what it gets.
    #[cfg(feature = "programs")]
    fn programs(_: &Ctx) -> Result<(), String> {
        Ok(())
    }
    /// What one of those gets just before it starts, for the row that the run is about.
    #[cfg(feature = "programs")]
    fn tokens<'a>(_: &'a Ctx<'a>, _program: &str, _whose: &'a str) -> impl Future<Output = Result<Vec<crate::Token<'a>>, Stop>> {
        async { Ok(vec![]) }
    }
    /// The databases of other programs that it uses, and the address of each.
    #[cfg(feature = "mysql")]
    const AWAY: &'static [crate::Away] = &[];
    #[cfg(feature = "mysql")]
    fn addresses() -> Vec<Option<crate::SecretKey<'static>>> {
        vec![]
    }
    fn handle<'a>(cx: &'a Ctx<'a>) -> impl Future<Output = Result<Reply<'a>, Stop>>;
    /// The program's own page for errors, if it has one.
    fn error_page<'a>(_: &'a Ctx<'a>, _status: i64, _message: &'a str) -> Option<Reply<'a>> {
        None
    }
    /// The tables that get their first rows from `first`, as SQL, and whether that asks for settings.
    const FIRST: &'static [&'static str] = &[];
    const FIRST_ASKS: bool = false;
    /// Adds what a new site starts with. Fails with the line that did not work, and why.
    fn first<'a>(_: &'a Ctx<'a>) -> impl Future<Output = Result<(), String>> {
        async { Ok(()) }
    }
    /// The names of its tests, and whether each of them opens pages. The program that
    /// goes online has none.
    const TESTS: &'static [(&'static str, bool)] = &[];
    /// Runs one of them. Fails with what is not as it should be.
    fn test<'a>(_: &'a Ctx<'a>, _n: usize, _: &mut Option<crate::World>) -> impl Future<Output = Result<(), String>> {
        async { Ok(()) }
    }
}

pub struct Req {
    pub(crate) parts: Parts,
    pub(crate) body: Bytes,
    pub(crate) ip: IpAddr,
    /// Only for requests that could do something that cannot be undone.
    pub(crate) sure: Option<Rc<Sure>>,
}
impl Req {
    pub(crate) fn new(parts: Parts, ip: IpAddr, sure: Option<Rc<Sure>>) -> Req {
        Req { parts, body: Bytes::new(), ip, sure }
    }
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.parts.headers.get(name)?.to_str().ok()
    }
    /// Whether a person sees the answer. All browsers ask for a page like this.
    fn person(&self) -> bool {
        self.header("accept").is_some_and(|a| a.contains("text/html"))
    }
    /// Browsers say where a request came from. Refuse writes from other sites.
    fn cross_site(&self) -> bool {
        if let Some(s) = self.header("sec-fetch-site") {
            return s != "same-origin" && s != "none";
        }
        let Some(from) = self.header("origin") else { return false };
        let Some((scheme, host)) = from.split_once("://") else { return true };
        // The proxy speaks HTTPS for us, so only OP_URL can say that it does. Then
        // a page that came without it is not ours, even with our name.
        let secure = crate::reply::SITE.get().is_some_and(|s| s.starts_with("https://"));
        Some(host) != self.header("host") || secure && !scheme.eq_ignore_ascii_case("https")
    }
    /// Whether a page of another site loads this, and nobody went there by a link.
    pub(crate) fn loaded_elsewhere(&self) -> bool {
        self.cross_site() && self.header("sec-fetch-dest") != Some("document")
    }
    /// Whom to count this request for, where each visitor has a limit.
    pub(crate) fn visitor(&self) -> IpAddr {
        // Each proxy notes at the end who called it. What is further to the
        // left came with the request, and can be made up.
        let all = self.parts.headers.get_all("x-forwarded-for").iter().rev();
        let mut callers = all.flat_map(|v| v.as_bytes().rsplit(|b| *b == b','));
        let Some(skip) = PROXIES.load(Relaxed).checked_sub(1) else {
            static HINT: Once = Once::new();
            if local(self.ip) && callers.next().is_some() {
                HINT.call_once(|| log!("[note] Requests come through a proxy, but OP_PROXIES is not set. Sign-in limits count all visitors as one until it is, usually to 1."));
            }
            return owner(self.ip);
        };
        let caller = callers.nth(skip).and_then(|c| address(std::str::from_utf8(c).ok()?));
        owner(caller.unwrap_or(self.ip))
    }
}

struct Worker {
    pool: Rc<Pool>,
    arenas: RefCell<Vec<Bump>>,
    /// Largest arena to keep for reuse.
    keep: usize,
    /// Connections of each visitor.
    guests: RefCell<Shares>,
    /// Set when the server stops. `stop` then wakes every connection.
    stopping: Cell<bool>,
    stop: Notify,
    /// How many requests have told a service to do something, and are not done.
    sure: Rc<Cell<usize>>,
}

/// A visitor's connection.
struct Guest(Rc<Worker>, IpAddr);
impl Drop for Guest {
    fn drop(&mut self) {
        self.0.guests.borrow_mut().leave(self.1, 1);
    }
}

type Out = Response<Answer>;

/// What is left of an answer. It goes out in pieces, because hyper copies what
/// it is about to send, and nobody counts that copy.
struct Answer {
    now: Bytes,
    /// What comes after that, if it is a large file.
    rest: Option<Box<Rest>>,
    /// What comes for as long as someone looks at a page.
    line: Option<Box<Line>>,
}
impl Body for Answer {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        let Answer { now, rest, line } = &mut *self;
        if let Some(l) = line {
            return l.poll(c).map(|said| said.map(|s| Ok(Frame::data(s))));
        }
        if let Some(r) = rest.as_mut().filter(|_| now.is_empty()) {
            match ready!(r.poll(c)) {
                Ok(piece) => *now = piece,
                // The browser knows how much should come, so it sees that this
                // is not all of it.
                Err(why) => {
                    log!("[error] a file broke off: {why:?}");
                    return Poll::Ready(Some(Err(std::io::ErrorKind::BrokenPipe.into())));
                }
            }
            if r.left.is_empty() {
                *rest = None;
            }
        }
        let n = now.len().min(PIECE);
        Poll::Ready((n > 0).then(|| Ok(Frame::data(now.split_to(n)))))
    }
    fn is_end_stream(&self) -> bool {
        self.now.is_empty() && self.rest.is_none() && self.line.is_none()
    }
    fn size_hint(&self) -> SizeHint {
        if self.line.is_some() {
            return SizeHint::default();
        }
        SizeHint::with_exact((self.now.len() + self.rest.as_ref().map_or(0, |r| r.left.len())) as u64)
    }
}

/// Whether a request has told a service to do something, such as taking money, and
/// whether it goes on without its visitor.
#[derive(Default)]
pub(crate) struct Sure {
    told: Cell<bool>,
    stays: Cell<bool>,
    /// How many of this thread do.
    all: Rc<Cell<usize>>,
}
impl Sure {
    pub(crate) fn new(all: &Rc<Cell<usize>>) -> Rc<Sure> {
        Rc::new(Sure { told: Cell::new(false), stays: Cell::new(false), all: all.clone() })
    }
    pub(crate) fn get(&self) -> bool {
        self.told.get()
    }
    #[cfg_attr(not(feature = "outside"), allow(dead_code))]
    pub(crate) fn set(&self) {
        self.told.set(true);
        self.stay();
    }
    /// From here on, a part of what it does cannot be undone.
    #[cfg_attr(not(any(feature = "outside", feature = "mysql")), allow(dead_code))]
    pub(crate) fn stay(&self) {
        if !self.stays.replace(true) {
            self.all.set(self.all.get() + 1);
        }
    }
}
impl Drop for Sure {
    fn drop(&mut self) {
        self.all.set(self.all.get() - usize::from(self.stays.get()));
    }
}

/// A request that changes something. When the visitor hangs up, it ends, and
/// everything it did is undone. But what it told a service to do cannot be
/// undone, and neither can what one of two databases has saved. So then it goes
/// on to its end, and the program can save the rest, such as a payment.
struct Lasting<F: Future + 'static> {
    work: Option<Pin<Box<F>>>,
    sure: Rc<Sure>,
}
impl<F: Future> Future for Lasting<F> {
    type Output = F::Output;
    fn poll(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<F::Output> {
        let Some(work) = &mut self.work else { return Poll::Pending };
        let out = ready!(work.as_mut().poll(c));
        self.work = None;
        Poll::Ready(out)
    }
}
impl<F: Future + 'static> Drop for Lasting<F> {
    fn drop(&mut self) {
        if let Some(work) = self.work.take().filter(|_| self.sure.stays.get()) {
            tokio::task::spawn_local(async move { drop(work.await) });
        }
    }
}

const SECURITY: [(HeaderName, &str); 3] = [
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
];
const NEVER: HeaderValue = HeaderValue::from_static("private, no-store");

fn respond(status: u16, kind: &'static str, policy: &'static str, body: Bytes) -> Out {
    let mut r = Response::new(Answer { now: body, rest: None, line: None });
    *r.status_mut() = hyper::StatusCode::from_u16(status).unwrap_or(hyper::StatusCode::INTERNAL_SERVER_ERROR);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(if kind == HTML { crate::live::policy(policy, false) } else { policy }));
    for (k, v) in SECURITY {
        h.insert(k, HeaderValue::from_static(v));
    }
    r
}

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";

/// Keeps a connection open for what will change.
fn listening<A: App>(line: Line) -> Out {
    let mut out = respond(200, EVENTS, A::POLICY, Bytes::new());
    out.body_mut().line = Some(Box::new(line));
    out.headers_mut().insert(header::CACHE_CONTROL, NEVER);
    out
}

/// Says what went wrong: to programs as JSON, and to people as a page, which
/// the program can have written itself.
fn failed<A: App>(req: &Req, pool: &Rc<Pool>, status: u16, message: &str) -> Out {
    let mut out = if !req.person() {
        let arena = Bump::new();
        let mut o = Buf::new_in(&arena);
        o.push_str("{\"error\":");
        message.json(&mut o, false);
        let _ = std::fmt::Write::write_fmt(&mut o, format_args!(",\"status\":{status}}}"));
        respond(status, JSON, A::POLICY, Bytes::copy_from_slice(o.as_bytes()))
    } else {
        own_page::<A>(req, pool, status, message).unwrap_or_else(|| {
            let arena = Bump::new();
            let mut o = Buf::new_in(&arena);
            o.push_str("<!doctype html><meta charset=\"utf-8\"><title>Error</title><p>");
            crate::esc(&mut o, message);
            respond(status, HTML, A::POLICY, Bytes::copy_from_slice(o.as_bytes()))
        })
    };
    out.headers_mut().insert(header::CACHE_CONTROL, NEVER);
    out
}
/// Has an arena of its own, because the one of the request can be full.
fn own_page<A: App>(req: &Req, pool: &Rc<Pool>, status: u16, message: &str) -> Option<Out> {
    if status == 503 || tight() {
        return None;
    }
    let arena = Bump::new();
    arena.set_allocation_limit(Some(MAX_ARENA));
    let cx = Ctx::new(&arena, req, pool);
    let message = arena.alloc_str(message);
    let page = catch_unwind(AssertUnwindSafe(|| A::error_page(&cx, status.into(), message))).ok()??;
    let text = outgoing(page.text, false, || req.visitor()).filter(|_| page.kind == Kind::Page)?;
    let mut out = respond(status, HTML, A::POLICY, text);
    if cx.live.get() {
        may_run::<A>(&mut out);
    }
    Some(out)
}
/// Lets our own script run on this page.
fn may_run<A: App>(out: &mut Out) {
    out.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(crate::live::policy(A::LIVE_POLICY, true)));
}

fn redirect<A: App>(status: u16, to: &str) -> Option<Out> {
    // `end_path` keeps this from happening. It would be another site.
    let to = HeaderValue::from_str(to).ok().filter(|_| !to.starts_with("//"))?;
    let mut r = respond(status, HTML, A::POLICY, Bytes::new());
    r.headers_mut().insert(header::LOCATION, to);
    Some(r)
}

/// Sends a file, or the part of it that was asked for.
fn send<A: App>(f: &'static File, parts: &Parts) -> Out {
    let policy = file::policy(f.kind, A::POLICY);
    let whole = |status: u16, data: &'static [u8]| respond(status, f.kind, policy, Bytes::from_static(data));
    let mut keep = file::keep(f, parts.uri.query());
    let tag = file::tag(f);
    let mut out = match file::part(&tag, f.data.len(), parts.method == Method::GET, &parts.headers) {
        Part::All => whole(200, f.data),
        Part::Same => whole(304, &[]),
        Part::Some(r) => {
            let mut out = whole(206, &f.data[r.clone()]);
            put(&mut out, header::CONTENT_RANGE, &format!("bytes {}-{}/{}", r.start, r.end - 1, f.data.len()));
            out
        }
        Part::Beyond => {
            let mut out = whole(416, &[]);
            put(&mut out, header::CONTENT_RANGE, &format!("bytes */{}", f.data.len()));
            // Or a cache in front of the server could give everyone this answer.
            keep = NEVER;
            out
        }
    };
    let h = out.headers_mut();
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CACHE_CONTROL, keep);
    put(&mut out, header::ETAG, &tag);
    out
}
fn put(out: &mut Out, name: HeaderName, text: &str) {
    if let Ok(v) = HeaderValue::from_str(text) {
        out.headers_mut().insert(name, v);
    }
}
/// What a browser may do in a file that a visitor uploaded: show it.
const UPLOADED: &str = "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; sandbox";
/// Sends a file that a visitor uploaded.
fn deliver(f: Sending, private: bool) -> Out {
    let mut out = respond(f.status, f.kind, UPLOADED, f.data);
    out.body_mut().rest = f.rest;
    put(&mut out, header::ETAG, &f.tag);
    put(&mut out, header::CONTENT_DISPOSITION, &f.place);
    put(&mut out, header::ACCEPT_RANGES, "bytes");
    if let Some(r) = f.range {
        put(&mut out, header::CONTENT_RANGE, &r);
    }
    // They ask every time, so whoever may no longer see it does not. It costs
    // little, because the answer is mostly that nothing changed.
    let keep = match (f.status, private) {
        (416, _) => NEVER,
        (_, true) => HeaderValue::from_static("private, no-cache"),
        _ => HeaderValue::from_static("public, no-cache"),
    };
    out.headers_mut().insert(header::CACHE_CONTROL, keep);
    out
}

/// Runs a handler. A panic (overflow, bad index, loop budget, memory limit)
/// ends that request only.
pub(crate) async fn guarded<T>(cx: &Ctx<'_>, held: &mut Held, limit: Duration, f: impl Future<Output = Result<T, Stop>>) -> Result<T, Stop> {
    cx.until.set(tokio::time::Instant::now() + limit);
    let (mut f, mut end) = (std::pin::pin!(f), std::pin::pin!(sleep_until(cx.until.get())));
    std::future::poll_fn(|c| {
        cx.paused();
        match catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(c))) {
            Ok(Poll::Pending) if !held.set(cx.arena.allocated_bytes(), cx.sure()) => Poll::Ready(Err(Stop::Busy)),
            Ok(Poll::Pending) => {
                // Reading files gives it more time, and so does calling a service.
                if end.deadline() != cx.until.get() {
                    end.as_mut().reset(cx.until.get());
                }
                end.as_mut().poll(c).map(|_| Err(Stop::Busy))
            }
            Ok(p) => p,
            Err(_) => Poll::Ready(Err(Stop::Internal(crate::crash::last()))),
        }
    })
    .await
}

const BUSY: &str = "The server is busy. Try again soon.";
const WRONG: &str = "Something went wrong.";
/// Not a 503, because then many programs try again by themselves.
const UNSEEN: Stop = Stop::Refused(500, "This is done, but the server cannot show the answer now.");
const SLOW: (u16, &str) = (408, "The request took too long.");
/// How long the database gets to say that everything is saved. It gives up by
/// itself after 10 seconds, and then says so.
pub(crate) const COMMIT_TIME: Duration = Duration::from_secs(15);
/// And from whoever told a service to do something: as long as anything of theirs
/// can take, but with time left to ask what became of it.
pub(crate) const LAST_COMMIT_TIME: Duration = LAST_TIME.saturating_sub(crate::db::ASK_TIME);

/// Reads what someone sends, up to `max` bytes. Fails with the status and text
/// to answer. It takes memory for what is there, and not for what was announced,
/// and whoever falls behind has to go.
pub(crate) async fn receive(body: &mut Incoming, max: usize, room: &mut Room) -> Result<Bytes, (u16, &'static str)> {
    const LARGE: (u16, &str) = (413, "The request is too large.");
    let known = body.size_hint().exact().map(|n| n as usize);
    let whole = known.unwrap_or(max);
    if whole > max {
        return Err(LARGE);
    }
    let (mut all, mut end) = (Vec::new(), tokio::time::Instant::now() + BODY_TIME);
    while let Some(part) = timeout_at(end, body.frame()).await.map_err(|_| SLOW)? {
        let part = part.map_err(|_| (400, "The request broke off."))?;
        let data = part.data_ref().map_or(&[][..], |d| d);
        let size = all.len() + data.len();
        if size > max {
            return Err(LARGE);
        }
        if size > all.capacity() {
            // It would double by itself, which is much for a large file.
            let next = (size + size / 4).min(whole).max(size);
            let asked = tokio::time::Instant::now();
            if !room.wait(next, known.unwrap_or(2 * next).min(max)).await {
                return Err((503, BUSY));
            }
            end += asked.elapsed();
            all.reserve_exact(next - all.len());
        }
        all.extend_from_slice(data);
        end = (end + Duration::from_secs_f64(data.len() as f64 / SLOWEST)).min(tokio::time::Instant::now() + 2 * BODY_TIME);
    }
    Ok(all.into())
}
/// Throws away what is still coming. Browsers look at the answer when they have
/// sent everything, and show an error of their own if they cannot.
async fn drain(mut body: Incoming) {
    let _ = timeout(BODY_TIME, async { while let Some(Ok(_)) = body.frame().await {} }).await;
}

/// Whether a request names this computer itself, with or without a port.
fn at_home(host: Option<&HeaderValue>) -> bool {
    let Some(host) = host.and_then(|h| h.to_str().ok()) else { return false };
    let port = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let name = host.rsplit_once(':').filter(|(_, p)| port(p)).map_or(host, |(name, _)| name);
    let ends = |end: &str| name.len().checked_sub(end.len()).and_then(|at| name.get(at..)).is_some_and(|e| e.eq_ignore_ascii_case(end));
    name.eq_ignore_ascii_case("localhost") || ends(".localhost") || name == "127.0.0.1" || name == "[::1]"
}

async fn answer<A: App>(w: &Worker, req: Request<Incoming>, ip: IpAddr, sure: Option<Rc<Sure>>) -> Out {
    let home = at_home(req.headers().get(header::HOST));
    let mut out = reply::<A>(w, req, ip, sure).await;
    // Browsers only listen to this when it comes over HTTPS. Not for
    // localhost, where it would also apply to every other program there.
    if !home {
        out.headers_mut().insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=2592000"));
    }
    out
}

/// Whether a program that someone is still writing answers to this name. It is on their own
/// computer, and a page of another site could have its name lead there, to read what is only
/// for them. Names of this computer and numbers cannot do that, and OP_URL is their own.
fn own_name(host: Option<&HeaderValue>, site: &str) -> bool {
    let Some(given) = host else { return true };
    let name = |host: &str| host.rsplit_once(':').filter(|h| !h.1.is_empty() && h.1.bytes().all(|b| b.is_ascii_digit())).map_or(host, |h| h.0).to_ascii_lowercase();
    let Some(asked) = given.to_str().ok().map(name) else { return false };
    let number = asked.parse::<std::net::Ipv4Addr>().is_ok() || asked.strip_prefix('[').and_then(|a| a.strip_suffix(']')).is_some_and(|a| a.parse::<std::net::Ipv6Addr>().is_ok());
    at_home(host) || number || site.split_once("://").is_some_and(|s| name(s.1) == asked)
}
const OTHER_NAME: &str = "While you write an app, it only answers to localhost, to numbers like 192.168.1.5, and to the name in OP_URL. To open it by this name, set OP_URL to the address in your browser, and start it again.";

async fn reply<A: App>(w: &Worker, req: Request<Incoming>, ip: IpAddr, sure: Option<Rc<Sure>>) -> Out {
    let (parts, mut body) = req.into_parts();
    let asked = parts.headers.get(header::HOST).and_then(|h| h.to_str().ok());
    if crate::live::reload().is_some() && !own_name(parts.headers.get(header::HOST), crate::reply::SITE.get().map_or("", |s| s)) && !crate::cage::apart(asked) {
        let mut out = respond(403, "text/plain; charset=utf-8", A::POLICY, Bytes::from_static(OTHER_NAME.as_bytes()));
        out.headers_mut().insert(header::CACHE_CONTROL, NEVER);
        return out;
    }
    let apart = !A::GUESTS.is_empty() && crate::cage::apart(asked);
    // Only in a frame. As a page of its own it would stand under the name of this site, and
    // look like a part of it. `empty` is a script that asks, like the one of ours that has a
    // page for when there is no connection. Browsers that still have an older one ask like that.
    let framed = || parts.headers.get("sec-fetch-dest").is_none_or(|d| d == "iframe" || d == "empty");
    if let Some((policy, page)) = Some(A::GUESTS).filter(|g| !g.is_empty() && parts.method == Method::GET && framed()).and_then(|g| crate::cage::page(g, parts.uri.path(), asked)) {
        let mut out = respond(200, HTML, "", page.into());
        if let Ok(p) = HeaderValue::from_str(&policy) {
            out.headers_mut().insert(header::CONTENT_SECURITY_POLICY, p);
            return out;
        }
    }
    let writes = parts.method != Method::GET && parts.method != Method::HEAD;
    let style: &'static File = const { &A::STYLE };
    let file = Some(style).filter(|f| f.path == parts.uri.path()).or_else(|| file::find(A::FILES, parts.uri.path()));
    if let Some(f) = file.filter(|_| !writes) {
        return send::<A>(f, &parts);
    }
    // Nothing else of the site is at the address for scripts of others.
    if apart {
        return respond(404, "text/plain; charset=utf-8", A::POLICY, Bytes::from_static(b"Not found."));
    }
    if parts.uri.path() == "/_op/worker.js" && !writes {
        let mut out = respond(200, "text/javascript; charset=utf-8", "default-src 'none'; connect-src 'self'", crate::offline::worker(A::OFFLINE).into());
        out.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        // It is for all pages, and not only for those under `/_op`.
        out.headers_mut().insert(HeaderName::from_static("service-worker-allowed"), HeaderValue::from_static("/"));
        return out;
    }
    let mut req = Req::new(parts, ip, sure);
    if req.parts.uri.path() == "/_op/reload" {
        if let Some(line) = Line::version(req.visitor()) {
            return listening::<A>(line);
        }
    }
    // Memory for what came in is counted until there is an answer.
    let (mut _room, mut later) = (None, None);
    if writes && req.cross_site() {
        return failed::<A>(&req, &w.pool, 403, "This request came from another site.");
    }
    // Files can be large, so their route first looks at who sends them.
    if writes && req.header("content-type").is_some_and(|c| c.get(..19).is_some_and(|c| c.eq_ignore_ascii_case("multipart/form-data"))) {
        later = Some(body);
    } else if writes {
        let mut room = Room::new(&BODIES, req.visitor(), share(8));
        match receive(&mut body, MAX_BODY, &mut room).await {
            Ok(b) => (req.body, _room) = (b, Some(room)),
            Err((status, why)) => {
                drop(room);
                if matches!(status, 413 | 503) {
                    drain(body).await;
                }
                return failed::<A>(&req, &w.pool, status, why);
            }
        }
    }
    if tight() {
        w.arenas.borrow_mut().retain(|a| a.allocated_bytes() <= SMALL);
    }
    let mut arena = w.arenas.borrow_mut().pop().unwrap_or_default();
    arena.set_allocation_limit(Some(MAX_ARENA));
    let out = {
        let cx = Ctx::new(&arena, &req, &w.pool);
        *cx.incoming.borrow_mut() = later;
        if A::SCRIPTED && !writes && req.header("accept") == Some(EVENTS) {
            *cx.read.borrow_mut() = Some(Seen::default());
        }
        finish::<A>(&cx).await
    };
    let mut spare = w.arenas.borrow_mut();
    if arena.allocated_bytes() <= w.keep && spare.len() < KEEP_ARENAS {
        arena.reset();
        spare.push(arena);
    }
    drop(spare);
    out
}

async fn finish<'a, A: App>(cx: &'a Ctx<'a>) -> Out {
    let mut held = Held::default();
    let mut result = guarded(cx, &mut held, REQUEST_TIME, A::handle(cx)).await;
    let mut ok = matches!(result, Ok(Reply { status: ..400, .. }));
    let (mut text, mut file, mut tag) = (Bytes::new(), None, None);
    // Many can ask for what is not there, and need not wait for each other.
    if matches!(result, Err(Stop::NotFound)) {
        if let Some(making) = cx.making.take() {
            making.refuse();
        }
    }
    // Before the commit, so that refusing to answer also undoes the work.
    let refused = match &result {
        Ok(reply @ Reply { kind: Kind::Page | Kind::Json | Kind::Text | Kind::Xml, text: t, .. }) => {
            let visitor = || cx.req.visitor();
            let others = match cx.kept.take() {
                Some(kept) => Some(kept),
                None => cx.making.take().filter(|_| cx.cookies.borrow().is_empty()).and_then(|m| m.keep(reply, cx.live.get())),
            };
            match others {
                // Whoever has it already gets no text, unless our script asks: that one
                // compares the text itself.
                Some(kept) => {
                    if cx.req.header("op-live").is_none() {
                        tag = Some((kept.tag.clone(), crate::file::has(&kept.tag, &cx.req.parts.headers)));
                    }
                    if matches!(tag, Some((_, true))) { Some(Bytes::new()) } else { outgoing_kept(&kept.text, visitor) }
                }
                None => outgoing(t, cx.sure(), visitor),
            }.map(|b| text = b).ok_or(Stop::Busy)
        }
        Ok(Reply { kind: Kind::File(n), .. }) => guarded(cx, &mut held, REQUEST_TIME, cx.start_file(*n)).await.map(|f| file = Some(f)),
        _ => Ok(()),
    };
    if let Err(why) = refused {
        // What a service did stays done, so then the rest of the work does too.
        ok &= cx.sure();
        if ok {
            log!("[busy] {} {}: done, but without an answer", cx.method(), cx.req.parts.uri.path().escape_debug());
        }
        result = Err(if ok { UNSEEN } else { why });
    }
    // Commit before answering, so success is never reported for lost work. Whoever
    // told a service to do something gets as long as anything of theirs can.
    match cx.end(ok, if cx.sure() { LAST_COMMIT_TIME } else { COMMIT_TIME }).await {
        Ok(()) if ok => cx.pass_on(),
        Ok(()) => {}
        Err(e) => {
            if matches!(e, Stop::Refused(_, m) if m == crate::db::UNSURE) {
                log!("[error] {} {}: nobody knows whether this is saved", cx.method(), cx.req.parts.uri.path().escape_debug());
            }
            result = Err(e);
            ok = false;
        }
    }
    // Someone has to look at what the service did, and nobody else knows of it.
    if cx.sure() && !ok && result.is_err() {
        let saved = if matches!(result, Err(Stop::Refused(_, m)) if m == crate::db::UNSURE) { "Nobody knows whether that is saved here" } else { "Nothing of that is saved here" };
        log!("[error] {} {}: it told a service to do something, and then it failed. {saved}", cx.method(), cx.req.parts.uri.path().escape_debug());
    }
    // Files that nobody asked for, or from someone who may not send them.
    if let Some(body) = cx.incoming.take() {
        drain(body).await;
    }
    if let Some(since) = cx.steady.get() {
        let steps = since.elapsed().as_millis() / STEADY.as_millis() + 1;
        sleep_until((since + STEADY * steps as u32).into()).await;
    }
    let failed = |status: u16, message: &str| failed::<A>(cx.req, cx.pool, status, message);
    let page = |status: u16, kind: &'static str| match status {
        204 => {
            let mut out = respond(204, kind, A::POLICY, Bytes::new());
            out.headers_mut().remove(header::CONTENT_TYPE);
            out
        }
        _ => respond(status, kind, A::POLICY, text),
    };
    let page = |status: u16, kind: &'static str| {
        let Some((tag, has)) = tag else { return page(status, kind) };
        let mut out = page(if has { 304 } else { status }, kind);
        put(&mut out, header::ETAG, &tag);
        // The browser may keep it, and asks each time whether it is still the same. Whoever
        // signs in after that gets another one.
        out.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
        out.headers_mut().insert(header::VARY, HeaderValue::from_static("cookie"));
        out
    };
    let read = cx.read.take();
    // Our own script follows a redirect itself. If the browser did, nobody would know
    // where it led, and one to another site would look as if nothing was done.
    let by_script = A::SCRIPTED && cx.req.header("op-live").is_some();
    let redirect = |status: u16, to: &str| {
        let mut out = redirect::<A>(status, to)?;
        // A cache in front of the server may not give one of them the answer of the other.
        if A::SCRIPTED {
            out.headers_mut().insert(header::VARY, HeaderValue::from_static("op-live"));
        }
        if by_script {
            let to = out.headers_mut().remove(header::LOCATION)?;
            *out.status_mut() = hyper::StatusCode::NO_CONTENT;
            out.headers_mut().insert(HeaderName::from_static("op-to"), to);
            out.headers_mut().insert(header::CACHE_CONTROL, NEVER);
        }
        Some(out)
    };
    let mut out = match result {
        Ok(Reply { status: 200, kind: Kind::Page, .. }) if read.is_some() && cx.live.get() => {
            match Line::new(cx.req.visitor(), read.unwrap_or_default(), cx.print.get()) {
                Some(line) => listening::<A>(line),
                None => failed(503, BUSY),
            }
        }
        Ok(Reply { status, kind, text: t }) => match kind {
            Kind::Page if cx.live.get() => {
                let mut out = page(status, HTML);
                may_run::<A>(&mut out);
                out
            }
            Kind::Page => page(status, HTML),
            Kind::Json => page(status, JSON),
            Kind::Text => page(status, "text/plain; charset=utf-8"),
            Kind::Xml => page(status, "application/xml; charset=utf-8"),
            Kind::File(_) => file.map_or_else(|| failed(500, WRONG), |f| deliver(f, cx.private.get())),
            Kind::Redirect => redirect(status, t).unwrap_or_else(|| failed(500, WRONG)),
            Kind::Error => failed(status, t),
        },
        Err(Stop::NotFound) => failed(404, "Not found."),
        Err(Stop::Forbidden) => failed(403, "You do not have access to this."),
        Err(Stop::Conflict) => failed(409, "This conflicts with a change that already happened."),
        Err(Stop::Busy) => {
            log!("[busy] {} {}", cx.method(), cx.req.parts.uri.path().escape_debug());
            // Whoever has paid should not be told to try that again.
            if cx.sure() { failed(500, WRONG) } else { failed(503, BUSY) }
        }
        Err(Stop::Invalid(m)) => failed(400, &m),
        Err(Stop::Refused(status, m)) => {
            let mut out = failed(status, m);
            if status == 429 {
                out.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(crate::auth::again(m)));
            }
            if m == crate::work::NEEDED {
                out.headers_mut().insert(HeaderName::from_static("op-now"), HeaderValue::from(crate::work::clock()));
            }
            out
        }
        Err(Stop::SignIn) => {
            let login = A::LOGIN.filter(|_| *cx.method() == Method::GET && cx.req.person());
            login.and_then(|to| redirect(303, to)).unwrap_or_else(|| failed(401, "You need to sign in."))
        }
        Err(Stop::Internal(m)) => {
            log!("[error] {} {}: {}", cx.method(), cx.req.parts.uri.path().escape_debug(), m.escape_debug());
            failed(500, WRONG)
        }
    };
    // Whoever has a kept page already only hears that it is the same, and has opened it all the same.
    if A::VISITS.is_some() && matches!(out.status().as_u16(), 200 | 304) && *cx.method() == Method::GET && out.headers().get(header::CONTENT_TYPE).is_some_and(|k| k == HTML) {
        crate::visits::seen(cx.route.get(), cx.req);
    }
    let h = out.headers_mut();
    // A file says itself how long it may be kept.
    if (cx.private.get() || !ok) && !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, NEVER);
    }
    for c in cx.cookies.take().iter().filter(|_| ok) {
        if let Ok(v) = HeaderValue::from_str(c) {
            h.append(header::SET_COOKIE, v);
            h.insert(header::CACHE_CONTROL, NEVER);
        }
    }
    out
}

/// Hangs up on a client that takes its answer far too slowly, or not at all,
/// because the answer has to stay in memory until then.
struct Patient {
    stream: TcpStream,
    limit: Duration,
    /// How many requests came in over this connection.
    asked: Rc<Cell<u64>>,
    /// Set once part of an answer had to wait.
    behind: Option<Behind>,
}
struct Behind {
    /// The request that the answer is for.
    request: u64,
    since: Instant,
    /// Bytes the client took since then.
    taken: usize,
    timer: Pin<Box<Sleep>>,
}
impl Patient {
    fn watch(&mut self, cx: &mut Context<'_>, r: Poll<std::io::Result<usize>>) -> Poll<std::io::Result<usize>> {
        if let Poll::Ready(r) = r {
            if let (Some(b), Ok(n)) = (&mut self.behind, &r) {
                b.taken += n;
            }
            return Poll::Ready(r);
        }
        let (request, step) = (self.asked.get(), (self.limit / 4).min(Duration::from_secs(1)));
        self.behind.take_if(|b| b.request != request);
        let b = self.behind.get_or_insert_with(|| Behind { request, since: Instant::now(), taken: 0, timer: Box::pin(tokio::time::sleep(step)) });
        loop {
            // After the first seconds, 1 kB a second is enough. While memory is
            // short it takes 64.
            let (limit, speed) = if tight() { (self.limit / 4, 64 << 10) } else { (self.limit, 1 << 10) };
            if b.since.elapsed() > limit + Duration::from_secs((b.taken / speed) as u64) {
                return Poll::Ready(Err(std::io::ErrorKind::TimedOut.into()));
            }
            ready!(b.timer.as_mut().poll(cx));
            b.timer.as_mut().reset(tokio::time::Instant::now() + step);
        }
    }
}
impl AsyncRead for Patient {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, b)
    }
}
impl AsyncWrite for Patient {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.stream).poll_write(cx, b);
        self.watch(cx, r)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Each thread listens on the same port. That needs SO_REUSEPORT, which would
/// also let a second server join in unnoticed, so `alone` checks without it.
fn port(addr: SocketAddr, alone: bool) -> std::io::Result<std::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    s.set_reuse_address(true)?;
    s.set_reuse_port(!alone)?;
    s.set_nonblocking(true)?;
    s.bind(&addr.into())?;
    s.listen(1024)?;
    Ok(s.into())
}
/// The socket that systemd opened for this program, as its input. That is a file
/// which only the proxy can use. It also stays while the program starts again.
/// Another program on the server could take over a port in that moment, and get
/// the visitors.
fn socket() -> Option<std::os::unix::net::UnixListener> {
    let s = socket2::Socket::from(std::io::stdin().as_fd().try_clone_to_owned().ok()?);
    let ours = s.is_listener().ok()? && s.local_addr().ok()?.is_unix() && s.set_nonblocking(true).is_ok();
    // Each command that systemd starts for this program, like `ExecStop`, gets the same
    // socket. For that, systemd undoes the line above, also here. Then looking for the next
    // visitor would keep a whole thread, and everyone it serves, until somebody comes. So
    // that may only take a moment.
    let ours = ours && s.set_read_timeout(Some(Duration::from_millis(1))).is_ok();
    ours.then(|| s.into())
}
/// Tells systemd that visitors can come, if it wants to know (`Type=notify`).
pub(crate) fn started() {
    let Some(to) = std::env::var_os("NOTIFY_SOCKET") else { return };
    if let Err(e) = UnixDatagram::unbound().and_then(|s| s.send_to(b"READY=1", to)) {
        log!("[note] Could not tell systemd that this has started: {e}.");
    }
}

/// Where visitors come in.
enum Door {
    Port(TcpListener),
    Socket(UnixListener),
}
impl Door {
    /// The next connection, and whose it is.
    async fn next(&self) -> std::io::Result<(TcpStream, IpAddr)> {
        match self {
            Door::Port(l) => l.accept().await.map(|(s, from)| (s, from.ip())),
            Door::Socket(l) => {
                let s = OwnedFd::from(l.accept().await?.0.into_std()?);
                // What works for one kind of stream works for the other.
                Ok((TcpStream::from_std(s.into())?, IpAddr::from([127, 0, 0, 1])))
            }
        }
    }
}

/// Serves connections, at most `places` at a time, until `stop` says so.
async fn work<A: App>(door: Door, w: Rc<Worker>, places: usize, limit: Duration, mut stop: watch::Receiver<bool>) {
    let slots = Arc::new(Semaphore::new(places));
    if !A::NEEDS.tables.is_empty() || w.pool.elsewhere() {
        let (pool, needed) = (w.pool.clone(), Needed(stop.clone()));
        tokio::task::spawn_local(async move {
            let _needed = needed;
            pool.rest().await
        });
    }
    // Set when the server stops. Then only those get in who have connected
    // already: `late` of them so far, until a look at the door finds it `empty`.
    let (mut last, mut late, mut empty) = (false, 0, false);
    loop {
        let next = async { (slots.clone().acquire_owned().await, door.next().await) };
        let (slot, (stream, from)) = tokio::select! {
            biased;
            _ = stop.wait_for(|s| *s), if !last => {
                // Idle connections close, the others finish first.
                last = true;
                w.stopping.set(true);
                w.stop.notify_waiters();
                // A socket from systemd keeps whoever waits there for the next
                // start of this program. A port of our own would turn them away.
                if matches!(door, Door::Socket(_)) {
                    break;
                }
                // What came in while this thread was busy shows up when the
                // runtime has looked, which it does before it goes on here.
                tokio::task::yield_now().await;
                continue;
            }
            next = next => match next {
                (Ok(slot), Ok(c)) if !last => (slot, c),
                // As many as there are places at most, or this would never end
                // while people keep coming.
                (Ok(slot), Ok(c)) if late < places => {
                    (late, empty) = (late + 1, false);
                    (slot, c)
                }
                _ if last => break,
                // Usually out of file handles. Give connections time to close.
                _ => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            // Nobody else is waiting at the door. Or the runtime wants others to
            // have their turn first, which is over after one more look.
            _ = std::future::ready(()), if last => {
                if std::mem::replace(&mut empty, true) {
                    break;
                }
                tokio::task::yield_now().await;
                continue;
            }
        };
        let who = owner(from);
        // Behind a proxy, all connections are the proxy's.
        let guest = if PROXIES.load(Relaxed) > 0 {
            None
        } else if w.guests.borrow_mut().enter(who, 1, places) {
            Some(Guest(w.clone(), who))
        } else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        // Work that goes on without its visitor keeps this place too.
        let (w, seat) = (w.clone(), Rc::new((slot, guest)));
        tokio::task::spawn_local(async move {
            let asked = Rc::new(Cell::new(0));
            let service = hyper::service::service_fn(|r: Request<Incoming>| {
                asked.set(asked.get() + 1);
                let lasting = (A::CALLS || w.pool.elsewhere()) && !matches!(*r.method(), Method::GET | Method::HEAD);
                let (w, seat) = (w.clone(), lasting.then(|| seat.clone()));
                async move {
                    let Some(seat) = seat else { return Ok::<_, Infallible>(answer::<A>(&w, r, from, None).await) };
                    let sure = Sure::new(&w.sure);
                    let told = sure.clone();
                    let work = async move {
                        let _seat = seat;
                        answer::<A>(&w, r, from, Some(told)).await
                    };
                    Ok(Lasting { work: Some(Box::pin(work)), sure }.await)
                }
            });
            let patient = Patient { stream, limit, asked: asked.clone(), behind: None };
            // `writev(false)` sends an answer and its headers in one piece, which
            // is faster. `pipeline_flush` would too, but it keeps any number of
            // answers for a client that sends many requests and reads nothing.
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15))
                .max_buf_size(PIECE)
                .writev(false)
                .serve_connection(TokioIo::new(patient), service);
            let (mut conn, mut stop) = (std::pin::pin!(conn), std::pin::pin!(w.stop.notified()));
            let mut looked = std::pin::pin!(tokio::task::yield_now());
            let (mut waiting, mut told) = (false, false);
            std::future::poll_fn(|c| {
                if !waiting {
                    // Once is enough to be woken when the server stops.
                    waiting = true;
                    let _ = stop.as_mut().poll(c);
                }
                if w.stopping.get() && !told {
                    // A request that has arrived still gets its answer. hyper sees
                    // it once the runtime has looked at the connections, which it
                    // does before it comes back here.
                    if looked.as_mut().poll(c).is_pending() {
                        return Poll::Pending;
                    }
                    if conn.as_mut().poll(c).is_ready() {
                        return Poll::Ready(());
                    }
                    told = true;
                    conn.as_mut().graceful_shutdown();
                }
                let done = conn.as_mut().poll(c).map(|_| ());
                // No need to wait for a client that never asked for anything.
                if told && asked.get() == 0 { Poll::Ready(()) } else { done }
            })
            .await;
        });
    }
    // Nobody new gets in.
    drop(door);
    let _ = timeout(STOP_TIME, slots.acquire_many(places as u32)).await;
    // What a service did cannot be undone. So whoever told one to do something
    // also gets to save that, unless the system ends us first. The same goes for
    // whoever has saved a part in another database.
    if w.sure.get() > 0 {
        log!("[note] The server stops when {} more requests are done, because what they have begun cannot be undone.", w.sure.get());
        let done = async {
            while w.sure.get() > 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        if timeout(LAST_TIME, done).await.is_err() {
            log!("[error] The server stops before {} requests are done, although what they have begun cannot be undone. The rest of that may not be saved.", w.sure.get());
        }
    }
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match std::env::var(name) {
        Err(_) => Ok(default),
        Ok(v) => v.parse().map_err(|_| format!("{name} has an invalid value")),
    }
}
/// A number that someone can set, from the least to the most in `NUMBERS`. What
/// the server works out by itself is not looked at.
fn number(name: &str, default: usize) -> Result<usize, String> {
    let Some(&(_, least, most)) = NUMBERS.iter().find(|n| n.0 == name) else { return Err(format!("{name} is not a number that the server can be told")) };
    let wrong = || format!("{name} has an invalid value. It is a whole number from {least} to {most}");
    match std::env::var(name) {
        Err(_) => Ok(default),
        Ok(v) => v.parse().ok().filter(|n| (least..=most).contains(n)).ok_or_else(wrong),
    }
}
/// The address that people type, if the server was told.
fn site() -> Result<Option<String>, String> {
    match std::env::var("OP_URL") {
        Ok(given) => crate::reply::site(&given).map(Some).ok_or_else(|| "OP_URL must be the address of this site and nothing more, like https://example.com".into()),
        Err(_) => Ok(None),
    }
}
fn listens() -> Result<SocketAddr, String> {
    Ok(SocketAddr::new(setting("HOST", IpAddr::from([127, 0, 0, 1]))?, number("PORT", 8080)? as u16))
}
/// What `site` says, or where this listens when nobody has said it.
fn own_address<A: App>(addr: SocketAddr) -> Result<String, String> {
    let given = site()?;
    if given.is_none() && A::FULL {
        log!("[note] OP_URL is not set, so full addresses start with http://{addr}. Set it to what people type, like https://example.com.");
    }
    Ok(given.unwrap_or_else(|| format!("http://{addr}")))
}
/// What the server itself can be told, apart from the program's own settings.
/// `check` looks at this too: a deploy asks it before it changes the database.
fn own_settings() -> Result<(), String> {
    for (name, ..) in NUMBERS {
        number(name, 0)?;
    }
    setting("HOST", IpAddr::from([127, 0, 0, 1]))?;
    site().map(|_| ())
}
/// Most threads, and most database connections of one kind.
const MOST: usize = 1024;
/// The least memory to count on. A request alone may fill an arena, and that
/// has to leave room for everything else.
const LEAST_MB: usize = MAX_ARENA >> 19;
/// Every number that the server can be told, with the least and the most.
const NUMBERS: [(&str, usize, usize); 13] = [
    ("PORT", 1, 65535),
    ("OP_MEMORY_MB", LEAST_MB, 1 << 24),
    ("OP_THREADS", 1, MOST),
    ("OP_READERS", 1, MOST),
    ("OP_WRITERS", 1, MOST),
    ("OP_EXTRA_READERS", 0, MOST),
    ("OP_EXTRA_WRITERS", 0, MOST),
    ("OP_JOBS", 0, 64),
    ("OP_JOBS_LATER", 0, 1),
    ("OP_PROGRAMS", 1, 64),
    ("OP_STALL_SECONDS", 1, 3600),
    ("OP_KEEP_SECONDS", 0, 60),
    ("OP_PROXIES", 0, 16),
];

/// What `migrate` has to say about the tables in other databases. Of all settings,
/// this only needs where those are.
#[cfg(feature = "mysql")]
fn there<A: App>() -> Result<Vec<String>, String> {
    let all = Settings::new(std::env::vars_os());
    A::settings(&all);
    if A::addresses().iter().any(Option::is_none) {
        all.done()?;
    }
    one_thread()?.block_on(crate::mysql::visit(A::AWAY, A::addresses()))
}
/// Writes down the tables of other programs that this one does not have yet.
#[cfg(debug_assertions)]
fn list<A: App>() -> Result<(), String> {
    let mut all = String::new();
    let main = one_thread()?;
    #[cfg(feature = "mysql")]
    {
        let settings = Settings::new(std::env::vars_os());
        A::settings(&settings);
        if A::addresses().iter().any(Option::is_none) {
            settings.done()?;
        }
        all += &main.block_on(crate::mysql::tables(A::AWAY, A::addresses()))?;
    }
    match std::env::var("DATABASE_URL").ok().filter(|a| !a.trim().is_empty()) {
        Some(at) => {
            let client = main.block_on(crate::connect(&Database::new(&at)?))?;
            let there = main.block_on(crate::tables::postgres(&client, A::NEEDS.tables))?;
            all += &crate::tables::write(&there, None);
        }
        None if cfg!(feature = "mysql") => {}
        None => return Err("DATABASE_URL is not set, so there is nowhere to look. For MySQL or MariaDB, first write `database shop mysql settings.shop_db`".into()),
    }
    match all.trim_end() {
        "" => log!("There are no tables that this program does not have already."),
        all => say!("// Made from the tables that are there. Leave out what the program does not need, and say who may see what.\n{all}"),
    }
    Ok(())
}
/// Starts a thread that runs routes or jobs. In what `oplang run` and `oplang test` build,
/// which is not optimized, each route takes some room on the stack, also while another one
/// runs. With the usual 2 MB, a program with hundreds of them ended at its first request.
/// This only takes memory when it is used. But some computers count all of it from the
/// start, so a program that is online asks for less, which is plenty there.
fn thread(f: impl FnOnce() + Send + 'static) -> Result<(), String> {
    const STACK: usize = if cfg!(debug_assertions) { 128 << 20 } else { 8 << 20 };
    std::thread::Builder::new().stack_size(STACK).spawn(f).map(drop).map_err(|e| format!("cannot start a thread: {e}"))
}
pub(crate) fn one_thread() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())
}

fn run<A: App>() -> Result<(), String> {
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if command == "test" {
        return test::<A>();
    }
    // Before anything else, because it has none of our settings.
    #[cfg(feature = "programs")]
    if command == "hold" {
        return crate::hold::hold();
    }
    #[cfg(feature = "programs")]
    if command == "seat" {
        return crate::hold::seat();
    }
    // The programs that `work` starts are of the same user, and would find our keys here,
    // also while this only runs `migrate` or `check`.
    #[cfg(feature = "programs")]
    if !A::PROGRAMS.is_empty() {
        crate::programs::hide();
    }
    let tables = A::NEEDS.tables;
    #[cfg(feature = "mysql")]
    let more = if command == "migrate" && !A::AWAY.is_empty() { Some(there::<A>()?) } else { None };
    #[cfg(not(feature = "mysql"))]
    let more: Option<Vec<String>> = None;
    if command == "migrate" && tables.is_empty() {
        more.iter().flatten().for_each(|n| log!("[note] {n}."));
        say!("{}", if more.is_some() { "The tables of other programs fit." } else { "This program has no tables, so there is nothing to do." });
        return Ok(());
    }
    #[cfg(debug_assertions)]
    if command == "tables" {
        return list::<A>();
    }
    let how = std::env::args().nth(2);
    // Before anything is changed.
    if command == "migrate" && A::FIRST_ASKS && how.as_deref() != Some("tables") {
        let all = Settings::new(std::env::vars_os());
        A::settings(&all);
        all.done()?;
    }
    if ["serve", "check", "work", "due"].contains(&&*command) {
        let all = Settings::new(std::env::vars_os());
        A::settings(&all);
        all.done()?;
        #[cfg(feature = "mysql")]
        crate::mysql::readable(A::AWAY, A::addresses())?;
        #[cfg(feature = "outside")]
        {
            crate::outside::trust()?;
            if A::MAIL {
                crate::mail::start()?;
            }
            crate::alone(A::services)?;
        }
        #[cfg(feature = "programs")]
        crate::alone(A::programs)?;
        own_settings()?;
        if let Some(site) = site()? {
            crate::cage::start(A::GUESTS, std::env::var("OP_GUESTS").ok(), &site)?;
        }
    }
    if command == "check" {
        say!("The settings are right.");
        return Ok(());
    }
    let main = one_thread()?;
    // Database connections. Without a database there is nothing to divide.
    let mut allowed = usize::MAX;
    let mut database = Database::none();
    #[cfg(feature = "jobs")]
    let mut longer = Database::none();
    if !tables.is_empty() {
        database = Database::new(&std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?)?;
        crate::db::notice_silence(&mut database.config);
        let mut client = main.block_on(crate::connect(&database))?;
        if command == "migrate" {
            main.block_on(crate::db::while_there(&database, crate::migrate(&mut client, A::NEEDS, how.as_deref())))?;
            if !A::FIRST.is_empty() && how.as_deref() != Some("tables") {
                let added = main.block_on(crate::db::while_there(&database, crate::steps::first::<A>(database.clone())))?;
                match added {
                    Some(true) => say!("The first rows are in the database."),
                    Some(false) => log!("[note] There are rows already in {}, so `first_rows` adds nothing, now and later.", A::FIRST.join(" or ").replace('"', "")),
                    None => {}
                }
            }
            more.iter().flatten().for_each(|n| log!("[note] {n}."));
            say!("The database is up to date.");
            return Ok(());
        }
        // It gets as long for these as for a request.
        let first = async {
            crate::verify(&client, tables).await?;
            let elsewhere = crate::schema::elsewhere(&client, A::NEEDS).await?;
            Ok::<_, String>((crate::db::allowed(&client).await, if A::ZONES { crate::db::unknown_zones(&client).await } else { vec![] }, elsewhere))
        };
        let silent = |_| format!("the database stopped answering: it said nothing for {} seconds", REQUEST_TIME.as_secs());
        let (most, unknown, (elsewhere, passwords)) = main.block_on(async { timeout(REQUEST_TIME, first).await.map_err(silent)? })?;
        allowed = most.unwrap_or(100);
        if let Some(first) = unknown.first() {
            log!("[note] The database does not know {} of the time zones, like {first}. A query with `.date_in(zone)` fails for them. Update Postgres.", unknown.len());
        }
        // Someone else changed them, and most pages may still work.
        elsewhere.iter().for_each(|e| log!("[note] The program does not match a table that another program takes care of: {}.", crate::one_line(e)));
        let config = &mut database.config;
        config.connect_timeout(Duration::from_secs(5));
        // Ours first, so options in DATABASE_URL are kept and win.
        let theirs = config.get_options().unwrap_or("").to_string();
        let options = |query: u32, pause: u32| format!("-c statement_timeout={query} -c idle_in_transaction_session_timeout={pause} -c timezone=UTC -c standard_conforming_strings=on {theirs}").trim().to_string();
        config.options(options(10_000, 30_000));
        #[cfg(feature = "jobs")]
        {
            longer = database.clone();
            longer.config.options(options(crate::db::LONG_QUERY, crate::db::LONG_PAUSE));
        }
        if let Some(new) = tables.iter().find_map(|t| t.user) {
            crate::password::prepare(new, &passwords);
        }
    }
    #[cfg(feature = "programs")]
    if command == "work" && !A::PROGRAMS.is_empty() {
        let places = number("OP_PROGRAMS", 4)?;
        // Only for the functions that give a program a token. They can say where the site is.
        if A::PROGRAMS.iter().any(|p| p.more.fresh) {
            let _ = crate::reply::SITE.set(own_address::<A>(listens()?)?);
        }
        let pool = Pool::new(database.clone(), 1, 0, 1, 0);
        #[cfg(feature = "mysql")]
        if A::PROGRAMS.iter().any(|p| p.more.fresh) {
            let (mut away, _) = main.block_on(crate::mysql::reach(A::AWAY, A::addresses()))?;
            crate::mysql::divide(&mut away, 1, 0);
            let _ = pool.away.set(crate::mysql::Pool::all(&Arc::new(away), None));
        }
        return crate::programs::work::<A>(main, database, pool, places);
    }
    // Only for tests, see `steps.rs`.
    #[cfg(feature = "programs")]
    if command == "due" && cfg!(debug_assertions) {
        let pool = Pool::new(longer, 1, 0, 1, 0);
        return tokio::task::LocalSet::new().block_on(&main, crate::jobs::due::<A>(database, pool));
    }
    if command == "work" {
        return Err("this program starts no other programs, so `work` has nothing to do. Its jobs run in `serve`".into());
    }
    if command != "serve" {
        return Err(format!("unknown command `{command}`. Use serve, migrate, check or test."));
    }
    // Most threads that the databases of other programs have connections for.
    #[cfg(feature = "mysql")]
    let (mut away, there) = main.block_on(crate::mysql::reach(A::AWAY, A::addresses()))?;
    #[cfg(not(feature = "mysql"))]
    let there = usize::MAX;
    let addr = listens()?;
    let site = own_address::<A>(addr)?;
    let apart = crate::cage::start(A::GUESTS, std::env::var("OP_GUESTS").ok(), &site)?;
    let _ = crate::reply::SITE.set(site);
    MEMORY.store(number("OP_MEMORY_MB", memory() >> 20)? << 20, Relaxed);
    // During an update, the old version and the new one run side by side.
    let room = (allowed / 2).max(2);
    // Each job has a connection of its own for as long as it runs, and can fill an
    // arena. So on a small server, fewer of them run at the same time.
    #[cfg(feature = "jobs")]
    let jobs = number("OP_JOBS", 4.min(room / 4).min(there / 2).min(share(8) / MAX_ARENA).max(1))?;
    #[cfg(not(feature = "jobs"))]
    let jobs = 0;
    // While a site moves to this server, the one where it was still does the jobs. This
    // one begins when it gets the signal USR1. Starting it again instead would end
    // connections on which someone is just about to ask something.
    let (begin, begins) = watch::channel(number("OP_JOBS_LATER", 0)? == 0);
    // One more takes the next job, and says what became of those that failed.
    let theirs = if jobs > 0 { jobs + 1 } else { 0 } + usize::from(!A::LIVE.is_empty());
    let room = room.saturating_sub(theirs).max(2);
    let there = there.saturating_sub(jobs).max(1);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    // A request that waits for a service in the middle of saving, or for its turn
    // to hash a password, keeps a connection. So there are some just for that.
    let least = if A::CALLS { 3 } else { 2 };
    // Each works on one request at a time, which may fill a whole arena.
    let threads = number("OP_THREADS", cores.min(room / least).min(there).min(share(4) / MAX_ARENA))?.max(1);
    #[cfg(feature = "mysql")]
    crate::mysql::divide(&mut away, threads, jobs);
    #[cfg(feature = "mysql")]
    let away = Arc::new(away);
    let (readers, writers, extra, waiting) = divide(room, threads, A::CALLS, crate::schema::signing_in(tables));
    let readers = number("OP_READERS", readers)?.max(1);
    let writers = number("OP_WRITERS", writers)?.max(1);
    let extra = number("OP_EXTRA_READERS", extra)?;
    let waiting = number("OP_EXTRA_WRITERS", waiting)?;
    let patient = crate::db::set_aside(waiting, threads, writers);
    let limit = Duration::from_secs(number("OP_STALL_SECONDS", 20)? as u64);
    #[cfg(feature = "patterns")]
    crate::pattern::divide(A::PATTERNS, threads);
    PROXIES.store(number("OP_PROXIES", 0)?, Relaxed);
    let most = threads * (readers + writers) + extra + waiting + theirs;
    if most > allowed {
        log!("[note] This server may open {most} database connections, but the database allows {allowed}. Lower OP_THREADS, OP_READERS or OP_WRITERS.");
    }
    if threads == room / least && threads < cores {
        log!("[note] The database allows {allowed} connections, enough for {threads} of the {cores} threads that this machine could run. Raise that limit to use them all.");
    }
    if threads == there && threads < cores {
        log!("[note] The database of another program allows few connections, and this one takes at most a quarter of them. That is enough for {threads} of the {cores} threads that this machine could run.");
    }
    // A connection can take about 230 kB before anything of it is counted.
    let wanted = (share(4) / (240 << 10) / threads).clamp(16, CONNECTIONS);
    // Each is an open file. The usual limit of 1,024 can be raised without
    // asking anyone, up to a second limit that is often much higher.
    let others = 32 + 4 * threads + most;
    let files = |more: usize| rlimit::increase_nofile_limit((others + more + threads * wanted) as u64).unwrap_or(1024) as usize;
    #[cfg(feature = "outside")]
    let (files, others) = if A::CALLS {
        let files = files(crate::outside::lines(usize::MAX, threads));
        (files, others + crate::outside::lines(files, threads))
    } else {
        (files(0), others)
    };
    #[cfg(not(feature = "outside"))]
    let files = files(0);
    let places = (files.saturating_sub(others) / threads).min(wanted);
    if places < 8 {
        return Err(format!("only {files} files may be open at a time, too few for {threads} threads. Raise that limit (ulimit -n), or lower OP_THREADS"));
    }
    if places < wanted {
        log!("[note] Only {} visitors can be connected at a time, because {files} files may be open. Raise that limit (ulimit -n) for more.", places * threads);
    }
    // Whoever writes the program also changes rows by hand, and wants to see that at once.
    let age = number("OP_KEEP_SECONDS", crate::kept::SECONDS)?;
    if std::env::var_os("OP_WRITING").is_none() {
        crate::kept::start(share(16), Duration::from_secs(age as u64));
    }
    // The other half is for people who ask for something.
    crate::live::start(A::LIVE, (places * threads / 2).max(1));
    if std::env::var_os("OP_WRITING").is_some() {
        crate::live::writing(A::POLICY, A::LIVE_POLICY, &apart);
    } else {
        crate::live::framing(A::POLICY, A::LIVE_POLICY, &apart);
    }
    let socket = socket();
    let at = match socket.as_ref().and_then(|s| s.local_addr().ok()) {
        Some(file) => file.as_pathname().map_or("a socket".into(), |f| f.display().to_string()),
        None => format!("http://{addr}"),
    };
    let wrong = |e| format!("cannot listen on {at}: {e}");
    if socket.is_none() {
        drop(port(addr, true).map_err(wrong)?);
    }
    let (stop, stopping) = watch::channel(false);
    for _ in 0..threads {
        let (rt, database, stop) = (one_thread()?, database.clone(), stopping.clone());
        #[cfg(feature = "mysql")]
        let away = away.clone();
        let inside = rt.enter();
        let door = match &socket {
            Some(s) => s.try_clone().and_then(UnixListener::from_std).map(Door::Socket),
            None => port(addr, false).and_then(TcpListener::from_std).map(Door::Port),
        };
        let door = door.map_err(wrong)?;
        drop(inside);
        thread(move || {
            let _needed = Needed(stop.clone());
            let pool = Pool::new(database, readers, extra, writers, patient);
            #[cfg(feature = "mysql")]
            let _ = pool.away.set(crate::mysql::Pool::all(&away, None));
            let w = Rc::new(Worker {
                pool,
                arenas: Default::default(),
                keep: (share(4) / threads / KEEP_ARENAS).min(KEEP_ARENA),
                guests: Default::default(),
                stopping: Cell::new(false),
                stop: Notify::new(),
                sure: Rc::default(),
            });
            tokio::task::LocalSet::new().block_on(&rt, work::<A>(door, w, places, limit, stop))
        })?;
    }
    use tokio::signal::unix::{signal, SignalKind};
    // Also without jobs, or that signal would end the program.
    let inside = main.enter();
    let mut called = signal(SignalKind::user_defined1()).map_err(|e| e.to_string())?;
    drop(inside);
    #[cfg(not(feature = "jobs"))]
    drop(begins);
    #[cfg(feature = "jobs")]
    if jobs == 0 {
        log!("[note] OP_JOBS is 0, so this server runs no jobs. They wait for another one.");
    } else {
        let (rt, database, stop) = (one_thread()?, database.clone(), stopping.clone());
        thread(move || {
            let _needed = Needed(stop.clone());
            let pool = Pool::new(longer, 1, 0, jobs, 0);
            #[cfg(feature = "mysql")]
            let _ = pool.away.set(crate::mysql::Pool::all(&away, Some(jobs)));
            tokio::task::LocalSet::new().block_on(&rt, crate::jobs::work::<A>(database, pool, jobs, begins, stop))
        })?;
    }
    say!("Listening on {at} with {threads} threads");
    started();
    let done = main.block_on(async {
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut told = async || tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} };
        let mut chores = Box::pin(chores::<A>(&database, stopping));
        let calls = async {
            while called.recv().await.is_some() {
                begin.send_replace(true);
            }
            std::future::pending::<()>().await
        };
        let broken = tokio::select! { _ = told() => false, _ = crate::live::LEFT.notified() => false, _ = &mut chores => false, _ = calls => false, _ = BROKEN.notified() => true };
        crate::live::stop();
        stop.send_replace(true);
        // Until every thread is done, or someone insists. `chores` moves in here,
        // because `stop` waits for it too, until its time is up and it is dropped.
        let done = async { tokio::join!(stop.closed(), timeout(STOP_TIME, chores)) };
        tokio::select! { _ = done => {}, _ = told() => {} }
        if broken { Err("a part of the server crashed that all visitors need, so it has stopped. Whatever started it should do that again".into()) } else { Ok(()) }
    });
    // Dropping it would wait for the name of a server that is still looked up.
    main.shutdown_background();
    done
}

/// Set when something has ended that has to go on until the server stops.
static BROKEN: Notify = Notify::const_new();
/// Whoever answers visitors holds one of these. A crash lets go of it too. Without
/// this, the server would go on with one thread less each time, and in the end with
/// none, and from the outside it would look as if it runs.
struct Needed(watch::Receiver<bool>);
impl Drop for Needed {
    fn drop(&mut self) {
        if !*self.0.borrow() {
            BROKEN.notify_one();
        }
    }
}

/// Set when there is new mail to send.
pub(crate) static MAILED: Notify = Notify::const_new();
const TIDY_AGAIN: Duration = Duration::from_secs(1800);

/// Runs `f`. `None` if it panics, which then ends nothing else.
pub(crate) async fn caught<T>(f: impl Future<Output = T>) -> Option<T> {
    let mut f = std::pin::pin!(f);
    std::future::poll_fn(|c| catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(c))).map_or(Poll::Ready(None), |p| p.map(Some))).await
}

/// The work besides answering, until the server stops: sending mail, and
/// removing what nobody needs any more. Neither waits for the other.
async fn chores<A: App>(database: &Database, stop: watch::Receiver<bool>) {
    let has = |name| A::NEEDS.tables.iter().any(|t| t.name == name);
    let (files, jobs) = (has(crate::FILES_TABLE.name), has("op_job"));
    let (one, two) = (stop.clone(), stop.clone());
    let mail = async {
        #[cfg(feature = "outside")]
        if A::MAIL {
            crate::mail::work(database, one).await;
        }
        #[cfg(not(feature = "outside"))]
        drop(one);
    };
    let live = async {
        if !A::LIVE.is_empty() {
            let mut stop = stop.clone();
            tokio::select! { _ = crate::live::work(database) => {}, _ = stop.wait_for(|s| *s) => {} }
        }
    };
    let visits = async {
        if let Some(v) = const { &A::VISITS } {
            crate::visits::work(database, v, stop.clone()).await;
        }
    };
    let mut end = stop.clone();
    let _ = tokio::join!(mail, live, visits, tidying(database, files, A::MAIL, jobs, two), end.wait_for(|s| *s));
}
async fn tidying(database: &Database, files: bool, mail: bool, jobs: bool, mut stop: watch::Receiver<bool>) {
    if !files && !mail && !jobs {
        return;
    }
    loop {
        let work = async {
            // Only for this, because it is done long before the next time.
            let db = crate::connect(database).await?;
            #[cfg(feature = "outside")]
            if mail {
                crate::mail::tidy(&db).await.map_err(|e| format!("old mail stays for now: {}", crate::why(&e)))?;
            }
            #[cfg(feature = "jobs")]
            if jobs {
                crate::jobs::tidy(&db).await.map_err(|e| format!("jobs that did not work stay for now: {}", crate::why(&e)))?;
            }
            if files {
                crate::upload::tidy(&db, &stop).await.map_err(|e| format!("files that nobody needs stay for now: {}", crate::why(&e)))?;
            }
            Ok::<(), String>(())
        };
        if let Err(why) = caught(work).await.unwrap_or(Err("this work crashed".into())) {
            log!("[later] {}", why.escape_debug());
        }
        if timeout(TIDY_AGAIN, stop.wait_for(|s| *s)).await.is_ok() {
            return;
        }
    }
}

#[cfg(test)]
#[test]
fn a_crash_ends_only_that_work() {
    let run = |f| tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f);
    run(async {
        assert_eq!(caught(async { 5 }).await, Some(5));
        assert_eq!(caught(async { [5][std::env::args().count() + 1] }).await, None);
    })
}

#[cfg(test)]
#[test]
fn a_thread_that_crashes_is_noticed() {
    let (stop, stopping) = watch::channel(false);
    let run = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    let noticed = || run.block_on(async { timeout(Duration::from_millis(50), BROKEN.notified()).await.is_ok() });
    let ends = |crash: bool| {
        let needed = Needed(stopping.clone());
        _ = std::thread::spawn(move || {
            let _needed = needed;
            assert!(!crash, "on purpose");
        }).join();
    };
    ends(true);
    assert!(noticed());
    // Without a crash it should not end either, as long as nobody stops the server.
    ends(false);
    assert!(noticed());
    stop.send_replace(true);
    ends(false);
    assert!(!noticed());
}

#[cfg(test)]
#[test]
fn only_the_whole_name_is_this_computer() {
    let at = |host: &str| at_home(Some(&HeaderValue::from_str(host).unwrap()));
    for host in ["localhost", "LOCALHOST:8080", "app.localhost", "127.0.0.1", "127.0.0.1:80", "[::1]", "[::1]:8080"] {
        assert!(at(host), "{host}");
    }
    for host in ["localhost.example.org", "localhost.example.org:443", "notlocalhost", "localhost:x", "example.org", "", "127.0.0.10", "[::2]"] {
        assert!(!at(host), "{host}");
    }
    assert!(!at_home(None));
}

#[cfg(test)]
#[test]
fn names_while_someone_writes() {
    let takes = |host: &str, site: &str| own_name(Some(&HeaderValue::from_str(host).unwrap()), site);
    // A phone gets there by a number, and a tunnel by the name that OP_URL says.
    for host in ["localhost:8080", "app.localhost", "127.0.0.1:8080", "[::1]:8080", "192.168.1.5:8080", "10.0.0.7", "[fd00::1]:8080"] {
        assert!(takes(host, "http://localhost:8080"), "{host}");
    }
    for host in ["site.example", "site.example:8080", "SITE.example"] {
        assert!(takes(host, "https://site.example") && takes(host, "http://site.example:9090") && !takes(host, "http://localhost:8080"), "{host}");
    }
    for host in ["other.example", "site.example.org", "localhost.example", "127.0.0.1.example", "192.168.1.5.example:80", "1.2.3", "", ":8080", "[::1].example", "laptop"] {
        assert!(!takes(host, "https://site.example") && !takes(host, ""), "{host}");
    }
    assert!(own_name(None, "") && !own_name(Some(&HeaderValue::from_bytes(b"\xff").unwrap()), ""));
}

#[cfg(test)]
#[test]
fn settings_of_the_server_have_a_range() {
    // No other test reads these names, so setting them here disturbs nobody.
    // Where the tests run, none of these is set, so each gives what the server worked out.
    assert!(NUMBERS.iter().all(|n| std::env::var_os(n.0).is_some() || number(n.0, 7) == Ok(7)));
    assert!(number("OP_NO_SUCH_NUMBER", 7).is_err());
    assert_eq!(longest(8192 * 10), BODY_TIME + Duration::from_secs(10));
}

fn test<A: App>() -> Result<(), String> {
    // What crashed, for the line that says which test it was.
    crate::crash::quiet();
    // Only the defaults, so that a test gives the same on every computer.
    A::settings(&Settings::new([]));
    if !cfg!(debug_assertions) {
        return Err("this program was built to go online, so its tests are not in it. `oplang test` runs them".into());
    }
    let tests = A::TESTS;
    let mut failed = 0;
    for (n, (name, pages)) in tests.iter().enumerate() {
        let r = catch_unwind(AssertUnwindSafe(|| crate::steps::run::<A>(n, *pages))).unwrap_or_else(|_| Err(format!("crashed: {}", crate::crash::why())));
        match r {
            Ok(()) => say!("pass  {name}"),
            Err(e) => {
                failed += 1;
                say!("FAIL  {name}: {e}");
            }
        }
    }
    say!("{} passed, {failed} failed", tests.len() - failed);
    if failed > 0 {
        return Err("some tests failed".into());
    }
    Ok(())
}

pub fn main<A: App>(made: &'static crate::Made) -> std::process::ExitCode {
    crate::crash::listen(made);
    match run::<A>() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            log!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
