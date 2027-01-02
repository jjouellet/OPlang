//! Mail. It is saved in the same transaction as everything else that a request
//! does, and goes out after that. So nobody gets mail about something that did
//! not happen, and a mail server that is down only means that it comes later.
use crate::outside::{secure, Host, Stream};
use crate::parse;
use crate::reply::SITE;
use crate::server::{caught, MAILED};
use crate::schema::{OURS, PLAIN};
use crate::tls::Database;
use crate::{decode, Buf, Bump, Column, Ctx, Html, Query, Stop, Table, Time};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::cell::Cell;
use std::fmt::Write;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{watch, Mutex};
use tokio::time::{sleep, timeout};
use tokio_postgres::types::ToSql;
use tokio_postgres::Client;

const TIME: Column = Column { sql: "timestamp with time zone", default: Some("now()"), ..PLAIN };
/// Mail that still has to go out.
pub const MAIL_TABLE: Table = Table {
    name: "op_mail",
    columns: &[
        Column { name: "recipient", ..PLAIN },
        Column { name: "subject", ..PLAIN },
        Column { name: "html", ..PLAIN },
        Column { name: "created", ..TIME },
        Column { name: "tries", sql: "bigint", default: Some("0"), ..PLAIN },
        Column { name: "due", ..TIME },
    ],
    // The second one is for new mail, and the third one for what nobody took in two days.
    indexes: &["(\"due\", \"id\")", "(\"due\", \"id\") WHERE \"tries\" = 0", "(\"created\")"],
    ..OURS
};

/// Tries before it gives up, and minutes until then.
const MAX_TRIES: i64 = 10;
const MAX_AGE: i64 = 2 * 24 * 60;
/// The next one is not due any more for as long as sending it can take. If this
/// server stops halfway, another one, or the next one, takes over then. New mail
/// does not wait until it is due: that is only for the order. What is due comes
/// before all of that, so these are two questions that each have an index. As
/// one, with `OR`, the database would read all mail that waits for its next try.
const CLAIM: &str = "UPDATE op_mail SET tries = least(tries, 1000) + 1, due = now() + interval '30 minutes' \
     WHERE id = coalesce((SELECT id FROM op_mail WHERE due <= now() AND created > now() - interval '2 days' \
                          ORDER BY due, id LIMIT 1 FOR UPDATE SKIP LOCKED), \
                         (SELECT id FROM op_mail WHERE tries = 0 AND due > now() AND created > now() - interval '2 days' \
                          ORDER BY due, id LIMIT 1 FOR UPDATE SKIP LOCKED)) \
     RETURNING id, recipient, subject, html, created, tries";
const WAITING: &str = "SELECT count(*) FROM ((SELECT 1 FROM op_mail WHERE due <= now() AND created > now() - interval '2 days' LIMIT 4) \
     UNION ALL (SELECT 1 FROM op_mail WHERE tries = 0 AND due > now() AND created > now() - interval '2 days' LIMIT 4) LIMIT 4) m";
/// How many old ones go at a time, so that no query takes long.
const OLD: u64 = 1000;
/// How long a mail server may take for one step.
const STEP: Duration = Duration::from_secs(30);
/// And for the last one. Some look for viruses first, and whoever hangs up
/// before the answer does not know whether they took the message.
const LAST: Duration = Duration::from_secs(600);
/// Most conversations at the same time, so that a slow one does not hold up all
/// mail.
const TALKS: i64 = 4;
/// How often to look for mail that is due again, or that a server left behind
/// when it stopped.
const LOOK_AGAIN: Duration = Duration::from_secs(20);
/// The first wait after something failed.
const RETRY: Duration = Duration::from_secs(5);

/// The mail server, and whom mail is from.
struct Post {
    /// `None` writes mail to the log instead.
    server: Option<Server>,
    name: String,
    address: String,
}
struct Server {
    /// Whether it speaks TLS from the start. If not, it has to change to it.
    tls: bool,
    host: Host,
    account: Option<(String, String)>,
}
static POST: OnceLock<Post> = OnceLock::new();

