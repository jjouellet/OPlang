//! The way to the database. Outside of a network of your own, it is always
//! encrypted, and the database has to show who it is.
use crate::db::why;
use base64::prelude::{Engine, BASE64_STANDARD};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::crypto::{aws_lc_rs, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::ops::Range;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::config::{ChannelBinding as Binding, Host, SslMode};
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect, TlsStream};
use tokio_postgres::{Client, Config, Connection, Socket};

type Failed = tokio_postgres::Error;

/// Where the database is, and how to get there.
#[derive(Clone)]
pub struct Database {
    pub(crate) config: Config,
    /// Takes only a certificate that someone known has signed.
    known: Way,
    /// Takes any certificate, so whoever uses this has to ask for more than that.
    any: Way,
    /// Whether nobody known has signed the one of this database.
    unknown: Arc<AtomicBool>,
}

/// So many letters, made by chance, are too many to guess.
const LONG: usize = 16;

impl Database {
    /// For a program that has none.
    pub(crate) fn none() -> Database {
        Database { config: Config::new(), known: Way(None), any: Way(None), unknown: Arc::default() }
    }
    /// Reads DATABASE_URL. What is wrong with it is said without what is in it,
    /// because that has a password.
    pub(crate) fn new(url: &str) -> Result<Database, String> {
        let (url, mode, file) = options(url)?;
        let mut config: Config = url.parse().map_err(|_| "DATABASE_URL is not a valid Postgres address")?;
        let secret = match mode.as_deref() {
            None | Some("prefer" | "allow") => !near(&config),
            Some("disable") => false,
            Some("require" | "verify-ca" | "verify-full") => true,
            Some(_) => return Err("the `sslmode` in DATABASE_URL can be `disable` or `require`. With `require`, the database always has to show who it is".into()),
        };
        config.ssl_mode(if secret { SslMode::Require } else { SslMode::Disable });
        if !secret {
            return Ok(Database { config, ..Self::none() });
        }
        let (mut roots, mut exact) = (RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }, vec![]);
        match file.as_deref() {
            None | Some("system") => exact = trusted()?,
            Some(file) => {
                roots = RootCertStore::empty();
                exact.extend(certificates(file).map_err(|e| format!("the `sslrootcert` in DATABASE_URL has to be a file with certificates in the form of PEM: {e}"))?);
            }
        }
        let direct = config.get_ssl_negotiation() == tokio_postgres::config::SslNegotiation::Direct;
        let way = |any| encrypted(&roots, &exact, any, direct).map(|how| Way(Some(how)));
        Ok(Database { known: way(false)?, any: way(true)?, config, unknown: Arc::default() })
    }

    /// Connects. Whoever gets the connection has to poll it, or nothing happens.
    pub(crate) async fn reach(&self) -> Result<(Client, Connection<Socket, Line>), Failed> {
        if !self.unknown.load(Relaxed) {
            match self.config.connect(self.known.clone()).await {
                Err(e) if certificate(&e).is_some() && self.proves_itself() => {}
                done => return done,
            }
        }
        // Many who rent out databases sign the certificates themselves. Then the
        // database has to show that it knows the password, and that it is at the
        // other end of this very connection: whoever sits in between has another
        // certificate, and that is a part of the proof. Without it, the driver
        // ends the connection before we have asked anything.
        let mut config = self.config.clone();
        config.channel_binding(Binding::Require);
        let done = config.connect(self.any.clone()).await;
        if done.is_ok() {
            self.unknown.store(true, Relaxed);
        }
        done
    }
    /// Someone in between could try passwords on what we send for that, one after
    /// the other. So it is only good enough with one that nobody can guess.
    fn proves_itself(&self) -> bool {
        self.config.get_password().is_some_and(|p| p.len() >= LONG)
    }

    /// Why it did not work, and what to do about it.
    pub(crate) fn trouble(&self, e: &Failed) -> String {
        let said = why(e);
        let has = |text: &str| said.contains(text);
        if has("server does not support TLS") {
            return "it does not encrypt what goes over the network, so others could read it. Turn that on there. If the way to it is inside of a network of your own, add `sslmode=disable` to the options of DATABASE_URL".into();
        }
        if has("channel binding check failed") {
            return "whoever answers there is not the database itself: someone in between passes everything on, and could read all of it. Use the direct address of the database".into();
        }
        if source(e).is_some_and(too_old) {
            return format!("{TOO_OLD}. If the way to it is inside of a network of your own, add `sslmode=disable` to the options of DATABASE_URL");
        }
        if let Some((what, more)) = certificate(e) {
            let or = if self.proves_itself() { "" } else { " A password of at least 16 letters, made by chance, can take the place of that: then the database shows with it who it is." };
            return format!("its certificate does not show who it is: {what}. {more}{or}");
        }
        if has("channel binding") {
            return format!("nobody known has signed its certificate, and it does not show with the password who it is either ({said}). {SIGNED}");
        }
        if has("no encryption") && e.as_db_error().is_some_and(|d| d.code().code() == "28000") {
            return format!("{said}. If it only wants encrypted connections, add `sslmode=require` to the options of DATABASE_URL");
        }
        if has("unsupported startup parameter") {
            return format!("{said}. That is something in front of the database that shares its connections. The program does that itself, so use the direct address of the database");
        }
        said
    }
}

