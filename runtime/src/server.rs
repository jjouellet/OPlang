//! HTTP/1.1 server: one single-threaded event loop per core, nothing shared.
use crate::{Ctx, Pool, Reply, Stop, Table};
use bumpalo::Bump;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{self, HeaderName, HeaderValue};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::cell::RefCell;
use std::convert::Infallible;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{timeout, Sleep};

const MAX_BODY: usize = 1 << 20;
const MAX_ARENA: usize = 64 << 20;
const KEEP_ARENA: usize = 1 << 20;
const BODY_TIME: Duration = Duration::from_secs(15);
const REQUEST_TIME: Duration = Duration::from_secs(30);
/// Arenas kept for reuse, per thread.
const KEEP_ARENAS: usize = 64;

/// What the compiler generates for a program.
pub trait App: 'static {
    const TABLES: &'static [Table];
    const STYLE: &'static str;
    /// Where to send people who need to sign in, if the app has such a page.
    const LOGIN: Option<&'static str>;
    fn handle<'a>(cx: &'a Ctx<'a>) -> impl Future<Output = Result<Reply<'a>, Stop>>;
    /// Runs the program's tests. Returns (name, failure).
    fn tests() -> Vec<(&'static str, fn(&Ctx) -> Result<(), String>)>;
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
}

struct Worker {
    pool: Rc<Pool>,
    arenas: RefCell<Vec<Bump>>,
}

type Out = Response<Full<Bytes>>;

const SECURITY: [(HeaderName, &str); 4] = [
    (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'self'; img-src 'self' https:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
];

fn respond(status: u16, kind: &'static str, body: Bytes) -> Out {
    let mut r = Response::new(Full::new(body));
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
async fn guarded<T>(f: impl Future<Output = Result<T, Stop>>) -> Result<T, Stop> {
    let mut f = std::pin::pin!(f);
    let run = std::future::poll_fn(|c| match catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(c))) {
        Ok(p) => p,
        Err(_) => Poll::Ready(Err(Stop::Internal("the handler panicked".into()))),
    });
    timeout(REQUEST_TIME, run).await.unwrap_or(Err(Stop::Busy))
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
    if writes {
        if req.cross_site() {
            return error_page(403, "This request came from another site.");
        }
        match timeout(BODY_TIME, Limited::new(body, MAX_BODY).collect()).await {
            Ok(Ok(b)) => req.body = b.to_bytes(),
            Ok(Err(_)) => return error_page(413, "The request is too large."),
            Err(_) => return error_page(408, "The request took too long."),
        }
    }
    let mut arena = w.arenas.borrow_mut().pop().unwrap_or_default();
    arena.set_allocation_limit(Some(MAX_ARENA));
    let out = {
        let cx = Ctx::new(&arena, &req, &w.pool);
        finish::<A>(&cx).await
    };
    let mut spare = w.arenas.borrow_mut();
    if arena.allocated_bytes() <= KEEP_ARENA && spare.len() < KEEP_ARENAS {
        arena.reset();
        spare.push(arena);
    }
    drop(spare);
    out
}

async fn finish<'a, A: App>(cx: &'a Ctx<'a>) -> Out {
    let mut result = guarded(A::handle(cx)).await;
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
        Ok(Reply::Page(s)) => respond(200, HTML, Bytes::copy_from_slice(s.as_bytes())),
        Ok(Reply::Json(s)) => respond(200, "application/json", Bytes::copy_from_slice(s.as_bytes())),
        Ok(Reply::Redirect(to)) => redirect(to),
        Ok(Reply::Error(code, m)) => error_page(code, m),
        Err(Stop::NotFound) => error_page(404, "Not found."),
        Err(Stop::Forbidden) => error_page(403, "You do not have access to this."),
        Err(Stop::Conflict) => error_page(409, "This conflicts with a change that already happened."),
        Err(Stop::Busy) => {
            eprintln!("[busy] {} {}", cx.method(), cx.req.parts.uri.path().escape_debug());
            error_page(503, "The server is busy. Try again soon.")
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

/// Closes a connection whose client has stopped reading its answer.
struct Patient {
    stream: TcpStream,
    limit: Duration,
    stalled: Option<Pin<Box<Sleep>>>,
}
impl Patient {
    fn watch(&mut self, cx: &mut Context<'_>, r: Poll<std::io::Result<usize>>) -> Poll<std::io::Result<usize>> {
        if r.is_ready() {
            self.stalled = None;
            return r;
        }
        let limit = self.limit;
        let timer = self.stalled.get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
        timer.as_mut().poll(cx).map(|_| Err(std::io::ErrorKind::TimedOut.into()))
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
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[std::io::IoSlice<'_>]) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.stream).poll_write_vectored(cx, b);
        self.watch(cx, r)
    }
    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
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

async fn work<A: App>(listener: std::net::TcpListener, w: Rc<Worker>, conns: usize, limit: Duration) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let slots = Arc::new(tokio::sync::Semaphore::new(conns));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else { return Ok(()) };
        let (stream, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(_) => {
                // Usually out of file handles. Give connections time to close.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let w = w.clone();
        tokio::task::spawn_local(async move {
            let service = hyper::service::service_fn(|r| {
                let w = w.clone();
                async move { Ok::<_, Infallible>(answer::<A>(&w, r, peer.ip()).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(15))
                .pipeline_flush(true)
                .serve_connection(TokioIo::new(Patient { stream, limit, stalled: None }), service)
                .await;
            drop(slot);
        });
    }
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
    let threads = setting("OP_THREADS", std::thread::available_parallelism().map_or(1, |n| n.get()))?.max(1);
    let readers = setting("OP_READERS", 2usize)?.max(1);
    let writers = setting("OP_WRITERS", 2usize)?.max(1);
    let extra = setting("OP_EXTRA_READERS", 16usize)?;
    let limit = Duration::from_secs(setting("OP_STALL_SECONDS", 20u64)?.max(1));
    drop(listen(addr, true).map_err(|e| format!("cannot listen on {addr}: {e}"))?);
    for _ in 0..threads {
        let listener = listen(addr, false).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
        let (rt, config) = (rt()?, config.clone());
        std::thread::spawn(move || {
            let w = Rc::new(Worker { pool: Pool::new(config, readers, extra, writers), arenas: Default::default() });
            tokio::task::LocalSet::new().block_on(&rt, work::<A>(listener, w, 8192, limit))
        });
    }
    println!("Listening on http://{addr} with {threads} threads");
    main.block_on(async {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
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