/// Reads `smtps://user:password@smtp.example.com`. Never says what is in it.
fn server(s: &str) -> Option<Server> {
    let (tls, rest) = match (s.strip_prefix("smtps://"), s.strip_prefix("smtp://")) {
        (Some(r), _) => (true, r),
        (_, Some(r)) => (false, r),
        _ => return None,
    };
    let (account, place) = rest.trim_end_matches('/').rsplit_once('@').map_or((None, rest.trim_end_matches('/')), |(a, p)| (Some(a), p));
    let account = match account {
        None => None,
        Some(a) => {
            let arena = Bump::new();
            let (user, password) = a.split_once(':')?;
            let plain = |s| decode(&arena, s, false).filter(|s| !s.contains('\0')).map(String::from);
            Some((plain(user)?, plain(password)?))
        }
    };
    // The same rules as for a service, which is also a name and a port.
    let (host, port) = if place.contains(':') { place.rsplit_once(':')? } else { (place, if tls { "465" } else { "587" }) };
    let ok = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b));
    ok.then_some(Server { tls, host: Host::new(host, port.parse().ok()?), account })
}
/// Reads `Shop <hello@example.com>`, or only the address.
fn sender(s: &str) -> Option<(String, String)> {
    let (name, address) = match s.trim().strip_suffix('>').and_then(|s| s.rsplit_once('<')) {
        Some((name, address)) => (name.trim().trim_matches('"'), address),
        None => ("", s.trim()),
    };
    (parse::email(address) && address.is_ascii() && !name.chars().any(char::is_control)).then(|| (name.into(), address.into()))
}
/// A program that sends mail does not start without a way to do so.
pub(crate) fn start() -> Result<(), String> {
    let get = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let how = get("OP_MAIL").ok_or("OP_MAIL is not set, and this program sends mail. Set it to your mail server, like smtps://user:password@smtp.example.com, or to `log` to only write mail to the log while you try things out")?;
    let (server, from) = match how.trim() {
        "log" => {
            log!("[note] OP_MAIL is `log`, so mail is only written here, with all that is in it. Nobody gets any.");
            (None, get("OP_MAIL_FROM").unwrap_or("app@localhost.example".into()))
        }
        s => {
            let server = server(s).ok_or("OP_MAIL has to be `log`, or an address like smtps://user:password@smtp.example.com or smtp://user:password@smtp.example.com:587. In the password, write `%40` for `@`, `%2F` for `/` and `%25` for `%`")?;
            if get("OP_URL").is_none() {
                return Err("OP_URL is not set. Links in mail need the whole address of this site, like https://example.com".into());
            }
            (Some(server), get("OP_MAIL_FROM").ok_or("OP_MAIL_FROM is not set. It says whom mail is from, like Shop <hello@example.com>")?)
        }
    };
    let (name, address) = sender(&from).ok_or("OP_MAIL_FROM has to be an address, like Shop <hello@example.com>")?;
    let _ = POST.set(Post { server, name, address });
    Ok(())
}

impl<'a> Ctx<'a> {
    /// `ours` says that the address is one that the server has given. False if it
    /// was left out, because that address or this person already had so many.
    pub async fn mail(&self, add: &Query, ours: bool, to: &str, subject: &str, html: Html<'_>) -> Result<bool, Stop> {
        let mut before = self.mails.get();
        // In a route for everyone, that would tell a stranger who has an account:
        // only for someone who has one, there is mail that can be left out.
        let hidden = self.steady.get().is_some();
        // Or a stranger could fill someone's mailbox. This says nothing about it
        // to the visitor, who may not own the address. Services that sign what
        // they send are no strangers.
        if !ours && !self.signed.get() {
            // First what the sender may still send. Whoever is over that adds
            // nothing more, also not to what is remembered about addresses.
            let Some(n) = self.mails_before()? else { return Ok(hidden) };
            if !self.may_mail(to) {
                log!("[mail] not sent, because the same address already got 10 in 5 minutes");
                return Ok(hidden);
            }
            before = before.max(n);
        }
        let mut one_line = self.buf();
        one_line.extend(subject.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }));
        // In mail, an address has to say which site it is on. Only the compiler
        // writes a quote as it is, so this can only be in an attribute.
        let site = SITE.get().map_or("", |s| s);
        let html = html.0.replace(" href=\"/", &format!(" href=\"{site}/")).replace(" src=\"/", &format!(" src=\"{site}/"));
        // For each mail that someone sends, one of everyone else may go first.
        self.exec(add, &[&to, &&*one_line, &html, &f64::from(before)]).await?;
        self.mails.set(self.mails.get() + 1);
        Ok(true)
    }
}