const SIGNED: &str = "Whoever runs the database has one to download, often called the CA certificate. Put that into the setting OP_CA, as a text or as the name of a file.";
fn source(e: &Failed) -> Option<&io::Error> {
    std::error::Error::source(e)?.downcast_ref()
}
pub(crate) const TOO_OLD: &str = "it only knows old ways to encrypt what goes over the network, and those are not safe any more. A newer version has better ones";
/// Whether it failed because both know no way to encrypt in common.
pub(crate) fn too_old(e: &io::Error) -> bool {
    use rustls::AlertDescription::*;
    let why = e.get_ref().and_then(|e| e.downcast_ref());
    matches!(why, Some(rustls::Error::PeerIncompatible(_) | rustls::Error::AlertReceived(HandshakeFailure | InsufficientSecurity | ProtocolVersion)))
}
/// What is wrong with the certificate, if that is why it failed, and what to do.
fn certificate(e: &Failed) -> Option<(String, &'static str)> {
    certificate_in(source(e)?)
}
pub(crate) fn certificate_in(e: &io::Error) -> Option<(String, &'static str)> {
    use rustls::CertificateError::*;
    let e = e.get_ref()?.downcast_ref::<rustls::Error>()?;
    let rustls::Error::InvalidCertificate(why) = e else { return None };
    Some(match why {
        UnknownIssuer => ("nobody known has signed it".into(), SIGNED),
        Expired | ExpiredContext { .. } => ("it has expired".into(), "The database needs a new one."),
        NotValidForName | NotValidForNameContext { .. } => ("it is for another address".into(), "Use that address, or put the certificate itself into the setting OP_CA, as a text or as the name of a file."),
        why => (format!("{why:?}"), SIGNED),
    })
}

/// Whether nobody else can read along on the way to it: on this computer, or in
/// a network of its own.
fn near(config: &Config) -> bool {
    if !config.get_hostaddrs().is_empty() {
        return config.get_hostaddrs().iter().all(own);
    }
    config.get_hosts().iter().all(|h| match h {
        Host::Unix(_) => true,
        Host::Tcp(name) => at_home(name),
    })
}
fn own(ip: &IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local(),
    }
}
/// The same for the name or number of a server. Names without a dot only mean
/// something in a network of its own.
pub(crate) fn at_home(host: &str) -> bool {
    let inside = ["local", "localhost", "localdomain", "internal", "flycast", "lan", "home", "test"];
    match host.parse() {
        Ok(ip) => own(&ip),
        Err(_) => host.rsplit_once('.').is_none_or(|(_, end)| inside.iter().any(|i| i.eq_ignore_ascii_case(end))),
    }
}

