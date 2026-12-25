//! Other servers: connections to them, and calls to the services that a program
//! declares. Where a call goes is never up to a visitor.
use crate::auth::{Place, Places};
use crate::limits::Held;
use crate::server::receive;
use crate::{parse, Bad, Buf, Ctx, Json, Map, Put, SecretKey, Stop, ToJson};
use bytes::Bytes;
use http_body_util::Full;
use hyper::client::conn::http1::{handshake, SendRequest};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use std::cell::RefCell;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

const CONNECT_TIME: Duration = Duration::from_secs(5);
/// For a whole call. Someone is waiting for the page.
const CALL_TIME: Duration = Duration::from_secs(10);
const MAX_ANSWER: usize = 5 << 20;
/// Most calls at the same time, for all threads together. One visitor gets a
/// part of them, so nobody can keep everyone else waiting for a slow service.
const MOST_CALLS: usize = 500;
static CALLS: Places = LazyLock::new(Default::default);
/// Open connections that each thread keeps, and for how long.
const KEEP: usize = 16;
const KEEP_TIME: Duration = Duration::from_secs(20);

// ---- connections ------------------------------------------------------------

pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

static TLS: OnceLock<TlsConnector> = OnceLock::new();

/// Whom to believe about who a server is: the same ones that browsers do, and
/// the file `OP_CA`, for servers inside a company.
pub(crate) fn trust() -> Result<(), String> {
    let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    if let Some(path) = std::env::var("OP_CA").ok().filter(|p| !p.is_empty()) {
        let wrong = |e: &dyn std::fmt::Display| format!("OP_CA has to be a file with certificates: {e}");
        for c in CertificateDer::pem_file_iter(&path).map_err(|e| wrong(&e))? {
            roots.add(c.map_err(|e| wrong(&e))?).map_err(|e| wrong(&e))?;
        }
    }
    let how = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let how = how.with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    let _ = TLS.set(Arc::new(how.with_root_certificates(roots).with_no_client_auth()).into());
    Ok(())
}
/// The name of a server without the brackets that an address puts around it.
fn bare(host: &str) -> &str {
    host.trim_matches(['[', ']'])
}
pub(crate) async fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let c = timeout(CONNECT_TIME, TcpStream::connect((bare(host), port))).await.map_err(|_| "cannot connect in time")?;
    let c = c.map_err(|e| format!("cannot connect: {e}"))?;
    let _ = c.set_nodelay(true);
    Ok(c)
}
/// Goes on in secret, with the server of that name and nobody else.
pub(crate) async fn secure(host: &str, c: impl Stream + 'static) -> Result<Box<dyn Stream>, String> {
    let name = ServerName::try_from(bare(host).to_string()).map_err(|e| e.to_string())?;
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
    host: String,
    port: u16,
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
        let _ = self.to.set(To { tls: a.tls, host: a.host.into(), port: a.port, authority, base: a.base.into(), headers: all });
        Ok(())
    }
}
/// Writes a key into a header of a service. The only place where one goes out.
pub fn put_key(o: &mut Buf, k: SecretKey) {
    o.push_str(k.0)
}
/// `Basic` and the base64 of `name:key`.
pub fn basic(s: &str) -> String {
    use base64::Engine;
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(s))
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
        read.map_err(|why| eprintln!("[service] {}: an answer with status {} is not what the program expects. {}", self.service, self.status, why.to_string().escape_debug())).ok()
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
        if all.len() >= KEEP {
            all.remove(0);
        }
        all.push((name, Instant::now(), line));
    })
}

impl To {
    async fn line(&self) -> Result<Line, String> {
        let tcp = connect(&self.host, self.port).await?;
        let c = if self.tls { secure(&self.host, tcp).await? } else { Box::new(tcp) };
        let (line, work) = handshake(TokioIo::new(c)).await.map_err(|e| e.to_string())?;
        tokio::task::spawn_local(async move {
            let _ = work.await;
        });
        Ok(line)
    }
    fn request(&self, method: &Method, path: &str, sent: &Option<Sent>) -> Result<Request<Full<Bytes>>, String> {
        let mut r = Request::builder().method(method).uri(format!("{}{path}", self.base));
        let h = r.headers_mut().ok_or("this address does not work")?;
        h.insert(header::HOST, self.authority.clone());
        h.insert(header::USER_AGENT, HeaderValue::from_static("OPlang"));
        h.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(Sent(kind, _)) = sent {
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        }
        h.extend(self.headers.clone());
        r.body(Full::new(sent.as_ref().map_or(Bytes::new(), |s| s.1.clone()))).map_err(|e| e.to_string())
    }
    async fn call(&self, name: &'static str, method: &Method, path: &str, sent: Option<Sent>) -> Result<(u16, Bytes), String> {
        // The service can hang up at the moment that we use an old connection.
        // Trying again on a new one is only right if it cannot have seen the call,
        // or if the call changes nothing.
        let mut answer = None;
        if let Some(mut line) = idle(name) {
            match line.try_send_request(self.request(method, path, &sent)?).await {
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
                (line.send_request(self.request(method, path, &sent)?).await.map_err(|e| e.to_string())?, line)
            }
        };
        let status = r.status().as_u16();
        let body = receive(&mut r.into_body(), MAX_ANSWER, &mut Held::default()).await.map_err(|(why, _)| match why {
            413 => "the answer is larger than 5 MB",
            400 => "the answer broke off",
            _ => "there is no memory left for the answer",
        })?;
        keep(name, line);
        Ok((status, body))
    }
}

impl<'a> Ctx<'a> {
    pub async fn ask(&self, s: &'static Service, method: Method, path: &str, sent: Option<Sent>) -> Result<HttpAnswer<'a>, Stop> {
        let to = s.to.get().ok_or_else(|| Stop::Internal("a service is not ready".into()))?;
        let _patience = self.patience()?;
        let _place = Place::take(&CALLS, self.req.visitor(), 1, MOST_CALLS).ok_or(Stop::Busy)?;
        let none = HttpAnswer { service: s.name, status: 0, text: None };
        let answer = timeout(CALL_TIME, to.call(s.name, &method, path, sent)).await;
        match answer.unwrap_or_else(|_| Err(format!("no answer within {} seconds", CALL_TIME.as_secs()))) {
            Ok((status, body)) => {
                let text = std::str::from_utf8(&body).ok().filter(|t| !t.contains('\0')).map(|t| &*self.arena.alloc_str(t));
                Ok(HttpAnswer { status: status.into(), text, ..none })
            }
            Err(why) => {
                eprintln!("[service] {}: {}", s.name, why.escape_debug());
                Ok(none)
            }
        }
    }
}
