//! Other servers: connections to them, and calls to the services that a program
//! declares. Where a call goes is never up to a visitor.
use crate::limits::{lock, share, Place, Places, Room};
use crate::server::{receive, REQUEST_TIME};
use crate::{parse, Bad, Ctx, Json, Map, Put, Stop, ToJson};
use bytes::Bytes;
use http_body_util::Full;
use hyper::client::conn::http1::{handshake, SendRequest};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use unicode_normalization::UnicodeNormalization;

const CONNECT_TIME: Duration = Duration::from_secs(5);
/// To find out where a server is. When that question gets lost on the way, the
/// system asks again after 5 seconds.
const FIND_TIME: Duration = Duration::from_secs(10);
/// How long to wait for one address of a server before the next one is tried too,
/// how many are tried at most, and how many of them at the same time.
const NEXT: Duration = Duration::from_millis(300);
const ADDRESSES: usize = 8;
const TRIES: usize = 2;
/// How long to remember where a server is.
const FOUND: Duration = Duration::from_secs(10);
/// For a whole call. Someone is waiting for the page.
const CALL_TIME: Duration = Duration::from_secs(10);
/// What a request gets after its time is up, if it has told a service to do
/// something: enough for a last call, and then as much as any other.
const MORE_TIME: Duration = CALL_TIME.saturating_add(REQUEST_TIME);
const MAX_ANSWER: usize = 5 << 20;
/// Most calls at the same time, for all threads together. One visitor gets a
/// part of them, so nobody can keep everyone else waiting for a slow service.
const MOST_CALLS: usize = 500;
static MAY_CALL: AtomicUsize = AtomicUsize::new(MOST_CALLS);
static CALLS: Places = LazyLock::new(Default::default);
/// Large answers of services that are coming in.
static HEARD: Places = LazyLock::new(Default::default);
/// Open connections that each thread keeps, and for how long.
const KEEP: usize = 16;
static MAY_KEEP: AtomicUsize = AtomicUsize::new(KEEP);
const KEEP_TIME: Duration = Duration::from_secs(20);

/// How many connections to services there can be, for a server that may have
/// `files` open: at most three eighths of them. Called before the first request.
pub(crate) fn lines(files: usize, threads: usize) -> usize {
    let calls = MOST_CALLS.min(files / 8);
    let keep = KEEP.min(calls / threads);
    MAY_CALL.store(calls, Relaxed);
    MAY_KEEP.store(keep, Relaxed);
    TRIES * calls + threads * keep
}

// ---- connections ------------------------------------------------------------

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

static TLS: OnceLock<TlsConnector> = OnceLock::new();

/// Gets ready to look whether a server is the one it says.
pub(crate) fn trust() -> Result<(), String> {
    let _ = TLS.set(crate::tls::services()?.into());
    Ok(())
}