/// Options that others know and Postgres itself does not need from us.
const OTHERS: [&str; 24] = [
    "pgbouncer", "schema", "search_path", "connection_limit", "pool_timeout", "pool_size", "max_pool_size", "sslcert", "sslkey", "sslpassword", "sslidentity", "sslaccept",
    "sslcrl", "uselibpqcompat", "gssencmode", "krbsrvname", "passfile", "service", "replication", "client_encoding", "statement_cache_size", "statement_timeout", "supa", "endpoint",
];
/// Takes out what the driver does not know, but we do: `sslmode` and
/// `sslrootcert`. Gives the rest, and those two.
type Taken = (String, Option<String>, Option<String>);
fn options(url: &str) -> Result<Taken, String> {
    let (mut mode, mut file) = (None, None);
    let mut ours = |key: &str, value: String| match key {
        "sslmode" => { mode = Some(value); Ok(true) }
        "sslrootcert" => { file = Some(value); Ok(true) }
        // Any other name could be a piece of a password that was not written the
        // way it has to be, so only these are named.
        k if OTHERS.contains(&k) => Err(format!("DATABASE_URL has the option `{k}`, which this program does not know. Take it out")),
        _ => Ok(false),
    };
    let mut rest = String::new();
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        // As the driver does it: up to the first `@` comes who signs in.
        let from = url.find('@').map_or(0, |i| i + 1);
        let (start, options) = url[from..].find('?').map_or((url, ""), |i| (&url[..from + i], &url[from + i + 1..]));
        rest.push_str(start);
        for (i, option) in options.split('&').filter(|o| !o.is_empty()).enumerate() {
            let (key, value) = option.split_once('=').unwrap_or((option, ""));
            let arena = crate::Bump::new();
            if !ours(key, crate::input::decode(&arena, value, false).unwrap_or(value).into())? {
                rest.push(if i == 0 || !rest.contains('?') { '?' } else { '&' });
                rest.push_str(option);
            }
        }
    } else {
        let mut from = 0;
        for (at, key, value) in pairs(url).unwrap_or_default() {
            if ours(key, value)? {
                rest.push_str(&url[from..at.start]);
                from = at.end;
            }
        }
        rest.push_str(&url[from..]);
    }
    Ok((rest, mode, file))
}
/// The pairs in `host=db password='it\'s'`: where each one is, and what it says.
fn pairs(s: &str) -> Option<Vec<(Range<usize>, &str, String)>> {
    let mut out = vec![];
    let skip = |at: usize| at + s[at..].len() - s[at..].trim_start().len();
    let mut at = skip(0);
    while at < s.len() {
        let start = at;
        let key = s[at..].split(|c: char| c == '=' || c.is_whitespace()).next()?;
        at = skip(skip(at + key.len()) + s[skip(at + key.len())..].strip_prefix('=').map(|_| 1)?);
        let quoted = s[at..].starts_with('\'');
        at += usize::from(quoted);
        let (mut value, mut all) = (String::new(), s[at..].chars());
        loop {
            let c = all.next();
            at += c.map_or(0, char::len_utf8);
            match c {
                Some('\\') => {
                    let c = all.next()?;
                    at += c.len_utf8();
                    value.push(c);
                }
                Some('\'') if quoted => break,
                None if quoted => return None,
                None => break,
                Some(c) if !quoted && c.is_whitespace() => break,
                Some(c) => value.push(c),
            }
        }
        out.push((start..at, key, value));
        at = skip(at);
    }
    Some(out)
}

// ---- certificates ------------------------------------------------------------