/// The same without markup, for programs that do not show any.
fn plain(html: &str) -> String {
    let (mut out, mut rest, mut link) = (String::new(), html, None);
    let blank = |out: &mut String, lines: usize| {
        while out.ends_with(' ') {
            out.pop();
        }
        let have = out.len() - out.trim_end_matches('\n').len();
        if !out.is_empty() && have < lines {
            out.push_str(&"\n".repeat(lines - have));
        }
    };
    let words = |out: &mut String, text: &str| {
        for c in text.chars() {
            match c {
                ' ' | '\n' | '\r' | '\t' if out.is_empty() || out.ends_with([' ', '\n']) => {}
                '\n' | '\r' | '\t' => out.push(' '),
                c => out.push(c),
            }
        }
    };
    loop {
        let (text, tag) = rest.split_once('<').unwrap_or((rest, ""));
        words(&mut out, text);
        let Some((tag, next)) = tag.split_once('>') else { break };
        let get = |name: &str| tag.split_once(&format!(" {name}=\"")).and_then(|t| t.1.split_once('"')).map(|t| t.0);
        match tag.split(' ').next().unwrap_or("") {
            "br" => blank(&mut out, 1),
            "li" => {
                blank(&mut out, 1);
                out.push_str("- ");
            }
            "tr" | "/tr" | "dt" | "dd" | "/li" | "div" | "/div" => blank(&mut out, 1),
            "/td" | "/th" => out.push(' '),
            "p" | "/p" | "h1" | "/h1" | "h2" | "/h2" | "h3" | "/h3" | "h4" | "/h4" | "ul" | "/ul" | "ol" | "/ol" | "table" | "/table" | "blockquote" | "/blockquote" | "section" | "/section" | "main" | "header" | "footer" | "hr" => blank(&mut out, 2),
            "a" => link = get("href").map(|to| (to.strip_prefix("mailto:").map_or(to.into(), |a| a.replace("%40", "@")), out.len())),
            "/a" => {
                if let Some((to, from)) = link.take().filter(|(to, from): &(String, usize)| out.get(*from..).is_some_and(|t| t.trim() != to)) {
                    let gap = if out.len() > from { " " } else { "" };
                    let _ = write!(out, "{gap}({to})");
                }
            }
            "img" => words(&mut out, get("alt").unwrap_or("")),
            _ => {}
        }
        rest = next;
    }
    let known = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&nbsp;", " "), ("&amp;", "&")];
    known.iter().fold(out.trim().to_string(), |s, (from, to)| s.replace(from, to))
}

/// Base64 in lines, as mail wants it.
fn lines(s: &str) -> String {
    let all = STANDARD.encode(s);
    all.as_bytes().chunks(76).map(|l| format!("{}\r\n", String::from_utf8_lossy(l))).collect()
}
/// Text for a header. Everything but plain letters is encoded, so nothing in it
/// can become a header of its own.
fn header(s: &str) -> String {
    if s.len() < 60 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b" .,!?'-:/#".contains(&b)) {
        return s.into();
    }
    let (mut out, mut part) = (vec![], String::new());
    for c in s.chars() {
        // Each piece is at most 75 letters long, and no character is cut in two.
        if part.len() + c.len_utf8() > 42 {
            out.push(std::mem::take(&mut part));
        }
        part.push(c);
    }
    out.push(part);
    out.iter().map(|p| format!("=?utf-8?B?{}?=", STANDARD.encode(p))).collect::<Vec<_>>().join("\r\n ")
}
/// The whole message, as it goes to the mail server. Its number is the same each
/// time that it is tried, so whoever got it twice only sees it once.
fn message(from: &Post, to: &str, subject: &str, html: &str, at: Time, id: i64) -> String {
    let arena = Bump::new();
    let mut date = Buf::new_in(&arena);
    at.write_rfc2822(&mut date);
    let mark = crate::auth::hex(&crate::auth::random::<12>());
    let name = match header(&from.name) {
        n if n.is_empty() => n,
        // Without quotes, a comma in it would begin another address.
        n if n == from.name => format!("\"{n}\" "),
        n => format!("{n} "),
    };
    let domain = from.address.rsplit('@').next().unwrap_or("localhost");
    let part = |kind: &str, text: &str| format!("--{mark}\r\nContent-Type: text/{kind}; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}", lines(text));
    let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"></head><body>{html}</body></html>");
    format!(
        "From: {name}<{}>\r\nTo: <{to}>\r\nSubject: {}\r\nDate: {date}\r\nMessage-ID: <{id}.{:x}@{domain}>\r\nMIME-Version: 1.0\r\nAuto-Submitted: auto-generated\r\nContent-Type: multipart/alternative; boundary=\"{mark}\"\r\n\r\n{}{}--{mark}--\r\n",
        from.address, header(subject), at.0, part("plain", &plain(html)), part("html", &page),
    )
}