type Found = Option<(Instant, Vec<SocketAddr>)>;
/// Another server, and where it was found the last time.
pub(crate) struct Host {
    /// Without the brackets that an address puts around it.
    pub name: String,
    pub port: u16,
    found: Arc<Mutex<Found>>,
    /// The system looks up a name on a thread of its own, and nobody can stop it.
    /// If that hangs, it may not take all the threads: passwords need them too.
    lookups: Arc<Semaphore>,
}
impl Host {
    pub(crate) fn new(name: &str, port: u16) -> Host {
        Host { name: name.trim_matches(['[', ']']).into(), port, found: Arc::default(), lookups: Arc::new(Semaphore::new(2)) }
    }
    fn known(&self) -> Option<Vec<SocketAddr>> {
        lock(&self.found).as_ref().filter(|(since, _)| since.elapsed() < FOUND).map(|f| f.1.clone())
    }
    async fn find(&self) -> Result<Vec<SocketAddr>, String> {
        if let Ok(ip) = self.name.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, self.port)]);
        }
        if let Some(all) = self.known() {
            return Ok(all);
        }
        let slot = self.lookups.clone().acquire_owned().await.map_err(|e| e.to_string())?;
        // Someone else may have found it in the meantime.
        if let Some(all) = self.known() {
            return Ok(all);
        }
        let (name, port, found) = (self.name.clone(), self.port, self.found.clone());
        let look = move || {
            // It has the slot until it is done, also if nobody waits for it any more.
            let _slot = slot;
            let all: Vec<_> = (&*name, port).to_socket_addrs()?.take(ADDRESSES).collect();
            *lock(&found) = Some((Instant::now(), all.clone()));
            Ok(all)
        };
        let all: std::io::Result<_> = tokio::task::spawn_blocking(look).await.map_err(|e| e.to_string())?;
        all.map_err(|e| format!("cannot find it: {e}"))
    }
    /// A server can have several addresses, and some of them can be dead.
    async fn reach(all: Vec<SocketAddr>) -> Result<TcpStream, String> {
        let (mut next, mut tries, mut why) = (all.into_iter(), VecDeque::new(), "it has no address".to_string());
        loop {
            match next.next() {
                Some(a) => {
                    // Each is an open file. The oldest had its chance.
                    if tries.len() == TRIES {
                        tries.pop_front();
                    }
                    tries.push_back(Box::pin(TcpStream::connect(a)));
                }
                None if tries.is_empty() => return Err(format!("cannot connect: {why}")),
                None => {}
            }
            let any = poll_fn(|c| {
                let done = tries.iter_mut().enumerate().find_map(|(i, t)| match t.as_mut().poll(c) {
                    Poll::Ready(r) => Some((i, r)),
                    Poll::Pending => None,
                });
                let Some((i, r)) = done else { return Poll::Pending };
                tries.remove(i);
                Poll::Ready(r)
            });
            match timeout(if next.len() > 0 { NEXT } else { CONNECT_TIME }, any).await {
                Ok(Ok(c)) => return Ok(c),
                Ok(Err(e)) => why = e.to_string(),
                Err(_) => {}
            }
        }
    }
    pub(crate) async fn connect(&self) -> Result<TcpStream, String> {
        let c = async {
            let all = timeout(FIND_TIME, self.find()).await.map_err(|_| "cannot find it in time")??;
            timeout(CONNECT_TIME, Self::reach(all)).await.map_err(|_| "cannot connect in time")?
        };
        let c = c.await;
        match &c {
            Ok(c) => _ = c.set_nodelay(true),
            // It may have moved.
            Err(_) => *lock(&self.found) = None,
        }
        c
    }
}
/// Goes on in secret, with the server of that name and nobody else.
pub(crate) async fn secure(host: &Host, c: impl Stream + 'static) -> Result<Box<dyn Stream>, String> {
    let name = ServerName::try_from(host.name.clone()).map_err(|e| e.to_string())?;
    let c = TLS.get().ok_or("not ready")?.connect(name, c);
    let c = timeout(CONNECT_TIME, c).await.map_err(|_| "no secure connection in time")?;
    Ok(Box::new(c.map_err(|e| format!("no secure connection: {e}"))?))
}

// ---- services ---------------------------------------------------------------