/// Those in a file, or in the text itself, which can be all on one line.
fn certificates(given: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let (start, end) = ("-----BEGIN CERTIFICATE-----", "-----END CERTIFICATE-----");
    let text = if given.contains(start) { given.replace("\\n", "\n") } else { std::fs::read_to_string(given).map_err(|e| e.to_string())? };
    let one = |part: &str| {
        let all: String = part.split_once(end)?.0.split_whitespace().collect();
        BASE64_STANDARD.decode(all).ok().map(CertificateDer::from)
    };
    let all: Option<Vec<_>> = text.split(start).skip(1).map(one).collect();
    all.filter(|all| !all.is_empty()).ok_or_else(|| "there is none in it that can be read".into())
}
/// Those that whoever runs this server trusts too.
fn trusted() -> Result<Vec<CertificateDer<'static>>, String> {
    match std::env::var("OP_CA") {
        Ok(given) if !given.is_empty() => certificates(&given).map_err(|e| format!("OP_CA has to be a file with certificates in the form of PEM, or the text of one: {e}")),
        _ => Ok(vec![]),
    }
}
fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}
/// How to talk to other servers: with a certificate that is signed by one of those
/// that browsers trust, or by one of ours.
#[cfg(any(feature = "outside", feature = "mysql"))]
pub(crate) fn services() -> Result<Arc<ClientConfig>, String> {
    encrypted(&RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }, &trusted()?, false, false)
}
/// `more` are certificates that count too: whatever they signed, and they
/// themselves, for a server that has signed its own.
fn encrypted(roots: &RootCertStore, more: &[CertificateDer<'static>], any: bool, direct: bool) -> Result<Arc<ClientConfig>, String> {
    let wrong = |e: &dyn std::fmt::Display| format!("cannot set up encryption: {e}");
    let mut roots = roots.clone();
    // One that cannot sign others is still good for itself.
    more.iter().for_each(|c| _ = roots.add(c.clone()));
    let known = if roots.is_empty() { None } else { Some(WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build().map_err(|e| wrong(&e))?) };
    let check = Arc::new(Check { known, exact: more.to_vec(), any, provider: provider() });
    let how = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(|e| wrong(&e))?;
    let mut how = how.dangerous().with_custom_certificate_verifier(check).with_no_client_auth();
    if direct {
        how.alpn_protocols = vec![b"postgresql".to_vec()];
    }
    Ok(Arc::new(how))
}

/// Looks at the certificate of a server.
#[derive(Debug)]
struct Check {
    known: Option<Arc<WebPkiServerVerifier>>,
    exact: Vec<CertificateDer<'static>>,
    any: bool,
    provider: Arc<CryptoProvider>,
}
impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, cert: &CertificateDer, between: &[CertificateDer], name: &ServerName, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        match &self.known {
            _ if self.any || self.exact.contains(cert) => Ok(ServerCertVerified::assertion()),
            Some(known) => known.verify_server_cert(cert, between, name, ocsp, now),
            None => Err(rustls::CertificateError::UnknownIssuer.into()),
        }
    }
    // Everyone can show the certificate of someone else. These look whether it is
    // theirs, so that has to happen for every one of them.
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, signed, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, signed, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// What ties a password to this connection: a hash of the certificate, made with
/// the function that it was signed with, but never one of the old ones. This is
/// `tls-server-end-point` of RFC 5929. `None` if it was signed in another way.
fn binding(certificate: &[u8]) -> Option<Vec<u8>> {
    /// What is in the first value, and what comes after it.
    fn value(b: &[u8]) -> Option<(&[u8], &[u8])> {
        let (&first, rest) = b.get(1..)?.split_first()?;
        let (len, rest) = match first {
            0..=127 => (usize::from(first), rest),
            _ => {
                let (n, rest) = rest.split_at_checked(usize::from(first & 127)).filter(|(n, _)| n.len() <= 4)?;
                (n.iter().fold(0, |all, b| all << 8 | usize::from(*b)), rest)
            }
        };
        rest.split_at_checked(len)
    }
    // It has three parts, and the second is how it was signed.
    let (how, _) = value(value(value(certificate)?.0)?.1)?;
    let (name, _) = value(how)?;
    // 1.2.840.113549.1.1 is RSA, and 1.2.840.10045.4 is ECDSA.
    const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01];
    const ECDSA: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04];
    Some(match (name.strip_prefix(RSA), name.strip_prefix(ECDSA)) {
        (Some([4 | 5 | 11]), _) | (_, Some([1] | [3, 2])) => Sha256::digest(certificate).to_vec(),
        (Some([12]), _) | (_, Some([3, 3])) => Sha384::digest(certificate).to_vec(),
        (Some([13]), _) | (_, Some([3, 4])) => Sha512::digest(certificate).to_vec(),
        _ => return None,
    })
}

// ---- what the driver of the database asks for --------------------------------

/// Nothing, if the way is not encrypted.
#[derive(Clone)]
struct Way(Option<Arc<ClientConfig>>);
pub struct Start(Option<Arc<ClientConfig>>, String);
/// An encrypted connection.
pub struct Line(Box<tokio_rustls::client::TlsStream<Socket>>);

