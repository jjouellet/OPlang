//! HTTP/1.1 server: one single-threaded event loop per core, nothing shared.
use crate::limits::{address, divide, local, memory, outgoing, owner, share, tight, Held, Shares, MEMORY, PROXIES, SMALL};
use crate::{Ctx, Pool, Reply, Stop, Table};
use bumpalo::Bump;
use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Once};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{watch, Notify, Semaphore};
use tokio::time::{timeout, Sleep};

const MAX_BODY: usize = 1 << 20;
/// Largest head of a request, and largest piece of an answer that goes out at once.
const PIECE: usize = 32 << 10;
const MAX_ARENA: usize = 64 << 20;
const KEEP_ARENA: usize = 1 << 20;
const BODY_TIME: Duration = Duration::from_secs(15);
const REQUEST_TIME: Duration = Duration::from_secs(30);
/// Arenas kept for reuse, per thread.
const KEEP_ARENAS: usize = 64;
/// Most connections each thread keeps open, if there may be that many files.
const CONNECTIONS: usize = 8192;
/// How long requests get to finish when the server stops. Docker waits 10 s.
const STOP_TIME: Duration = Duration::from_secs(8);

pub type Test = (&'static str, fn(&Ctx) -> Result<(), String>);

/// What the compiler generates for a program.
pub trait App: 'static {
    const TABLES: &'static [Table];
    /// Whether a query works out the day in a time zone.
    const ZONES: bool;
    const STYLE: &'static str;
    /// Where to send people who need to sign in, if the app has such a page.
    const LOGIN: Option<&'static str>;
    fn handle<'a>(cx: &'a Ctx<'a>) -> impl Future<Output = Result<Reply<'a>, Stop>>;
    /// Runs the program's tests. Returns (name, failure).
    fn tests() -> Vec<Test>;
}

pub struct Req {
    pub(crate) parts: Parts,
    pub(crate) body: Bytes,
    pub(crate) ip: IpAddr,
}
impl Req {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.parts.headers.get(name)?.to_str().ok()
    }
    /// Browsers say where a request came from. Refuse writes from other sites.
    fn cross_site(&self) -> bool {
        if let Some(s) = self.header("sec-fetch-site") {
            return s != "same-origin" && s != "none";
        }
        match self.header("origin") {
            None => false,
            Some(o) => o.split_once("://").map(|(_, h)| h) != self.header("host"),
        }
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
                HINT.call_once(|| eprintln!("[note] Requests come through a proxy, but OP_PROXIES is not set. Sign-in limits count all visitors as one until it is, usually to 1."));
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
}

/// A visitor's connection.
struct Guest(Rc<Worker>, IpAddr);
impl Drop for Guest {
    fn drop(&mut self) {
        self.0.guests.borrow_mut().leave(self.1);
    }
}

type Out = Response<Answer>;

/// What is left of an answer. It goes out in pieces, because hyper copies what
/// it is about to send, and nobody counts that copy.
struct Answer(Bytes);
impl Body for Answer {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        let n = self.0.len().min(PIECE);
        Poll::Ready((n > 0).then(|| Ok(Frame::data(self.0.split_to(n)))))
    }
    fn is_end_stream(&self) -> bool {
        self.0.is_empty()
    }
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.0.len() as u64)
    }
}

const SECURITY: [(HeaderName, &str); 4] = [
    (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'self'; img-src 'self' https:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
];

fn respond(status: u16, kind: &'static str, body: Bytes) -> Out {
    let mut r = Response::new(Answer(body));
    *r.status_mut() = hyper::StatusCode::from_u16(status).unwrap_or(hyper::StatusCode::INTERNAL_SERVER_ERROR);
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    for (k, v) in SECURITY {
        h.insert(k, HeaderValue::from_static(v));
    }
    r
}

const HTML: &str = "text/html; charset=utf-8";

fn error_page(status: u16, message: &str) -> Out {
    let arena = Bump::new();
    let mut o = crate::Buf::new_in(&arena);
    o.push_str("<!doctype html><meta charset=\"utf-8\"><title>Error</title><p>");
    crate::esc(&mut o, message);
    respond(status, HTML, Bytes::copy_from_slice(o.as_bytes()))
}

fn redirect(to: &str) -> Out {
    let mut r = respond(303, HTML, Bytes::new());
    match HeaderValue::from_str(to) {
        Ok(v) => {
            r.headers_mut().insert(header::LOCATION, v);
            r
        }
        Err(_) => error_page(500, "Something went wrong."),
    }
}

/// Runs a handler. A panic (overflow, bad index, loop budget, memory limit)
/// ends that request only.
async fn guarded<T>(cx: &Ctx<'_>, held: &mut Held, f: impl Future<Output = Result<T, Stop>>) -> Result<T, Stop> {
    let mut f = std::pin::pin!(f);
    let run = std::future::poll_fn(|c| {
        cx.paused();
        match catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(c))) {
            Ok(Poll::Pending) if !held.set(cx.arena.allocated_bytes()) => Poll::Ready(Err(Stop::Busy)),
            Ok(p) => p,
            Err(_) => Poll::Ready(Err(Stop::Internal("the handler panicked".into()))),
        }
    });
    timeout(REQUEST_TIME, run).await.unwrap_or(Err(Stop::Busy))
}

