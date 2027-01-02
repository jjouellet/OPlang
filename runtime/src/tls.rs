//! The way to the database. Outside of a network of your own, it is always
//! encrypted, and the database has to show who it is.
use crate::db::why;
use crate::parse;
use base64::prelude::{Engine, BASE64_STANDARD};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{verify_server_name, WebPkiServerVerifier};
use rustls::crypto::{aws_lc_rs, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::ops::Range;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::config::{ChannelBinding as Binding, Host, SslMode, SslNegotiation};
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
    /// Whether the address says itself how to check the certificate. Then nothing else will do.
    strict: bool,
    /// Whether nothing is encrypted, and whoever answers does not get the password itself.
    guarded: bool,
}

/// So many letters, made by chance, are too many to guess.
const LONG: usize = 16;

impl Database {
    /// For a program that has none.
    pub(crate) fn none() -> Database {
        Database { config: Config::new(), known: Way(None), any: Way(None), unknown: Arc::default(), strict: false, guarded: false }
    }
    /// Reads DATABASE_URL. What is wrong with it is said without what is in it,
    /// because that has a password.
    pub(crate) fn new(url: &str) -> Result<Database, String> {
        let Options { rest: url, mode, file, sends } = options(url)?;
        let mut config: Config = url.parse().map_err(|_| "DATABASE_URL is not a valid Postgres address")?;
        let secret = match mode.as_deref() {
            // Whoever names a certificate wants to have it looked at.
            None | Some("prefer" | "allow") => !near(&config) || file.is_some() && !on_this_computer(&config),
            Some("disable") => false,
            Some("require" | "verify-ca" | "verify-full") => true,
            Some(_) => return Err("the `sslmode` in DATABASE_URL can be `disable` or `require`. With `require`, the database always has to show who it is".into()),
        };
        config.ssl_mode(if secret { SslMode::Require } else { SslMode::Disable });
        if !secret {
            let sockets = config.get_hosts().iter().filter(|h| matches!(h, Host::Unix(_))).count();
            let guarded = !sends && sockets == 0;
            if !sends && !guarded && sockets < config.get_hosts().len() {
                return Err("DATABASE_URL names a file on this computer and other places too. Take out one of the two, or add `send_password=yes` to its options if nobody else can answer in those places".into());
            }
            return Ok(Database { config, guarded, ..Self::none() });
        }
        let (mut roots, mut exact) = (RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }, vec![]);
        match file.as_deref() {
            None | Some("system") => exact = trusted()?,
            Some(file) => {
                roots = RootCertStore::empty();
                exact.extend(certificates(file).map_err(|e| format!("the `sslrootcert` in DATABASE_URL has to be a file with certificates in the form of PEM: {e}"))?);
            }
        }
        let direct = config.get_ssl_negotiation() == SslNegotiation::Direct;
        // A certificate in the address itself is the one of this database, whatever name is in it.
        let ours = file.as_deref().is_some_and(|f| f != "system");
        let way = |any| encrypted(Check::new(&roots, &exact, ours, any)?, direct).map(|how| Way(Some(how)));
        let strict = file.is_some() || matches!(mode.as_deref(), Some("verify-ca" | "verify-full"));
        Ok(Database { known: way(false)?, any: way(true)?, config, unknown: Arc::default(), strict, guarded: false })
    }

    /// Connects. Whoever gets the connection has to poll it, or nothing happens.
    pub(crate) async fn reach(&self) -> Result<(Client, Connection<Socket, Line>), Failed> {
        if self.guarded {
            // The driver sends the password as it is to whoever asks for that. It has no
            // option against it, but it takes a line of ours where an encrypted one would be.
            let mut config = self.config.clone();
            config.ssl_mode(SslMode::Require).ssl_negotiation(SslNegotiation::Direct);
            if config.get_hosts().is_empty() {
                self.config.get_hostaddrs().iter().for_each(|a| _ = config.host(a.to_string()));
            }
            return config.connect(self.known.clone()).await;
        }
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
        !self.strict && self.config.get_password().is_some_and(|p| p.len() >= LONG)
    }

    /// Why it did not work, and what to do about it.
    pub(crate) fn trouble(&self, e: &Failed) -> String {
        let said = why(e);
        let has = |text: &str| said.contains(text);
        if has("server does not support TLS") {
            return "it does not encrypt what goes over the network, so others could read it. Turn that on there. If the way to it is inside of a network of your own, add `sslmode=disable` to the options of DATABASE_URL".into();
        }
        if has(WHOLE) {
            return format!("{WHOLE}, and nothing on the way to it is encrypted, so whoever answers there could read it. Turn on encryption there and add `sslmode=require` to the options of DATABASE_URL, or have it use `scram-sha-256` in its file pg_hba.conf, which does not need the password itself. If nobody else can answer there, add `send_password=yes` to those options");
        }
        if has("channel binding check failed") {
            return "whoever answers there is not the database itself: someone in between passes everything on, and could read all of it. Use the direct address of the database".into();
        }
        if source(e).is_some_and(too_old) {
            return format!("{TOO_OLD}. If the way to it is inside of a network of your own, add `sslmode=disable` to the options of DATABASE_URL");
        }
        if let Some((what, more)) = certificate(e) {
            let or = if self.strict || self.proves_itself() { "" } else { " A password of at least 16 letters, made by chance, can take the place of that: then the database shows with it who it is." };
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
    certificate_in(source(e)?, "Use that address, or put the certificate itself into the option `sslrootcert` of DATABASE_URL, as the name of a file.")
}
/// `named` says what to do about one that is for another address.
pub(crate) fn certificate_in(e: &io::Error, named: &'static str) -> Option<(String, &'static str)> {
    use rustls::CertificateError::*;
    let e = e.get_ref()?.downcast_ref::<rustls::Error>()?;
    let rustls::Error::InvalidCertificate(why) = e else { return None };
    Some(match why {
        UnknownIssuer => ("nobody known has signed it".into(), SIGNED),
        Expired | ExpiredContext { .. } => ("it has expired".into(), "The database needs a new one."),
        NotValidYet | NotValidYetContext { .. } => ("it does not count yet".into(), "Is the clock of this computer right?"),
        NotValidForName | NotValidForNameContext { .. } => ("it is for another address".into(), named),
        // One that a database made for itself often says that it may sign others too.
        why if format!("{why:?}").contains("CaUsedAsEndEntity") => ("nobody known has signed it".into(), SIGNED),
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
fn on_this_computer(config: &Config) -> bool {
    config.get_hostaddrs().is_empty() && config.get_hosts().iter().all(|h| matches!(h, Host::Unix(_)))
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
/// What the driver does not know, but we do, and the rest of the address.
#[derive(Debug, Default, PartialEq)]
struct Options {
    rest: String,
    mode: Option<String>,
    file: Option<String>,
    /// Whether the database may have the password itself where nothing is encrypted.
    sends: bool,
}
fn options(url: &str) -> Result<Options, String> {
    let (mut mode, mut file, mut sends) = (None, None, false);
    let mut ours = |key: &str, value: String| match key {
        "sslmode" => { mode = Some(value); Ok(true) }
        "sslrootcert" => { file = Some(value); Ok(true) }
        "send_password" if value == "yes" => { sends = true; Ok(true) }
        "send_password" => Err("the `send_password` in DATABASE_URL can only be `yes`".into()),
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
        for option in options.split('&').filter(|o| !o.is_empty()) {
            let (key, value) = option.split_once('=').unwrap_or((option, ""));
            let arena = crate::Bump::new();
            if !ours(key, crate::input::decode(&arena, value, false).unwrap_or(value).into())? {
                // A `?` in the password is not the one that starts the options.
                rest.push(if rest.len() == start.len() { '?' } else { '&' });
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
    Ok(Options { rest, mode, file, sends })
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
    encrypted(Check::new(&RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() }, &trusted()?, false, false)?, false)
}
/// The same for one server, which has one of the certificates in this file, or one that they signed.
#[cfg(feature = "mysql")]
pub(crate) fn only(file: &str) -> Result<Arc<ClientConfig>, String> {
    encrypted(Check::new(&RootCertStore::empty(), &certificates(file)?, true, false)?, false)
}
fn wrong(e: impl std::fmt::Display) -> String {
    format!("cannot set up encryption: {e}")
}
fn encrypted(check: Check, direct: bool) -> Result<Arc<ClientConfig>, String> {
    let how = ClientConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().map_err(wrong)?;
    let mut how = how.dangerous().with_custom_certificate_verifier(Arc::new(check)).with_no_client_auth();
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
    /// Whether those are for this one server, so that the name in them says nothing.
    ours: bool,
    any: bool,
    provider: Arc<CryptoProvider>,
}
impl Check {
    /// `more` are certificates that count too: whatever they signed, if they may do that,
    /// and they themselves, for a server that has signed its own.
    fn new(roots: &RootCertStore, more: &[CertificateDer<'static>], ours: bool, any: bool) -> Result<Check, String> {
        let mut roots = roots.clone();
        // The library takes each of these for one that may sign others. With the key of a
        // server, someone could then make a certificate for any other one.
        more.iter().filter(|c| says(c).is_some_and(|s| s.signs)).for_each(|c| _ = roots.add(c.clone()));
        let known = if roots.is_empty() { None } else { Some(WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build().map_err(wrong)?) };
        Ok(Check { known, exact: more.to_vec(), ours, any, provider: provider() })
    }
    /// Looks at one that we were given ourselves. It only counts for as long as it says, and
    /// for the names in it.
    fn itself(&self, cert: &CertificateDer, name: &ServerName, now: UnixTime) -> Result<(), rustls::Error> {
        let (says, now) = (says(cert).ok_or(rustls::CertificateError::BadEncoding)?, now.as_secs() as i64);
        if now < says.from {
            return Err(rustls::CertificateError::NotValidYet.into());
        }
        if now > says.until {
            return Err(rustls::CertificateError::Expired.into());
        }
        if self.ours { Ok(()) } else { verify_server_name(&ParsedCertificate::try_from(cert)?, name) }
    }
}
impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, cert: &CertificateDer, between: &[CertificateDer], name: &ServerName, ocsp: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        match &self.known {
            _ if self.any => Ok(ServerCertVerified::assertion()),
            _ if self.exact.contains(cert) => self.itself(cert, name, now).map(|()| ServerCertVerified::assertion()),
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

/// What is in the first value of a certificate, and what comes after it.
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
/// What a certificate says about itself: from when until when it counts, in seconds since
/// 1970, and whether it may sign others. The very old ones have no place to say that.
struct Says {
    from: i64,
    until: i64,
    signs: bool,
}
fn says(certificate: &[u8]) -> Option<Says> {
    /// `260131120000Z`, or with all four digits of the year.
    fn moment(b: &[u8]) -> Option<(i64, &[u8])> {
        let (text, rest) = value(b)?;
        let text = std::str::from_utf8(text).ok()?.strip_suffix('Z').filter(|t| t.bytes().all(|b| b.is_ascii_digit()))?;
        let (year, text) = text.split_at_checked(if b[0] == 0x18 { 4 } else { 2 }).filter(|t| t.1.len() == 10)?;
        let part = |n: usize| text[2 * n..2 * n + 2].parse::<i64>().ok();
        let year = match year.parse().ok()? {
            y if b[0] == 0x18 => y,
            y @ 50.. => 1900 + y,
            y => 2000 + y,
        };
        Some((((parse::days(year, part(0)?, part(1)?) * 24 + part(2)?) * 60 + part(3)?) * 60 + part(4)?, rest))
    }
    let after = |b, n: usize| (0..n).try_fold(b, |b, _| value(b).map(|v| v.1));
    let all = value(value(certificate)?.0)?.0;
    let old = *all.first()? != 0xa0;
    // Its version, its number, how it was signed, and by whom.
    let (times, rest) = value(after(all, if old { 3 } else { 4 })?)?;
    let (from, times) = moment(times)?;
    let mut says = Says { from, until: moment(times)?.0, signs: old };
    // Whose it is, and their key. The rest are extensions, and the one that counts is 2.5.29.19.
    let mut rest = after(rest, 2)?;
    while let Some(&kind) = rest.first() {
        let (inside, next) = value(rest)?;
        rest = next;
        let mut each = if kind == 0xa3 { value(inside)?.0 } else { &[] };
        while !each.is_empty() {
            let (one, next) = value(each)?;
            each = next;
            let (name, mut what) = value(one)?;
            if name == [0x55, 0x1d, 0x13] {
                // Before it can stand that it is an important one.
                if what.first() == Some(&1) {
                    what = value(what)?.1;
                }
                let what = value(value(what)?.0)?.0;
                says.signs = what.first() == Some(&1) && value(what)?.0 != [0];
            }
        }
    }
    Some(says)
}

/// What ties a password to this connection: a hash of the certificate, made with
/// the function that it was signed with, but never one of the old ones. This is
/// `tls-server-end-point` of RFC 5929. `None` if it was signed in another way.
fn binding(certificate: &[u8]) -> Option<Vec<u8>> {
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
pub enum Line {
    /// An encrypted connection.
    Secret(Box<tokio_rustls::client::TlsStream<Socket>>),
    /// One that ends when the database asks for the password itself.
    Plain(Socket, SignIn),
}
const WHOLE: &str = "it wants the password itself";
/// Follows what a database says until someone is signed in. Each message is a letter, how long
/// it is, and the rest. An `R` is about signing in, and the number in it says how.
#[derive(Default)]
pub struct SignIn {
    head: [u8; 9],
    have: usize,
    /// What is still to come of a message that does not matter.
    skip: usize,
    done: bool,
}
impl SignIn {
    /// Has to see everything before the driver does.
    fn hear(&mut self, mut said: &[u8]) -> io::Result<()> {
        while !self.done && !said.is_empty() {
            let n = said.len().min(self.skip);
            self.skip -= n;
            said = &said[n..];
            let Some((first, rest)) = said.split_first() else { break };
            self.head[self.have] = *first;
            self.have += 1;
            said = rest;
            let number = |at: usize| u32::from_be_bytes([self.head[at], self.head[at + 1], self.head[at + 2], self.head[at + 3]]);
            let len = number(1) as usize;
            let how = match self.have {
                5 if self.head[0] != b'R' || len < 8 => None,
                9 => Some(number(5)),
                _ => continue,
            };
            match how {
                Some(0) => self.done = true,
                Some(3) => return Err(io::Error::other(WHOLE)),
                _ => {}
            }
            self.skip = len.saturating_sub(self.have - 1);
            self.have = 0;
        }
        Ok(())
    }
}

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
            let Some(how) = self.0 else { return Ok(Line::Plain(to, SignIn::default())) };
            let name = ServerName::try_from(self.1).map_err(io::Error::other)?;
            Ok(Line::Secret(Box::new(tokio_rustls::TlsConnector::from(how).connect(name, to).await?)))
        })
    }
}
impl TlsStream for Line {
    fn channel_binding(&self) -> ChannelBinding {
        let Line::Secret(line) = self else { return ChannelBinding::none() };
        let certificate = line.get_ref().1.peer_certificates().and_then(|all| all.first());
        certificate.and_then(|c| binding(c)).map_or_else(ChannelBinding::none, ChannelBinding::tls_server_end_point)
    }
}
impl AsyncRead for Line {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context, to: &mut ReadBuf) -> Poll<io::Result<()>> {
        match &mut *self {
            Line::Secret(line) => Pin::new(line).poll_read(cx, to),
            Line::Plain(line, sign_in) => {
                let before = to.filled().len();
                ready!(Pin::new(line).poll_read(cx, to))?;
                Poll::Ready(sign_in.hear(&to.filled()[before..]))
            }
        }
    }
}
impl AsyncWrite for Line {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context, b: &[u8]) -> Poll<io::Result<usize>> {
        match &mut *self {
            Line::Secret(line) => Pin::new(line).poll_write(cx, b),
            Line::Plain(line, _) => Pin::new(line).poll_write(cx, b),
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        match &mut *self {
            Line::Secret(line) => Pin::new(line).poll_flush(cx),
            Line::Plain(line, _) => Pin::new(line).poll_flush(cx),
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        match &mut *self {
            Line::Secret(line) => Pin::new(line).poll_shutdown(cx),
            Line::Plain(line, _) => Pin::new(line).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_that_are_ours() {
        let taken = |url: &str| options(url).map(|o| (o.rest, o.mode, o.file)).unwrap();
        let some = |s: &str| Some(s.to_string());
        for (url, rest, mode, file) in [
            ("postgres://a:b@h/d", "postgres://a:b@h/d", None, None),
            ("postgres://a:b@h/d?sslmode=require", "postgres://a:b@h/d", some("require"), None),
            ("postgresql://a:b@h/d?options=-c%20x%3D1&sslmode=verify-full&connect_timeout=5&sslrootcert=%2Fa%20b.pem", "postgresql://a:b@h/d?options=-c%20x%3D1&connect_timeout=5", some("verify-full"), some("/a b.pem")),
            // That is a part of the password.
            ("postgres://a:b?sslmode=disable@h/d", "postgres://a:b?sslmode=disable@h/d", None, None),
            ("postgres://a:b?c@h/d?sslmode=require&connect_timeout=5&keepalives=1", "postgres://a:b?c@h/d?connect_timeout=5&keepalives=1", some("require"), None),
            ("postgres://a:b?c@h/d?connect_timeout=5&sslmode=require&keepalives=1", "postgres://a:b?c@h/d?connect_timeout=5&keepalives=1", some("require"), None),
            ("postgres://h/d?sslmode=require&&connect_timeout=5", "postgres://h/d?connect_timeout=5", some("require"), None),
            ("host=h password='a sslmode=disable \\' b' sslmode = 'require' dbname=d", "host=h password='a sslmode=disable \\' b'  dbname=d", some("require"), None),
            ("sslrootcert=/x\\ y host=h", "host=h", None, some("/x y")),
            ("host=h password='a", "host=h password='a", None, None),
        ] {
            assert_eq!(taken(url), (rest.to_string(), mode, file), "{url}");
        }
        let name = |url: &str| taken(url).0.parse::<Config>().unwrap().get_dbname().map(String::from);
        assert_eq!(name("postgres://a:b%3Fc@h/d?sslmode=require&connect_timeout=5"), some("d"));
        let sends = |url: &str| options(url).map(|o| (o.rest, o.sends));
        assert_eq!(sends("postgres://a:b@h/d?send_password=yes&connect_timeout=5"), Ok(("postgres://a:b@h/d?connect_timeout=5".into(), true)));
        assert_eq!(sends("host=h send_password=yes user=a"), Ok(("host=h user=a".into(), true)));
        assert!(sends("host=h send_password=on").is_err() && sends("host=h user=a").is_ok_and(|s| !s.1));
        assert!(options("postgres://a:b@h/d?pgbouncer=true").unwrap_err().contains("the option `pgbouncer`"));
        // What nobody knows is not repeated: it can be a piece of a password.
        for url in ["postgres://a:p@ss?wo&hunter2=1@h/d", "host=h hunter2=1", "hunter2", "postgres://a:b@h/d?sslmode=hunter2", "postgres://a:b@h/d?send_password=hunter2", "postgres://a:b@h/d?sslrootcert=hunter2"] {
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

    // Made with openssl, for 30 days from 2026-12-31 12:43:28. The first is of a server and says
    // that it may not sign others, the second one may, the third is of version 1 and has no place
    // for that, and the fourth leaves it out. The last two are for `other.example`, signed by the
    // first and by the second.
    const LEAF: &str = "MIIBczCCARigAwIBAgIUF962J4s0LhhuDSTrvzv5voRJWKUwCgYIKoZIzj0EAwIwFTETMBEGA1UEAwwKZGIuZXhhbXBsZTAeFw0yNjEyMzExMjQzMjhaFw0yNzAxMzAxMjQzMjhaMBUxEzARBgNVBAMMCmRiLmV4YW1wbGUwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAR5vUVQi94pSbXw2Iswcz7waW3DJbRUvvJ+woazUiyJGRDkN5a26fnfCnbRCKUUdankoNQUe/0vQHzDFt7fAiUEo0YwRDAVBgNVHREEDjAMggpkYi5leGFtcGxlMAwGA1UdEwEB/wQCMAAwHQYDVR0OBBYEFHwgFMeS9vf1kBrnMqy41ezcTh6+MAoGCCqGSM49BAMCA0kAMEYCIQCAvvrvjDqduj9/t4vqnW7duorp5zzbeZVi5ADaHhzx9QIhAOT9JEl6DFLpvhyxmT/lyQ8ouEYOkU5jQFPhDORL9w2j";
    const OWN: &str = "MIIBdTCCARugAwIBAgIUYiIUPdIq+tPg/3wikiwJgjM0ePwwCgYIKoZIzj0EAwIwFTETMBEGA1UEAwwKZGIuZXhhbXBsZTAeFw0yNjEyMzExMjQzMjhaFw0yNzAxMzAxMjQzMjhaMBUxEzARBgNVBAMMCmRiLmV4YW1wbGUwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAStMPyJ+nhFWboj0ipSCd5uFYFZUQ8QsoLxjZv66l2EYqnUm60uozzcY9N9Z8mr9zvL9BeHKjH1d49SB9sw3vcIo0kwRzAVBgNVHREEDjAMggpkYi5leGFtcGxlMA8GA1UdEwEB/wQFMAMBAf8wHQYDVR0OBBYEFMR+Yp3032VivWbLV0TcPhllu+oIMAoGCCqGSM49BAMCA0gAMEUCICFXsyNo6GGlv4fBCp+UafqX+WUb4qvHYwOYm8Y3JURWAiEAnQaknzD+v9EPcz21VW+2sHyCGUKOIkbRPx8z4LI687k=";
    const OLD: &str = "MIIBFTCBvQIUBdQXT/2/6UJXBlF0E6wGjW/Xm+swCgYIKoZIzj0EAwIwDjEMMAoGA1UEAwwDT2xkMB4XDTI2MTIzMTEyNDMyOFoXDTI3MDEzMDEyNDMyOFowDjEMMAoGA1UEAwwDT2xkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEdjRCHXSea/SkVXNNlt+T2dcuhNKGYTsFfJTN9D1++aRnuv8E22fsXVdk1A7LQmyVBtgchYXzncY3Obx89yS9/DAKBggqhkjOPQQDAgNHADBEAiAM2iG1dJtQUUd7e+GIG+W/3Set1N1nsIbWRVAq6LyOswIgYce9Ukwy2hyKxyteY7rY0B7y9ijn1co0v4pPm6CcYOQ=";
    const BARE: &str = "MIIBZTCCAQqgAwIBAgIUPig0IRuWJE0LbIArJR6JbWZ/9R4wCgYIKoZIzj0EAwIwFTETMBEGA1UEAwwKZGIuZXhhbXBsZTAeFw0yNjEyMzExMjQzMjhaFw0yNzAxMzAxMjQzMjhaMBUxEzARBgNVBAMMCmRiLmV4YW1wbGUwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAASfav5gquV44qRciqd7GJuIaTqjEjk5DvXJIJjhAFuHuG8ZaFNWhBpG7l9irRIyFEyJB1xAQx9d64SoU1mwoJcDozgwNjAVBgNVHREEDjAMggpkYi5leGFtcGxlMB0GA1UdDgQWBBSNJaIQMwx6Bbx9wf7HXF3HmXqsXDAKBggqhkjOPQQDAgNJADBGAiEA1y7JuJbulPPLn3RFubJZqC+CpUByOGcIko+Mup+gPNwCIQCXDY3LFRgIMc5j6G8dtrx8omsETSyKOGR/C1LXcr7KBA==";
    const BY_LEAF: &str = "MIIBlTCCATygAwIBAgIUYdIt5VWmtm0buaQvzPRsTMrVcUUwCgYIKoZIzj0EAwIwFTETMBEGA1UEAwwKZGIuZXhhbXBsZTAeFw0yNjEyMzExMjQzMjhaFw0yNzAxMzAxMjQzMjhaMBgxFjAUBgNVBAMMDW90aGVyLmV4YW1wbGUwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAARt33VAySBCRHAh06RhQWvtKNNG9534PrQFw3aC+GudquYw214gxznbXplbhpkHKovmmIZyYMkKk70Xiw8NeweHo2cwZTAYBgNVHREEETAPgg1vdGhlci5leGFtcGxlMAkGA1UdEwQCMAAwHQYDVR0OBBYEFCdiAvygqqGrRRINeEGXkZDwfovRMB8GA1UdIwQYMBaAFHwgFMeS9vf1kBrnMqy41ezcTh6+MAoGCCqGSM49BAMCA0cAMEQCIHXHRwMg3i6YRZXj47iPx6UmfCN6hmcvKamCJF28T63vAiBImoG4m1HgFNESh0MbmRPHTTKxxZNC7DyMzUx0mxy5rA==";
    const BY_OWN: &str = "MIIBlTCCATygAwIBAgIUIQlynEbRy7I24jIAkzHLWRJjvbYwCgYIKoZIzj0EAwIwFTETMBEGA1UEAwwKZGIuZXhhbXBsZTAeFw0yNjEyMzExMjQzMjhaFw0yNzAxMzAxMjQzMjhaMBgxFjAUBgNVBAMMDW90aGVyLmV4YW1wbGUwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAATBNv1vOhaQOa1dHW95VgXTNPQkPCb1wsU1u/VyetHFT/4n8pInkwfVPGj0t1hOsmqlLj/r71upQxYlx7RrbvNyo2cwZTAYBgNVHREEETAPgg1vdGhlci5leGFtcGxlMAkGA1UdEwQCMAAwHQYDVR0OBBYEFNhpWXsDhhSgdD4YZSGN0jdOmrc0MB8GA1UdIwQYMBaAFMR+Yp3032VivWbLV0TcPhllu+oIMAoGCCqGSM49BAMCA0cAMEQCIDfj+dJlMUThcL3TK497GY6V82TAr49Z3iNK0Bs7HPurAiA5VX+DlDcr5/FlOwgdj/GmITMJDcpJS4VP2m4bjq5Z9Q==";
    const MADE: i64 = 1_798_721_008;

    fn read(text: &str) -> CertificateDer<'static> {
        BASE64_STANDARD.decode(text).unwrap().into()
    }

    #[test]
    fn what_certificates_say() {
        for (name, text, signs) in [("leaf", LEAF, false), ("own", OWN, true), ("old", OLD, true), ("bare", BARE, false), ("by leaf", BY_LEAF, false)] {
            let whole = read(text);
            let s = says(&whole).unwrap();
            assert_eq!((s.from, s.until, s.signs), (MADE, MADE + 30 * 86_400, signs), "{name}");
            // Whatever is cut off or damaged, this ends without a crash.
            assert!((0..whole.len() - 80).all(|n| says(&whole[..n]).is_none()), "{name}");
            let mut chance = crate::noise::Chance::new(2);
            for _ in 0..3000 {
                let noise = chance.damage(&whole, &[&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff], &[0xa3], &[0x18, 0x0f], &[0x17, 0x0d], &[0x30, 0x80]]);
                _ = (says(&noise), binding(&noise));
            }
        }
    }

    /// Whether a server gets in with one of them, when these are the ones that we were given.
    fn takes(given: &[&str], ours: bool, shows: &str, name: &str, at: i64) -> Result<(), String> {
        let given: Vec<_> = given.iter().map(|g| read(g)).collect();
        let check = Check::new(&RootCertStore::empty(), &given, ours, false).unwrap();
        let (name, now) = (ServerName::try_from(name.to_string()).unwrap(), UnixTime::since_unix_epoch(std::time::Duration::from_secs(at as u64)));
        match check.verify_server_cert(&read(shows), &[], &name, &[], now) {
            Ok(_) => Ok(()),
            Err(e) => Err(certificate_in(&io::Error::other(e), "named").unwrap().0),
        }
    }

    #[test]
    fn a_certificate_only_counts_for_its_own_server() {
        let (now, late) = (MADE + 86_400, MADE + 31 * 86_400);
        let another = || Err("it is for another address".to_string());
        for one in [LEAF, OWN, BARE] {
            assert_eq!(takes(&[one], false, one, "db.example", now), Ok(()));
            assert_eq!(takes(&[one], false, one, "mail.example", now), another());
            assert_eq!(takes(&[one], false, one, "db.example", late), Err("it has expired".into()));
            assert_eq!(takes(&[one], false, one, "db.example", MADE - 60), Err("it does not count yet".into()));
            // In the address of a server, it is the one of that server.
            assert_eq!(takes(&[one], true, one, "10.0.0.5", now), Ok(()));
            assert_eq!(takes(&[one], true, one, "10.0.0.5", late), Err("it has expired".into()));
        }
        // Not every one that a server made for itself says only that.
        assert_eq!(takes(&[LEAF], false, OWN, "db.example", now), Err("nobody known has signed it".into()));
        // Only what may sign others makes them known, wherever it is written.
        for ours in [false, true] {
            assert_eq!(takes(&[OWN], ours, BY_OWN, "other.example", now), Ok(()));
            assert_eq!(takes(&[OWN], ours, BY_OWN, "db.example", now), another());
            assert_eq!(takes(&[LEAF], ours, BY_LEAF, "other.example", now), Err("nobody known has signed it".into()));
            assert!(takes(&[OWN, LEAF], ours, BY_LEAF, "other.example", now).is_err());
        }
    }

    #[test]
    fn a_strict_address_has_no_other_way() {
        let own = std::env::temp_dir().join(format!("oplang-strict-{}", std::process::id()));
        std::fs::write(&own, format!("-----BEGIN CERTIFICATE-----\n{OWN}\n-----END CERTIFICATE-----\n")).unwrap();
        let file = format!("sslrootcert={}", own.display());
        let proves = |more: &str| Database::new(&format!("postgres://a:made-by-chance-7261@db.example.com/d?{more}")).unwrap().proves_itself();
        assert!(proves("") && proves("sslmode=require") && proves("sslmode=prefer"));
        for strict in ["sslmode=verify-full", "sslmode=verify-ca", "sslrootcert=system", &file, &format!("sslmode=require&{file}")] {
            assert!(!proves(strict), "{strict}");
        }
        // Whoever names a certificate also gets it looked at near by, but a file on this computer has none.
        let secret = |url: &str| Database::new(url).unwrap().known.0.is_some();
        assert!(secret(&format!("postgres://a@localhost/d?{file}")) && !secret(&format!("postgres://a@localhost/d?{file}&sslmode=disable")));
        assert!(!secret(&format!("host=/run/postgresql user=a {file}")));
        std::fs::remove_file(&own).unwrap();
    }

    /// Whoever answers without encryption, and only wants the password.
    #[test]
    fn a_password_that_nobody_gets() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let message = |kind: u8, inside: &[u8]| [&[kind][..], &(4 + inside.len() as u32).to_be_bytes(), inside].concat();
        let asks = |how: u32| message(b'R', &how.to_be_bytes());
        let in_there = [asks(0), message(b'S', b"a\0b\0"), message(b'K', &[0; 8]), message(b'Z', b"I")].concat();
        let tried = |more: &str, says: Vec<u8>, piece: usize| {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let there = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let port = there.local_addr().unwrap().port();
                let answers = async {
                    let (mut line, _) = there.accept().await.unwrap();
                    line.set_nodelay(true).unwrap();
                    let mut got = vec![0; 1000];
                    let n = line.read(&mut got).await.unwrap();
                    got.truncate(n);
                    for piece in says.chunks(piece) {
                        _ = line.write_all(piece).await;
                        tokio::task::yield_now().await;
                    }
                    line.shutdown().await.ok();
                    _ = line.read_to_end(&mut got).await;
                    got
                };
                let database = Database::new(&format!("host=127.0.0.1 port={port} user=ann password=hunter2 {more}")).unwrap();
                let (got, done) = tokio::join!(answers, async { database.reach().await.map(drop).map_err(|e| database.trouble(&e)) });
                (done, String::from_utf8_lossy(&got).contains("hunter2"))
            })
        };
        let wants = [asks(3), in_there.clone()].concat();
        for piece in [1, 4, 1000] {
            let (done, sent) = tried("", wants.clone(), piece);
            let said = done.unwrap_err();
            assert!(!sent && ["wants the password itself", "send_password=yes", "sslmode=require"].iter().all(|w| said.contains(w)), "{said}");
        }
        assert!(tried("send_password=yes", wants.clone(), 1000).1);
        // Only a hash of it, or nothing at all, is nothing that they could use somewhere else.
        let (done, sent) = tried("", [message(b'R', &[0, 0, 0, 5, 1, 2, 3, 4]), in_there.clone()].concat(), 1);
        assert!(done.is_ok() && !sent, "{done:?}");
        assert_eq!(tried("", in_there.clone(), 7), (Ok(()), false));
        assert_eq!(tried("hostaddr=127.0.0.1", in_there, 7), (Ok(()), false));
        assert!(Database::new("host=/run/postgresql,10.0.0.5 user=a").err().unwrap().contains("send_password=yes"));
        assert!(Database::new("host=/run/postgresql,10.0.0.5 user=a send_password=yes").is_ok());
        // Other messages before that change nothing.
        let wants = [message(b'N', b"SNOTICE\0\0"), message(b'R', &[0, 0, 0, 10, 1, 2]), wants].concat();
        assert!((1..30).all(|piece| {
            let mut sign_in = SignIn::default();
            wants.chunks(piece).try_for_each(|w| sign_in.hear(w)).is_err()
        }));
        let mut chance = crate::noise::Chance::new(3);
        for _ in 0..5000 {
            let mut sign_in = SignIn::default();
            let noise = chance.damage(&wants, &[b"R", &[0, 0, 0, 8], &[0xff; 4], &[0; 4]]);
            _ = noise.chunks(1 + chance.below(9)).try_for_each(|piece| sign_in.hear(piece));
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