/// A service that the program declares. Where it is and what every call has to
/// say are settled before the first request.
pub struct Service {
    name: &'static str,
    to: OnceLock<To>,
}
struct To {
    tls: bool,
    host: Host,
    /// Host and port, as the service wants to see them.
    authority: HeaderValue,
    /// What comes before every path, without a `/` at its end.
    base: String,
    headers: HeaderMap,
}
impl Service {
    pub const fn new(name: &'static str) -> Self {
        Service { name, to: OnceLock::new() }
    }
    /// `address` can come from a setting, and the headers can have keys in them.
    pub fn start(&self, address: &str, headers: &[(&'static str, String)]) -> Result<(), String> {
        let wrong = |why: &str| format!("the service {}: {why}", self.name);
        let a = parse::service(address).map_err(|why| wrong(&format!("its address {why}")))?;
        let mut all = HeaderMap::new();
        for (name, value) in headers {
            let mut v = HeaderValue::from_str(value).map_err(|_| wrong(&format!("the value of `{name}` cannot be in a header")))?;
            // Then no log shows it by accident.
            v.set_sensitive(true);
            all.insert(HeaderName::from_static(name), v);
        }
        let authority = a.authority.parse().map_err(|_| wrong("its address is not valid"))?;
        let _ = self.to.set(To { tls: a.tls, host: Host::new(a.host, a.port), authority, base: a.base.into(), headers: all });
        Ok(())
    }
}
/// `Basic` and the base64 of `name:key`.
pub fn basic(s: &str) -> String {
    use base64::Engine;
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(s))
}

/// Most letters in the value of a header.
const LONGEST_HEADER: usize = 8000;
/// The headers of one call. A value can come from a visitor, and may not begin another line.
fn headers(own: &[(&'static str, &str)]) -> Result<HeaderMap, Stop> {
    let one = |(name, value): &(&'static str, &str)| {
        let fits = value.len() <= LONGEST_HEADER && value.bytes().all(|b| matches!(b, b' '..=b'~'));
        let mut v = HeaderValue::from_str(value).ok().filter(|_| fits)?;
        v.set_sensitive(true);
        Some((HeaderName::from_static(name), v))
    };
    own.iter().map(one).collect::<Option<_>>().ok_or_else(|| Stop::Invalid("Something here can only have plain letters, digits and signs, and is not too long.".into()))
}

/// What a call sends.
pub struct Sent(&'static str, Bytes);
pub fn as_json<'a>(cx: &Ctx<'a>, v: impl ToJson) -> Option<Sent> {
    let mut o = cx.buf();
    v.json(&mut o, false);
    Some(Sent("application/json", Bytes::copy_from_slice(o.as_bytes())))
}
pub fn as_form<'a>(cx: &Ctx<'a>, v: Map<'a, &'a str, &'a str>) -> Option<Sent> {
    let mut o = cx.buf();
    for (k, v) in v.iter() {
        if !o.is_empty() {
            o.push('&');
        }
        k.url(&mut o);
        o.push('=');
        v.url(&mut o);
    }
    Some(Sent("application/x-www-form-urlencoded", Bytes::copy_from_slice(o.as_bytes())))
}

/// What a service answered. Without an answer, the status is 0.
#[derive(Clone, Copy)]
pub struct HttpAnswer<'a> {
    service: &'static str,
    status: i64,
    text: Option<&'a str>,
}
impl<'a> HttpAnswer<'a> {
    pub fn status(self) -> i64 {
        self.status
    }
    pub fn ok(self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn text(self) -> Option<&'a str> {
        self.text
    }
    /// What it says, as a type of the program. `well` tells which answers to
    /// read, so that a message about an error cannot pass for a result.
    pub fn read<T>(self, cx: &Ctx<'a>, well: bool, read: impl FnOnce(&mut Json<'a>) -> Result<T, Bad>) -> Option<T> {
        if self.ok() != well || self.status == 0 {
            return None;
        }
        let read = Json::read(cx.arena, self.text.unwrap_or(""), true, read);
        // This says where something else was expected, and not what was there.
        read.map_err(|why| log!("[service] {}: an answer with status {} is not what the program expects. {}", self.service, self.status, why.to_string().escape_debug())).ok()
    }
}