/// Why a mail did not go out.
enum Failed {
    /// Nobody has this address.
    Never(String),
    /// For a reason that can pass, such as a full mailbox, or a setting that
    /// someone still corrects.
    Later(String),
    /// The same, and there is nobody to talk to any more.
    Over(String),
}
impl Failed {
    fn why(self) -> String {
        match self {
            Failed::Never(why) | Failed::Later(why) | Failed::Over(why) => why,
        }
    }
}
fn refused(code: u16, said: &str, what: &str) -> Failed {
    let why = format!("the mail server answers {} to {what}", said.trim());
    match (code, what) {
        // Whoever says this hangs up.
        (421, _) => Failed::Over(why),
        // 550 alone can be about anything: too much mail today, or from here. Only
        // the second number tells, and these are the ones about the address.
        (500..=599, "the address") if matches!(said.get(4..).and_then(|s| s.split_whitespace().next()), Some("5.1.1" | "5.1.2" | "5.1.3" | "5.1.6" | "5.1.10" | "5.2.1")) => Failed::Never(why),
        _ => Failed::Later(why),
    }
}
/// A conversation with a mail server.
struct Talk(BufReader<Box<dyn Stream>>);
impl Talk {
    /// Reads one answer: its number, and all of its lines.
    async fn hear(&mut self, limit: Duration) -> Result<(u16, String), Failed> {
        let answer = async {
            let mut all = String::new();
            loop {
                let (mut line, mut some) = (Vec::new(), (&mut self.0).take(2000));
                some.read_until(b'\n', &mut line).await.map_err(|e| e.to_string())?;
                let line = String::from_utf8_lossy(&line);
                let code = line.get(..3).and_then(|c| c.parse().ok()).filter(|_| line.ends_with('\n') && all.len() < 50_000).ok_or("this is not how a mail server answers")?;
                all.push_str(&line);
                if line.as_bytes().get(3) != Some(&b'-') {
                    return Ok((code, all));
                }
            }
        };
        timeout(limit, answer).await.unwrap_or(Err("the mail server takes too long".into())).map_err(Failed::Over)
    }
    async fn say(&mut self, text: &str, limit: Duration) -> Result<(u16, String), Failed> {
        let all = async {
            self.0.write_all(text.as_bytes()).await?;
            self.0.write_all(b"\r\n").await?;
            self.0.flush().await
        };
        let said = timeout(STEP, all).await.map_err(|_| Failed::Over("the mail server takes too long".into()))?;
        said.map_err(|e| Failed::Over(e.to_string()))?;
        self.hear(limit).await
    }
    /// `what` stands for the text in messages, because that can be a password.
    async fn must(&mut self, text: &str, what: &str, want: u16) -> Result<String, Failed> {
        let (code, said) = self.say(text, STEP).await?;
        if code == want { Ok(said) } else { Err(refused(code, &said, what)) }
    }

    async fn open(to: &Server) -> Result<Talk, String> {
        let site = SITE.get().and_then(|s| s.split_once("://")).map_or("localhost", |s| s.1.split(':').next().unwrap_or("localhost"));
        let hello = format!("EHLO {}", if site.contains('[') { "localhost" } else { site });
        let tcp = to.host.connect().await?;
        let c = if to.tls { secure(&to.host, tcp).await? } else { Box::new(tcp) };
        let mut t = Talk(BufReader::new(c));
        if t.hear(STEP).await.map_err(Failed::why)?.0 != 220 {
            return Err("the mail server does not want to talk".into());
        }
        let mut can = t.must(&hello, "EHLO", 250).await.map_err(Failed::why)?;
        // On the same computer there is nobody in between.
        if !to.tls && !matches!(&*to.host.name, "localhost" | "127.0.0.1") {
            t.must("STARTTLS", "STARTTLS", 220).await.map_err(|e| format!("{}. Without encryption, no mail is sent", e.why()))?;
            // What came before that could be from anyone.
            if !t.0.buffer().is_empty() {
                return Err("someone else is talking for the mail server".into());
            }
            t = Talk(BufReader::new(secure(&to.host, t.0.into_inner()).await?));
            can = t.must(&hello, "EHLO", 250).await.map_err(Failed::why)?;
        }
        if let Some((user, password)) = &to.account {
            t.sign_in(&can, user, password).await.map_err(Failed::why)?;
        }
        Ok(t)
    }
    /// For a line with a name or a password in it. Some mail servers repeat
    /// what they did not like, so of their answer only the numbers are kept.
    async fn secret(&mut self, text: &str, what: &str, want: u16) -> Result<(), Failed> {
        let (code, said) = self.say(text, STEP).await?;
        if code == want {
            return Ok(());
        }
        let second = said.get(4..).and_then(|s| s.split_whitespace().next()).filter(|s| s.len() <= 8 && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
        Err(refused(code, &format!("{code} {}", second.unwrap_or("")), what))
    }
    /// Only in a way that the mail server offers. To one that offers none, or
    /// none of ours, the password is not sent.
    async fn sign_in(&mut self, can: &str, user: &str, password: &str) -> Result<(), Failed> {
        let ways = can.lines().find_map(|l| {
            let l = l.get(4..)?.to_ascii_uppercase();
            l.strip_prefix("AUTH ").or(l.strip_prefix("AUTH=")).map(String::from)
        });
        let offers = |way: &str| ways.as_deref().is_some_and(|all| all.split_whitespace().any(|w| w == way));
        if offers("PLAIN") {
            self.secret(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{user}\0{password}"))), "the name and password", 235).await?;
        } else if offers("LOGIN") {
            self.must("AUTH LOGIN", "AUTH LOGIN", 334).await?;
            self.secret(&STANDARD.encode(user), "the name", 334).await?;
            self.secret(&STANDARD.encode(password), "the password", 235).await?;
        } else {
            return Err(Failed::Later(match ways {
                None => "the mail server does not offer to sign in, and OP_MAIL has a name and a password. They are not sent to it".into(),
                Some(ways) => format!("the mail server only offers to sign in with {}, and this program does that with PLAIN or LOGIN. The name and the password are not sent to it", ways.chars().take(100).collect::<String>()),
            }));
        }
        Ok(())
    }
    async fn send(&mut self, from: &str, to: &str, message: &str) -> Result<(), Failed> {
        // Another program can have written it into the database.
        if !to.is_ascii() || !parse::email(to) {
            return Err(Failed::Never("mail servers do not know such an address".into()));
        }
        self.must(&format!("MAIL FROM:<{from}>"), "the sender", 250).await?;
        let (code, said) = self.say(&format!("RCPT TO:<{to}>"), STEP).await?;
        if !matches!(code, 250 | 251) {
            return Err(refused(code, &said, "the address"));
        }
        self.must("DATA", "DATA", 354).await?;
        // No line starts with a dot: they are headers, base64 or a mark.
        match self.say(&format!("{message}."), LAST).await? {
            (250, _) => Ok(()),
            (code, said) => Err(refused(code, &said, "the message")),
        }
    }
}

/// What the conversations share.
struct Shared<'a> {
    at: &'a Database,
    /// One connection for all who are at work, until the last of them is done.
    /// So nobody keeps one while there is no mail.
    db: Mutex<Weak<Client>>,
    /// How many of them are only beginning.
    opening: Cell<i64>,
    /// After something failed, nobody does anything until then, and the next time
    /// for longer. Mail servers shut out who keeps on knocking.
    quiet: Cell<Instant>,
    pause: Cell<Duration>,
}
/// Sends mail until the server stops, but it does not stop in the middle of a
/// message.
pub(crate) async fn work(at: &Database, stop: watch::Receiver<bool>) {
    let all = Shared { at, db: Mutex::default(), opening: Cell::new(0), quiet: Cell::new(Instant::now()), pause: Cell::new(RETRY) };
    let one = || all.one(stop.clone());
    tokio::join!(one(), one(), one(), one());
}
impl Shared<'_> {
    async fn one(&self, mut stop: watch::Receiver<bool>) {
        let quiet = || self.quiet.get().saturating_duration_since(Instant::now());
        loop {
            if quiet().is_zero() {
                if let Err(why) = caught(self.deliver(&stop)).await.unwrap_or(Err("this work crashed".into())) {
                    self.failed(&why);
                }
            }
            let wait = Some(quiet()).filter(|q| !q.is_zero());
            tokio::select! {
                biased;
                _ = stop.wait_for(|s| *s) => return,
                _ = MAILED.notified(), if wait.is_none() => {}
                _ = sleep(wait.unwrap_or(LOOK_AGAIN)) => {}
            }
        }
    }
    fn failed(&self, why: &str) {
        log!("[later] {}", why.escape_debug());
        // Several can fail at the same time, for the same reason.
        if self.quiet.get() <= Instant::now() {
            self.quiet.set(Instant::now() + self.pause.get());
            self.pause.set((self.pause.get() * 2).min(RETRY * 32));
        }
    }
    async fn db(&self) -> Result<Rc<Client>, String> {
        let mut db = self.db.lock().await;
        if let Some(open) = db.upgrade().filter(|c| !c.is_closed()) {
            return Ok(open);
        }
        let new = Rc::new(crate::connect(self.at).await?);
        *db = Rc::downgrade(&new);
        Ok(new)
    }