const BUSY: &str = "The server is busy. Try again soon.";

/// Reads what a request sends. Fails with the status and text to answer.
async fn receive(body: Incoming, held: &mut Held) -> Result<Bytes, (u16, &'static str)> {
    let (mut body, mut all) = (Limited::new(body, MAX_BODY), Vec::new());
    while let Some(part) = body.frame().await {
        let part = part.map_err(|_| (413, "The request is too large."))?;
        all.extend_from_slice(part.data_ref().map_or(&[], |d| d));
        if !held.set(all.capacity()) {
            return Err((503, BUSY));
        }
    }
    Ok(all.into())
}

async fn answer<A: App>(w: &Worker, req: Request<Incoming>, ip: IpAddr) -> Out {
    let (parts, body) = req.into_parts();
    if parts.uri.path() == "/_op/style.css" {
        let mut r = respond(200, "text/css; charset=utf-8", Bytes::from_static(A::STYLE.as_bytes()));
        let forever = HeaderValue::from_static("public, max-age=31536000, immutable");
        r.headers_mut().insert(header::CACHE_CONTROL, forever);
        return r;
    }
    let writes = parts.method != Method::GET && parts.method != Method::HEAD;
    let mut req = Req { parts, body: Bytes::new(), ip };
    let mut held = Held::default();
    if writes {
        if req.cross_site() {
            return error_page(403, "This request came from another site.");
        }
        match timeout(BODY_TIME, receive(body, &mut held)).await {
            Ok(Ok(b)) => req.body = b,
            Ok(Err((status, why))) => return error_page(status, why),
            Err(_) => return error_page(408, "The request took too long."),
        }
    }
    if tight() {
        w.arenas.borrow_mut().retain(|a| a.allocated_bytes() <= SMALL);
    }
    let mut arena = w.arenas.borrow_mut().pop().unwrap_or_default();
    arena.set_allocation_limit(Some(MAX_ARENA));
    let out = {
        let cx = Ctx::new(&arena, &req, &w.pool);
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
    let mut result = guarded(cx, &mut held, A::handle(cx)).await;
    let mut text = Bytes::new();
    if let Ok(Reply::Page(s) | Reply::Json(s)) = &result {
        // Before the commit, so that refusing to answer also undoes the work.
        match outgoing(s) {
            Some(b) => text = b,
            None => result = Err(Stop::Busy),
        }
    }
    let tx = cx.tx.borrow_mut().take();
    let mut ok = matches!(result, Ok(Reply::Page(_) | Reply::Json(_) | Reply::Redirect(_)));
    if let Some(tx) = tx {
        // Commit before answering, so success is never reported for lost work.
        if ok {
            if let Err(e) = tx.commit().await {
                result = Err(e);
                ok = false;
            }
        }
    }
    let mut out = match result {
        Ok(Reply::Page(_)) => respond(200, HTML, text),
        Ok(Reply::Json(_)) => respond(200, "application/json", text),
        Ok(Reply::Redirect(to)) => redirect(to),
        Ok(Reply::Error(code, m)) => error_page(code, m),
        Err(Stop::NotFound) => error_page(404, "Not found."),
        Err(Stop::Forbidden) => error_page(403, "You do not have access to this."),
        Err(Stop::Conflict) => error_page(409, "This conflicts with a change that already happened."),
        Err(Stop::Busy) => {
            eprintln!("[busy] {} {}", cx.method(), cx.req.parts.uri.path().escape_debug());
            error_page(503, BUSY)
        }
        Err(Stop::Invalid(m)) => error_page(400, &m),
        Err(Stop::SignIn) => match A::LOGIN {
            Some(to) if *cx.method() == Method::GET => redirect(to),
            _ => error_page(401, "You need to sign in."),
        },
        Err(Stop::Internal(m)) => {
            eprintln!("[error] {} {}: {}", cx.method(), cx.req.parts.uri.path().escape_debug(), m.escape_debug());
            error_page(500, "Something went wrong.")
        }
    };
    let h = out.headers_mut();
    // Browsers only listen to this when it comes over HTTPS. Not for
    // localhost, where it would also apply to every other program there.
    if !cx.req.parts.headers.get(header::HOST).is_some_and(|h| h.as_bytes().starts_with(b"localhost")) {
        h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=2592000"));
    }
    if cx.private.get() || !ok {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    }
    if let (true, Some(c)) = (ok, cx.cookie.borrow_mut().take()) {
        if let Ok(v) = HeaderValue::from_str(&c) {
            h.insert(header::SET_COOKIE, v);
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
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
            std::task::ready!(b.timer.as_mut().poll(cx));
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
fn listen(addr: SocketAddr, alone: bool) -> std::io::Result<std::net::TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    s.set_reuse_address(true)?;
    s.set_reuse_port(!alone)?;
    s.set_nonblocking(true)?;
    s.bind(&addr.into())?;
    s.listen(1024)?;
    Ok(s.into())
}

/// Serves connections, at most `places` at a time, until `stop` says so.
async fn work<A: App>(listener: std::net::TcpListener, w: Rc<Worker>, places: usize, limit: Duration, mut stop: watch::Receiver<bool>) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let slots = Arc::new(Semaphore::new(places));
    loop {
        let next = async { (slots.clone().acquire_owned().await, listener.accept().await) };
        let (slot, (stream, peer)) = tokio::select! {
            biased;
            _ = stop.wait_for(|s| *s) => break,
            next = next => match next {
                (Ok(slot), Ok(c)) => (slot, c),
                // Usually out of file handles. Give connections time to close.
                _ => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let who = owner(peer.ip());
        // Behind a proxy, all connections are the proxy's.
        let guest = if PROXIES.load(Relaxed) > 0 {
            None
        } else if w.guests.borrow_mut().enter(who, places) {
            Some(Guest(w.clone(), who))
        } else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let w = w.clone();
        tokio::task::spawn_local(async move {
            let asked = Rc::new(Cell::new(0));
            let service = hyper::service::service_fn(|r| {
                asked.set(asked.get() + 1);
                let w = w.clone();
                async move { Ok::<_, Infallible>(answer::<A>(&w, r, peer.ip()).await) }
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
            let (mut waiting, mut told) = (false, false);
            std::future::poll_fn(|c| {
                if !waiting {
                    // Once is enough to be woken when the server stops.
                    waiting = true;
                    let _ = stop.as_mut().poll(c);
                }
                if w.stopping.get() && !told {
                    told = true;
                    conn.as_mut().graceful_shutdown();
                }
                let done = conn.as_mut().poll(c).map(|_| ());
                // No need to wait for a client that never asked for anything.
                if told && asked.get() == 0 { Poll::Ready(()) } else { done }
            })
            .await;
            drop((slot, guest));
        });
    }
    // Nobody new gets in. Idle connections close, the others finish first.
    drop(listener);
    w.stopping.set(true);
    w.stop.notify_waiters();
    let _ = timeout(STOP_TIME, slots.acquire_many(places as u32)).await;
    Ok(())
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> Result<T, String> {
    match std::env::var(name) {
        Err(_) => Ok(default),
        Ok(v) => v.parse().map_err(|_| format!("{name} has an invalid value")),
    }
}

fn run<A: App>() -> Result<(), String> {
    let rt = || tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string());
    let command = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    if command == "test" {
        return test::<A>();
    }
    let main = rt()?;
    // Database connections. Without a database there is nothing to divide.
    let mut allowed = usize::MAX;
    let mut config = tokio_postgres::Config::new();
    if !A::TABLES.is_empty() {
        let url = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set")?;
        config = url.parse().map_err(|_| "DATABASE_URL is not a valid Postgres address")?;
        let mut client = main.block_on(crate::connect(&config))?;
        if command == "migrate" {
            main.block_on(crate::migrate(&mut client, A::TABLES))?;
            println!("The database is up to date.");
            return Ok(());
        }
        main.block_on(crate::verify(&client, A::TABLES))?;
        allowed = main.block_on(crate::db::allowed(&client)).unwrap_or(100);
        let unknown = if A::ZONES { main.block_on(crate::db::unknown_zones(&client)) } else { vec![] };
        if let Some(first) = unknown.first() {
            eprintln!("[note] The database does not know {} of the time zones, like {first}. A query with `.date_in(zone)` fails for them. Update Postgres.", unknown.len());
        }
        config.connect_timeout(Duration::from_secs(5));
        // Ours first, so options in DATABASE_URL are kept and win.
        let theirs = config.get_options().unwrap_or("").to_string();
        config.options(format!("-c statement_timeout=10000 -c idle_in_transaction_session_timeout=30000 {theirs}").trim());
        if config.get_tcp_user_timeout().is_none() {
            config.tcp_user_timeout(Duration::from_secs(30));
        }
        if A::TABLES.iter().any(|t| t.name == "user") {
            crate::auth::prepare();
        }
    }
    if command != "serve" {
        return Err(format!("unknown command `{command}`. Use serve, migrate or test."));
    }
    let addr = SocketAddr::new(setting("HOST", IpAddr::from([127, 0, 0, 1]))?, setting("PORT", 8080)?);
    MEMORY.store(setting("OP_MEMORY_MB", memory() >> 20)?.saturating_mul(1 << 20), Relaxed);
    // The rest is for other programs that use the database.
    let room = (allowed / 4 * 3).max(2);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Each works on one request at a time, which may fill a whole arena.
    let threads = setting("OP_THREADS", cores.min(room / 2).min(share(4) / MAX_ARENA))?.max(1);
    let (readers, writers, extra) = divide(room, threads);
    let readers = setting("OP_READERS", readers)?.max(1);
    let writers = setting("OP_WRITERS", writers)?.max(1);
    let extra = setting("OP_EXTRA_READERS", extra)?;
    let limit = Duration::from_secs(setting("OP_STALL_SECONDS", 20u64)?.max(1));
    PROXIES.store(setting("OP_PROXIES", 0)?, Relaxed);
    let most = threads * (readers + writers) + extra;
    if most > allowed {
        eprintln!("[note] This server may open {most} database connections, but the database allows {allowed}. Lower OP_THREADS, OP_READERS or OP_WRITERS.");
    }
    if threads == room / 2 && threads < cores {
        eprintln!("[note] The database allows {allowed} connections, enough for {threads} of the {cores} threads that this machine could run. Raise that limit to use them all.");
    }
    // A connection can take about 230 kB before anything of it is counted.
    let wanted = (share(4) / (240 << 10) / threads).clamp(16, CONNECTIONS);
    // Each is an open file. The usual limit of 1,024 can be raised without
    // asking anyone, up to a second limit that is often much higher.
    let others = 32 + 4 * threads + most;
    let files = rlimit::increase_nofile_limit((others + threads * wanted) as u64).unwrap_or(1024) as usize;
    let places = (files.saturating_sub(others) / threads).min(wanted);
    if places < 8 {
        return Err(format!("only {files} files may be open at a time, too few for {threads} threads. Raise that limit (ulimit -n), or lower OP_THREADS"));
    }
    if places < wanted {
        eprintln!("[note] Only {} visitors can be connected at a time, because {files} files may be open. Raise that limit (ulimit -n) for more.", places * threads);
    }
    drop(listen(addr, true).map_err(|e| format!("cannot listen on {addr}: {e}"))?);
    let (stop, stopping) = watch::channel(false);
    for _ in 0..threads {
        let listener = listen(addr, false).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
        let (rt, config, stop) = (rt()?, config.clone(), stopping.clone());
        std::thread::spawn(move || {
            let w = Rc::new(Worker {
                pool: Pool::new(config, readers, extra, writers),
                arenas: Default::default(),
                keep: (share(4) / threads / KEEP_ARENAS).min(KEEP_ARENA),
                guests: Default::default(),
                stopping: Cell::new(false),
                stop: Notify::new(),
            });
            tokio::task::LocalSet::new().block_on(&rt, work::<A>(listener, w, places, limit, stop))
        });
    }
    drop(stopping);
    println!("Listening on http://{addr} with {threads} threads");
    main.block_on(async {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut told = async || tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} };
        told().await;
        stop.send_replace(true);
        // Until every thread is done, or someone insists.
        tokio::select! { _ = stop.closed() => {}, _ = told() => {} }
        Ok(())
    })
}

fn test<A: App>() -> Result<(), String> {
    std::panic::set_hook(Box::new(|_| {}));
    let (parts, _) = Request::new(()).into_parts();
    let req = Req { parts, body: Bytes::new(), ip: IpAddr::from([127, 0, 0, 1]) };
    let pool = Pool::new(tokio_postgres::Config::new(), 1, 0, 1);
    let tests = A::tests();
    let mut failed = 0;
    for (name, f) in &tests {
        let arena = Bump::new();
        let cx = Ctx::new(&arena, &req, &pool);
        let r = catch_unwind(AssertUnwindSafe(|| f(&cx))).unwrap_or_else(|_| Err("crashed".into()));
        match r {
            Ok(()) => println!("pass  {name}"),
            Err(e) => {
                failed += 1;
                println!("FAIL  {name}: {e}");
            }
        }
    }
    println!("{} passed, {failed} failed", tests.len() - failed);
    if failed > 0 {
        return Err("some tests failed".into());
    }
    Ok(())
}

pub fn main<A: App>() -> std::process::ExitCode {
    match run::<A>() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