type Line = SendRequest<Full<Bytes>>;
thread_local! {
    static IDLE: RefCell<Vec<(&'static str, Instant, Line)>> = const { RefCell::new(Vec::new()) };
}
fn idle(name: &str) -> Option<Line> {
    IDLE.with_borrow_mut(|all| {
        all.retain(|(_, since, line)| since.elapsed() < KEEP_TIME && !line.is_closed());
        let n = all.iter().rposition(|(of, _, line)| *of == name && line.is_ready())?;
        Some(all.swap_remove(n).2)
    })
}
fn keep(name: &'static str, line: Line) {
    IDLE.with_borrow_mut(|all| {
        all.push((name, Instant::now(), line));
        if all.len() > MAY_KEEP.load(Relaxed) {
            all.remove(0);
        }
    })
}

impl To {
    async fn line(&self) -> Result<Line, String> {
        let tcp = self.host.connect().await?;
        let c = if self.tls { secure(&self.host, tcp).await? } else { Box::new(tcp) };
        let (line, work) = handshake(TokioIo::new(c)).await.map_err(|e| e.to_string())?;
        tokio::task::spawn_local(async move {
            let _ = work.await;
        });
        Ok(line)
    }
    fn request(&self, method: &Method, path: &str, sent: &Option<Sent>, own: &HeaderMap) -> Result<Request<Full<Bytes>>, String> {
        let mut r = Request::builder().method(method).uri(format!("{}{path}", self.base));
        let h = r.headers_mut().ok_or("this address does not work")?;
        h.insert(header::HOST, self.authority.clone());
        h.insert(header::USER_AGENT, HeaderValue::from_static("OPlang"));
        h.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(Sent(kind, _)) = sent {
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        }
        h.extend(self.headers.clone());
        h.extend(own.clone());
        r.body(Full::new(sent.as_ref().map_or(Bytes::new(), |s| s.1.clone()))).map_err(|e| e.to_string())
    }
    async fn call(&self, name: &'static str, method: &Method, path: &str, sent: Option<Sent>, own: &HeaderMap, room: &mut Room) -> Result<(u16, Bytes), String> {
        // The service can hang up at the moment that we use an old connection.
        // Trying again on a new one is only right if it cannot have seen the call,
        // or if the call changes nothing.
        let mut answer = None;
        if let Some(mut line) = idle(name) {
            match line.try_send_request(self.request(method, path, &sent, own)?).await {
                Ok(r) => answer = Some((r, line)),
                Err(mut e) => {
                    if e.take_message().is_none() && *method != Method::GET {
                        return Err(e.error().to_string());
                    }
                }
            }
        }
        let (r, line): (Response<_>, Line) = match answer {
            Some(a) => a,
            None => {
                let mut line = self.line().await?;
                (line.send_request(self.request(method, path, &sent, own)?).await.map_err(|e| e.to_string())?, line)
            }
        };
        let status = r.status().as_u16();
        let body = receive(&mut r.into_body(), MAX_ANSWER, room).await.map_err(|(why, _)| match why {
            413 => "the answer is larger than 5 MB",
            400 => "the answer broke off",
            408 => "the answer comes too slowly",
            _ => "there is no memory left for the answer",
        })?;
        keep(name, line);
        Ok((status, body))
    }
}

/// What a receiver counts as. `+1 555 01`, `+1-555-01` and `00155501` are the same phone, so
/// only letters and digits say who it is, without the zeros in front.
fn receiver(to: &str) -> String {
    if to.contains('@') {
        return to.to_lowercase();
    }
    // There are wide digits too, and some services take those.
    let all: String = to.nfkc().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    all.trim_start_matches('0').to_string()
}

impl<'a> Ctx<'a> {
    /// Takes the places that this request needs to call a service.
    fn may_call(&self) -> Result<Place, Stop> {
        if self.sure() && self.until.get() < tokio::time::Instant::now() + MORE_TIME {
            return Err(Stop::Busy);
        }
        let place = Place::take(&CALLS, self.req.visitor(), 1, MAY_CALL.load(Relaxed)).ok_or(Stop::Busy)?;
        self.step_aside()?;
        Ok(place)
    }
    /// A message to someone, which a service sends. Counts like a mail to `to`, so that nobody
    /// can fill someone's phone with them, or cost the owner of the site any amount of money.
    /// One that is too much is left out, as if the service had not answered.
    #[allow(clippy::too_many_arguments)]
    pub async fn message(&self, to: &str, ours: bool, s: &'static Service, method: Method, path: &str, sent: Option<Sent>, own: &[(&'static str, &str)]) -> Result<HttpAnswer<'a>, Stop> {
        if !ours && !self.signed.get() && (self.mails_before()?.is_none() || !self.may_mail(&receiver(to))) {
            log!("[service] {}: not called, because the same person already got 10 messages in 5 minutes, or caused too many", s.name);
            return Ok(HttpAnswer { service: s.name, status: 0, text: None });
        }
        self.ask(s, method, path, sent, own).await
    }
    pub async fn ask(&self, s: &'static Service, method: Method, path: &str, sent: Option<Sent>, own: &[(&'static str, &str)]) -> Result<HttpAnswer<'a>, Stop> {
        let own = headers(own)?;
        let to = s.to.get().ok_or_else(|| Stop::Internal("a service is not ready".into()))?;
        let none = HttpAnswer { service: s.name, status: 0, text: None };
        let _place = match self.may_call() {
            Ok(place) => place,
            // It has to go on, so for the program this is a call without an answer.
            Err(why) => {
                self.busy().map_err(|_| why)?;
                log!("[service] {}: not called, because the server is busy or this request has taken too long", s.name);
                return Ok(none);
            }
        };
        if let Some(sure) = self.req.sure.as_ref().filter(|s| method != Method::GET && !s.get()) {
            self.insist().await?;
            sure.set();
            // From now on, all of the time before is for calls, and this is for
            // saving what came out of them.
            self.until.set(self.until.get() + MORE_TIME);
        }
        let mut room = Room::new(&HEARD, self.req.visitor(), share(8));
        let answer = timeout(CALL_TIME, to.call(s.name, &method, path, sent, &own, &mut room)).await;
        match answer.unwrap_or_else(|_| Err(format!("no answer within {} seconds", CALL_TIME.as_secs()))) {
            Ok((status, body)) => {
                let text = std::str::from_utf8(&body).ok().filter(|t| !t.contains('\0')).map(|t| &*self.arena.alloc_str(t));
                Ok(HttpAnswer { status: status.into(), text, ..none })
            }
            Err(why) => {
                log!("[service] {}: {}", s.name, why.escape_debug());
                Ok(none)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
    }
    #[test]
    fn a_number_is_the_same_however_someone_writes_it() {
        for to in ["+1 555 01", "+1-555-01", "(1) 555.01", "0015 5501", "\u{a0}+1\u{2009}55501", "+\u{ff11} 555 01"] {
            assert_eq!(receiver(to), "155501", "{to}");
        }
        assert_eq!(receiver("WhatsApp:+1 555 01"), receiver("whatsapp:+155501"));
        assert_ne!(receiver("+1 555 02"), receiver("+1 555 01"));
        assert_ne!(receiver("a.b@example.com"), receiver("ab@example.com"));
    }
    async fn listening() -> (tokio::net::TcpListener, SocketAddr) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        (l, at)
    }
    fn at(all: &[SocketAddr]) -> Host {
        let host = Host::new("shop.example", 1);
        *lock(&host.found) = Some((Instant::now(), all.to_vec()));
        host
    }

    #[test]
    fn every_address_gets_a_try() {
        run(async {
            let (_l, works) = listening().await;
            // Nobody listens at the first one any more, and nobody is behind the
            // second. That one is only for documents.
            let refuses = listening().await.1;
            let silent: SocketAddr = "192.0.2.1:80".parse().unwrap();
            for all in [&[works][..], &[refuses, works], &[silent, works], &[silent, refuses, works]] {
                let start = Instant::now();
                assert_eq!(at(all).connect().await.unwrap().peer_addr().unwrap(), works);
                assert!(start.elapsed() < Duration::from_secs(2), "{all:?}");
            }
            let host = at(&[refuses]);
            assert!(host.connect().await.unwrap_err().starts_with("cannot connect: "));
            // Next time it looks again where that is.
            assert!(host.known().is_none() && at(&[]).connect().await.is_err());
            let host = Host::new("[::1]", 80);
            assert_eq!((&*host.name, host.find().await.unwrap()), ("::1", vec!["[::1]:80".parse().unwrap()]));
        })
    }

    #[test]
    fn few_tries_at_a_time() {
        run(async {
            let (_l, works) = listening().await;
            // Nobody is behind these, and each try is an open file.
            let silent = (1..ADDRESSES as u8).map(|n| SocketAddr::from(([192, 0, 2, n], works.port())));
            let (host, mut most) = (at(&silent.chain([works]).collect::<Vec<_>>()), 0);
            let mut c = std::pin::pin!(host.connect());
            let c = loop {
                match timeout(Duration::from_millis(40), c.as_mut()).await {
                    Ok(c) => break c.unwrap(),
                    Err(_) => {
                        let open = std::fs::read_to_string("/proc/self/net/tcp").unwrap();
                        // While other tests open and close theirs, the kernel can list one twice.
                        // Each has an address of its own on this side.
                        let to = format!("0200C0:{:04X} 02 ", works.port());
                        let ours: std::collections::HashSet<&str> = open.lines().filter(|l| l.contains(&to)).filter_map(|l| l.split_whitespace().nth(1)).collect();
                        most = most.max(ours.len());
                    }
                }
            };
            assert!(c.peer_addr().unwrap() == works && most <= 2, "{most}");
        })
    }

    #[test]
    fn headers_of_one_call() {
        let all = headers(&[("x-a", "a b~"), ("x-b", "")]).unwrap();
        assert!(all.len() == 2 && all["x-a"] == "a b~" && all["x-a"].is_sensitive());
        for wrong in ["a\r\nx-c: 1", "a\nb", "a\rb", "a\tb", "\0", "\u{e9}", "\u{7f}", &"x".repeat(LONGEST_HEADER + 1)] {
            assert!(matches!(headers(&[("x-a", wrong)]), Err(Stop::Invalid(_))), "{wrong:?}");
        }
    }

    #[test]
    fn a_call_leaves_time_to_save() {
        let (parts, _) = Request::new(()).into_parts();
        let sure = std::rc::Rc::new(crate::server::Sure::default());
        let req = crate::server::Req::new(parts, [127, 0, 0, 1].into(), Some(sure.clone()));
        let (arena, pool) = (bumpalo::Bump::new(), crate::db::Pool::new(crate::tls::Database::none(), 1, 0, 1, 0));
        let cx = Ctx::new(&arena, &req, &pool);
        let may = |seconds: u64| {
            cx.until.set(tokio::time::Instant::now() + Duration::from_secs(seconds));
            cx.may_call().is_ok()
        };
        assert!(may(1));
        sure.set();
        assert!(!may(39) && may(41));
    }

    #[test]
    fn few_lookups_at_a_time() {
        run(async {
            let host = Host::new("localhost", 80);
            let slots = host.lookups.clone();
            let hanging = [slots.clone().acquire_owned().await, slots.clone().acquire_owned().await];
            // Both are still looking, so nobody else begins with it too.
            assert!(timeout(Duration::from_millis(50), host.find()).await.is_err());
            drop(hanging);
            assert!(host.find().await.unwrap().iter().all(|a| a.ip().is_loopback()));
            assert!(host.known().is_some() && slots.available_permits() == 2);
        })
    }

    #[test]
    fn connections_are_files_too() {
        // All of these are only counted, so other tests do not notice.
        assert_eq!([lines(1024, 16), lines(1024, 200), lines(1 << 20, 16)], [384, 256, 1256]);
    }
}