    /// Writes down what became of a mail, and asks again until the database has it,
    /// on a new connection if this one is gone. Otherwise a mail that went out
    /// would still be there, and go out again at its next try. Only a server that
    /// stops gives up.
    async fn surely(&self, db: &mut Rc<Client>, stop: &watch::Receiver<bool>, id: i64, sql: &str, with: &[&(dyn ToSql + Sync)]) -> Result<(), String> {
        let (mut stop, mut told) = (stop.clone(), String::new());
        loop {
            let why = match db.execute(sql, with).await {
                Ok(_) => return Ok(()),
                Err(e) => format!("database: {}", crate::why(&e)),
            };
            // The same each second would hide what else there is to read.
            if why != told {
                log!("[later] what became of mail {id} is not saved yet: {}", why.escape_debug());
                told.clone_from(&why);
            }
            tokio::select! {
                biased;
                _ = stop.wait_for(|s| *s) => return Err(why),
                _ = sleep(Duration::from_secs(1)) => {}
            }
            if let Ok(new) = self.db().await {
                *db = new;
            }
        }
    }

    /// Sends everything that is due. Fails if that cannot work now.
    async fn deliver(&self, stop: &watch::Receiver<bool>) -> Result<(), String> {
        let post = POST.get().ok_or("not ready")?;
        let query = |e: tokio_postgres::Error| format!("database: {}", crate::why(&e));
        let mut db = self.db().await?;
        let waiting: i64 = db.query_one(WAITING, &[]).await.map_err(query)?.get(0);
        // After something went wrong, one of them looks whether it works again.
        let most = if self.pause.get() > RETRY { 1 } else { TALKS };
        if self.opening.get() >= waiting.min(most) {
            return Ok(());
        }
        // First, so that a server that is down does not use up any tries.
        let mut talk = match &post.server {
            Some(s) => {
                self.opening.set(self.opening.get() + 1);
                let open = Talk::open(s).await;
                self.opening.set(self.opening.get() - 1);
                Some(open?)
            }
            None => None,
        };
        while !*stop.borrow() {
            let Some(r) = db.query_opt(CLAIM, &[]).await.map_err(query)? else { break };
            // There may be more, for someone who has nothing to do.
            MAILED.notify_one();
            let (id, to, subject, html, at, tries): (i64, &str, &str, &str, Time, i64) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
            let sent = match &mut talk {
                Some(t) => t.send(&post.address, to, &message(post, to, subject, html, at, id)).await,
                None => {
                    let text = plain(html).lines().map(|l| format!("\n[mail]   {}", l.escape_debug())).collect::<String>();
                    log!("[mail] to {}: {}{text}", to.escape_debug(), subject.escape_debug());
                    Ok(())
                }
            };
            // Who it was for is nobody's business, also not of who reads the log.
            // Mail servers like to repeat the address.
            let said = |why: &str| why.replace(to, "...").escape_debug().to_string();
            // In how many minutes to try again.
            let again = match &sent {
                Ok(()) => None,
                Err(Failed::Never(why)) => {
                    log!("[mail] {id} cannot be delivered: {}", said(why));
                    None
                }
                Err(Failed::Later(why) | Failed::Over(why)) => {
                    let wait = (5 * 3_i64.pow(tries.clamp(1, MAX_TRIES) as u32 - 1)).min(720);
                    let old = (crate::now().0 - at.0) / 60_000_000;
                    let next = Some(wait).filter(|w| tries < MAX_TRIES && old + w < MAX_AGE);
                    log!("[mail] {id} did not go out, {}: {}", if next.is_some() { "and will be tried again" } else { "and this was the last try" }, said(why));
                    next
                }
            };
            match again {
                None => self.surely(&mut db, stop, id, "DELETE FROM op_mail WHERE id = $1", &[&id]).await?,
                Some(wait) => self.surely(&mut db, stop, id, "UPDATE op_mail SET due = now() + $2 * interval '1 minute' WHERE id = $1", &[&id, &(wait as f64)]).await?,
            }
            match (sent, &mut talk) {
                (Err(Failed::Over(_)), _) => return Err("the mail server does not go on with this conversation".into()),
                // Starts over with the next one, if the server is still there.
                (Err(_), Some(t)) => _ = t.must("RSET", "RSET", 250).await.map_err(|_| "the mail server hung up")?,
                _ => {}
            }
            self.pause.set(RETRY);
        }
        if let Some(t) = &mut talk {
            let _ = t.say("QUIT", STEP).await;
        }
        Ok(())
    }
}