impl MakeTlsConnect<Socket> for Way {
    type Stream = Line;
    type TlsConnect = Start;
    type Error = io::Error;
    fn make_tls_connect(&mut self, host: &str) -> io::Result<Start> {
        // It also asks for this when nothing is encrypted.
        Ok(Start(self.0.clone(), host.into()))
    }
}
impl TlsConnect<Socket> for Start {
    type Stream = Line;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Line>> + Send>>;
    fn connect(self, to: Socket) -> Self::Future {
        Box::pin(async move {
            let how = self.0.ok_or_else(|| io::Error::other("not ready to encrypt"))?;
            let name = ServerName::try_from(self.1).map_err(io::Error::other)?;
            Ok(Line(Box::new(tokio_rustls::TlsConnector::from(how).connect(name, to).await?)))
        })
    }
}
impl TlsStream for Line {
    fn channel_binding(&self) -> ChannelBinding {
        let certificate = self.0.get_ref().1.peer_certificates().and_then(|all| all.first());
        certificate.and_then(|c| binding(c)).map_or_else(ChannelBinding::none, ChannelBinding::tls_server_end_point)
    }
}
impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context, to: &mut ReadBuf) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, to)
    }
}
impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context, b: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_that_are_ours() {
        let taken = |url: &str| options(url).unwrap();
        let some = |s: &str| Some(s.to_string());
        for (url, rest, mode, file) in [
            ("postgres://a:b@h/d", "postgres://a:b@h/d", None, None),
            ("postgres://a:b@h/d?sslmode=require", "postgres://a:b@h/d", some("require"), None),
            ("postgresql://a:b@h/d?options=-c%20x%3D1&sslmode=verify-full&connect_timeout=5&sslrootcert=%2Fa%20b.pem", "postgresql://a:b@h/d?options=-c%20x%3D1&connect_timeout=5", some("verify-full"), some("/a b.pem")),
            // That is a part of the password.
            ("postgres://a:b?sslmode=disable@h/d", "postgres://a:b?sslmode=disable@h/d", None, None),
            ("host=h password='a sslmode=disable \\' b' sslmode = 'require' dbname=d", "host=h password='a sslmode=disable \\' b'  dbname=d", some("require"), None),
            ("sslrootcert=/x\\ y host=h", "host=h", None, some("/x y")),
            ("host=h password='a", "host=h password='a", None, None),
        ] {
            assert_eq!(taken(url), (rest.to_string(), mode, file), "{url}");
        }
        assert!(options("postgres://a:b@h/d?pgbouncer=true").unwrap_err().contains("the option `pgbouncer`"));
        // What nobody knows is not repeated: it can be a piece of a password.
        for url in ["postgres://a:p@ss?wo&hunter2=1@h/d", "host=h hunter2=1", "hunter2", "postgres://a:b@h/d?sslmode=hunter2"] {
            assert!(!Database::new(url).err().unwrap().contains("hunter2"), "{url}");
        }
    }

    #[test]
    fn who_could_read_along() {
        let secret = |url: &str| Database::new(url).unwrap().config.get_ssl_mode() == SslMode::Require;
        for url in ["postgres://a@localhost/d", "postgres://a@127.0.0.1", "postgres://a@[::1]/d", "postgres://a@10.1.2.3/d", "postgres://a@192.168.0.5/d", "postgres://a@db/d", "postgres://a@db.railway.internal/d", "postgres://a@DB.Local/d", "host=/run/postgresql user=a", "host=db.example.com hostaddr=10.0.0.5 user=a", "postgres://a@db.example.com/d?sslmode=disable", "postgres://a@[fd00::1]/d"] {
            assert!(!secret(url), "{url}");
        }
        for url in ["postgres://a@db.example.com/d", "postgres://a@203.0.113.5/d", "postgres://a@[2001:db8::1]/d", "postgres://a@localhost,db.example.com/d", "postgres://a@localhost/d?sslmode=require", "postgres://a@notlocal.example/d", "host=db hostaddr=203.0.113.5 user=a", "postgres://a@db.example.com/d?sslmode=prefer", "postgres://a@172.32.0.1/d"] {
            assert!(secret(url), "{url}");
        }
    }

    #[test]
    fn certificates_as_text() {
        let pem = "x\n-----BEGIN CERTIFICATE-----\nAQID\nBAU=\n-----END CERTIFICATE-----\n";
        for text in [pem.to_string(), pem.replace('\n', "\\n"), pem.replace('\n', " "), pem.repeat(2)] {
            let all = certificates(&text).unwrap();
            assert!(all.iter().all(|c| c.as_ref() == [1, 2, 3, 4, 5]) && all.len() == text.matches("BEGIN").count(), "{text:?}");
        }
        for text in ["-----BEGIN CERTIFICATE-----", "-----BEGIN CERTIFICATE-----AQI-----END CERTIFICATE-----", "/nowhere"] {
            assert!(certificates(text).is_err(), "{text}");
        }
    }

    #[test]
    fn how_a_certificate_was_signed() {
        let made = |name: &[u8]| {
            let part = |tag: u8, all: &[u8]| [&[tag, 0x82, (all.len() >> 8) as u8, all.len() as u8], all].concat();
            let how = part(0x30, &[&[6, name.len() as u8], name, &[5, 0]].concat());
            part(0x30, &[part(0x30, &[7; 300]), how, part(3, &[0; 9])].concat())
        };
        let (rsa, ecdsa) = ([0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01], [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04]);
        for (name, len) in [([&rsa[..], &[5]].concat(), Some(32)), ([&rsa[..], &[11]].concat(), Some(32)), ([&rsa[..], &[13]].concat(), Some(64)), ([&ecdsa[..], &[3, 3]].concat(), Some(48)), (vec![0x2b, 0x65, 0x70], None)] {
            assert_eq!(binding(&made(&name)).map(|b| b.len()), len, "{name:?}");
        }
        // Whatever comes in here is from someone who has not shown yet who they are.
        let whole = made(&[&rsa[..], &[11]].concat());
        for n in 0..whole.len() - 13 {
            assert_eq!(binding(&whole[..n]), None, "{n}");
        }
        assert_eq!(binding(&[0x30, 0xff, 1, 2, 3]), None);
    }
}