/// Removes mail that nobody took in all that time, or that waited for so long
/// because the server did not run. Nobody expects it any more.
pub(crate) async fn tidy(db: &Client) -> Result<(), tokio_postgres::Error> {
    let (mut old, mut some) = (0, OLD);
    while some == OLD {
        some = db.execute("DELETE FROM op_mail WHERE id IN (SELECT id FROM op_mail WHERE created <= now() - interval '2 days' ORDER BY created LIMIT $1)", &[&(OLD as i64)]).await?;
        old += some;
    }
    if old > 0 {
        log!("[mail] {old} did not go out in two days, and will not be tried again");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        let s = server("smtps://me%40shop.example:p%3A%40s:s%2F@smtp.example.com").unwrap();
        assert_eq!((s.tls, &*s.host.name, s.host.port, s.account), (true, "smtp.example.com", 465, Some(("me@shop.example".into(), "p:@s:s/".into()))));
        let s = server("smtp://localhost:25/").unwrap();
        assert_eq!((s.tls, &*s.host.name, s.host.port, s.account), (false, "localhost", 25, None));
        for wrong in ["", "smtp.example.com", "https://a.b", "smtp://", "smtp://a:x", "smtp://user@a.b", "smtp://a b", "smtp://u:%00@a.b", "smtp://a.b\r\nx"] {
            assert!(server(wrong).is_none(), "{wrong}");
        }
        assert_eq!(sender("\"The Shop\" <hi@shop.example>"), Some(("The Shop".into(), "hi@shop.example".into())));
        assert_eq!(sender("hi@shop.example"), Some((String::new(), "hi@shop.example".into())));
        for wrong in ["", "Shop", "Shop <hi>", "a\r\nb <hi@shop.example>", "Shop <hi@shop.example> x"] {
            assert_eq!(sender(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn plain_text() {
        for (html, want) in [
            ("<p>Hi  Ann &amp; Bob,</p>\n  <p>Your <b>order</b>\n is <br>ready.</p>", "Hi Ann & Bob,\n\nYour order is\nready."),
            ("<p><a href=\"https://a.b/?x=1&amp;y=2\">Open it</a>.</p>", "Open it (https://a.b/?x=1&y=2)."),
            ("<a href=\"https://a.b/\">https://a.b/</a>", "https://a.b/"),
            ("<a href=\"mailto:a%40b.c\">Answer</a> <a href=\"mailto:a%40b.c\">a@b.c</a>", "Answer (a@b.c) a@b.c"),
            ("<h1>A</h1><ul><li>one</li><li>two</li></ul><p>b</p>", "A\n\n- one\n- two\n\nb"),
            ("<table><tr><td>1</td><td>2</td></tr><tr><td>3</td></tr></table>", "1 2\n3"),
            ("&amp;lt;b&amp;gt; <img src=\"x\" alt=\"A cat\"><a href=\"/x\"></a>", "&lt;b&gt; A cat(/x)"),
            ("a &lt;b&gt;", "a <b>"),
        ] {
            assert_eq!(plain(html), want, "{html}");
        }
    }

    #[test]
    fn messages() {
        let from = Post { server: None, name: "Caf\u{e9}".into(), address: "hi@shop.example".into() };
        let m = message(&from, "ann@example.com", "Hi\u{e9}\r\nBcc: x@y.z", "<p>.\r\n.</p>", Time(0), 7);
        let (head, body) = m.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("From: =?utf-8?B?Q2Fmw6k=?= <hi@shop.example>\r\nTo: <ann@example.com>\r\nSubject: =?utf-8?B?"), "{head}");
        assert!(head.contains("\r\nDate: Thu, 01 Jan 1970 00:00:00 +0000\r\nMessage-ID: <7.") && !m.contains("Bcc"), "{head}");
        for (name, want) in [("", "From: <hi@"), ("Shop, Inc.", "From: \"Shop, Inc.\" <hi@"), ("A \"B\"", "From: =?utf-8?B?QSAiQiI=?= <hi@")] {
            let m = message(&Post { name: name.into(), ..Post { server: None, name: String::new(), address: from.address.clone() } }, "a@b.c", "x", "", Time(0), 1);
            assert!(m.starts_with(want), "{m}");
        }
        assert!(m.split("\r\n").all(|l| l.len() <= 78 && !l.starts_with('.') && !l.contains(['\r', '\n'])) && body.ends_with("--\r\n"));
        assert_eq!([header("Your order: 5"), header("a\r\nb").replace("\r\n ", "")], ["Your order: 5".to_string(), "=?utf-8?B?YQ0KYg==?=".into()]);
        // The same number each time, but the mark between the parts is a new one.
        let (one, two) = (message(&from, "a@b.c", "x", "", Time(255), 7), message(&from, "a@b.c", "x", "", Time(255), 7));
        assert!(one != two && [one, two].iter().all(|m| m.contains("\r\nMessage-ID: <7.ff@shop.example>\r\n")));
        let long = header(&"\u{e9}\u{4e2d}".repeat(40));
        assert!(long.split("\r\n ").count() > 3 && long.split("\r\n ").all(|l| l.len() <= 75));
    }
    #[test]
    fn who_is_not_there() {
        let kind = |code: u16, said: &str, what: &str| match refused(code, said, what) {
            Failed::Never(_) => "never",
            Failed::Later(_) => "later",
            Failed::Over(_) => "over",
        };
        for (code, said, want) in [
            (550, "550 5.1.1 No such user\r\n", "never"),
            (550, "550-5.1.1 The account does not exist.\r\n550 5.1.1 Look at https://a.b\r\n", "never"),
            (550, "550 5.1.10 null MX\r\n", "never"),
            (550, "550 5.2.1 The mailbox is disabled\r\n", "never"),
            // Everything else can pass.
            (550, "550 No such user, or too much mail\r\n", "later"),
            (550, "550 5.4.5 Daily limit exceeded\r\n", "later"),
            (550, "550 5.7.1 Relay not permitted\r\n", "later"),
            (552, "552 5.2.2 The mailbox is full\r\n", "later"),
            (550, "550 5.1.17 x\r\n", "later"),
            (550, "550\r\n", "later"),
            (450, "450 4.2.1 Try again\r\n", "later"),
            (421, "421 4.7.0 Too many connections\r\n", "over"),
        ] {
            assert_eq!(kind(code, said, "the address"), want, "{said}");
        }
        assert_eq!(kind(550, "550 5.1.1 x\r\n", "the sender"), "later");
    }

    #[test]
    fn the_last_answer_can_take_minutes() {
        tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap().block_on(async {
            let (here, there) = tokio::io::duplex(1000);
            tokio::spawn(async move {
                let (heard, mut say) = tokio::io::split(there);
                let mut lines = BufReader::new(heard).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let (minutes, answer) = match &*line {
                        "Hello" => continue,
                        "DATA" => (0, "354 go on\r\n"),
                        "." => (9, "250 got it\r\n"),
                        _ => (0, "250 fine\r\n"),
                    };
                    sleep(Duration::from_secs(minutes * 60)).await;
                    say.write_all(answer.as_bytes()).await.unwrap();
                }
            });
            // Whoever hangs up before that sends it again, and they get it twice.
            let mut t = Talk(BufReader::new(Box::new(here)));
            assert!(t.send("me@shop.example", "eve@example.com", "Hello\r\n").await.is_ok());
        })
    }

    /// Signs in to a mail server that says all of this, whatever it hears, and sends it a message.
    /// Gives whether that worked, and what it heard.
    fn talk(says: &[u8]) -> (Result<(), String>, String) {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let (here, mut there) = tokio::io::duplex(1 << 20);
            there.write_all(says).await.unwrap();
            there.shutdown().await.unwrap();
            let mut t = Talk(BufReader::new(Box::new(here)));
            let done = async {
                t.hear(STEP).await?;
                let can = t.must("EHLO shop.example", "EHLO", 250).await?;
                t.sign_in(&can, "ann", "hunter2").await?;
                t.send("me@shop.example", "eve@example.com", "Hello\r\n").await
            }.await.map_err(Failed::why);
            drop(t);
            let mut heard = String::new();
            there.read_to_string(&mut heard).await.unwrap();
            (done, heard)
        })
    }

    #[test]
    fn damaged_mail_servers() {
        let good = "220 post.example\r\n250-post.example\r\n250-AUTH PLAIN LOGIN\r\n250 8BITMIME\r\n235 2.7.0 fine\r\n250 fine\r\n250 fine\r\n354 go on\r\n250 got it\r\n";
        assert_eq!(talk(good.as_bytes()).0, Ok(()));
        let pieces: [&[u8]; 14] = [b"\r\n", b"\n", b"250", b"250-", b"-", b" ", b"AUTH", b"550 5.1.1 ", b"421 ", b"\xff", b"\xc3\xa9", b"\0", b"334 ", b"99999"];
        let mut chance = crate::noise::Chance::new(7);
        let mut fine = 0;
        for _ in 0..5_000 {
            let says = chance.damage(good.as_bytes(), &pieces);
            let (done, heard) = talk(&says);
            fine += usize::from(done.is_ok());
            // The password only goes to one that offers to take it, and is never a part of what is said.
            let offers = String::from_utf8_lossy(&says).to_ascii_uppercase();
            assert!(!heard.contains("AUTH") || offers.contains("AUTH"), "{offers}");
            assert!(done.is_ok() || !done.unwrap_err().contains(&STANDARD.encode("hunter2")));
        }
        assert!((100..4_500).contains(&fine), "{fine}");
        // It ends, however many lines come.
        assert!(talk(&b"250-x\r\n".repeat(20_000)).0.is_err() && talk(&b"2".repeat(100_000)).0.is_err());
    }

    #[test]
    fn damaged_markup_in_mail() {
        let good = "<h1>Hi &amp; hello</h1><p>Your <a href=\"https://a.b/?x=1&amp;y=2\">order</a>\n is <br>ready.</p><ul><li>one</li></ul><img src=\"x\" alt=\"A cat\">";
        let pieces = ["<", ">", "\"", "&amp;", "&lt;", "<a href=\"", "</a>", "\r\n.\r\n", "\u{e9}", "<br>", "\0", " alt=\""];
        let from = Post { server: None, name: "Shop".into(), address: "hi@shop.example".into() };
        let mut chance = crate::noise::Chance::new(8);
        for _ in 0..5_000 {
            let html = chance.damage_text(good, &pieces);
            let m = message(&from, "ann@example.com", &html, &html, Time(0), 7);
            // Nothing in it can end the message, or begin a line of its own.
            assert!(m.split("\r\n").all(|l| l.len() <= 78 && !l.starts_with('.') && !l.contains(['\r', '\n'])), "{html:?}");
            _ = (server(&chance.damage_text("smtps://ann:p%40ss@post.example:465", &["@", ":", "/", "%", "%00"])), sender(&chance.damage_text("Shop <hello@example.com>", &["<", ">", "@", "\"", "\n"])));
        }
        for (what, one) in [("openings", "<"), ("links", "<a href=\"x\">a</a>"), ("links without an end", "<a href=\"x\">"), ("ends", "</a>"), ("paragraphs", "<p>"), ("lines", "\n"), ("signs", "&amp;"), ("spaces", " ")] {
            crate::noise::grows_evenly(what, 2_000, |n| one.repeat(n), |s| _ = plain(s));
        }
        crate::noise::grows_evenly("a subject", 2_000, |n| "\u{e9}".repeat(n), |s| _ = header(s));
    }

    #[test]
    fn one_time_limit_for_an_answer() {
        let run = |f| tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f);
        run(async {
            let (here, mut there) = tokio::io::duplex(100);
            let mut t = Talk(BufReader::new(Box::new(here)));
            tokio::spawn(async move {
                // It never ends, and each line comes in time.
                while there.write_all(b"250-and more\r\n").await.is_ok() {
                    sleep(Duration::from_millis(20)).await;
                }
            });
            let start = Instant::now();
            assert!(matches!(t.hear(Duration::from_millis(200)).await, Err(Failed::Over(_))));
            assert!(start.elapsed() < Duration::from_secs(2));
        })
    }
}
