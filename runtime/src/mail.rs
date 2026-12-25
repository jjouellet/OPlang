//! Mail. It is saved in the same transaction as everything else that a request
//! does, and goes out after that. So nobody gets mail about something that did
//! not happen, and a mail server that is down only means that it comes later.
use crate::outside::{connect, secure, Stream};
use crate::parse;
use crate::reply::SITE;
use crate::{decode, Buf, Bump, Column, Ctx, Html, Query, Stop, Table, Time};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fmt::Write;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_postgres::Client;

const TEXT: Column = Column { name: "recipient", sql: "text", null: false, unique: false, default: None, check: None, refs: None };
const TIME: Column = Column { sql: "timestamp with time zone", default: Some("now()"), ..TEXT };
/// Mail that still has to go out.
pub const MAIL_TABLE: Table = Table {
    name: "op_mail",
    columns: &[
        TEXT,
        Column { name: "subject", ..TEXT },
        Column { name: "html", ..TEXT },
        Column { name: "created", ..TIME },
        Column { name: "tries", sql: "bigint", default: Some("0"), ..TEXT },
        Column { name: "due", ..TIME },
    ],
    indexes: &["(\"due\")"],
    uniques: &[],
    inserts: true,
};

/// Tries before it gives up: over about two days.
const MAX_TRIES: i64 = 10;
/// The next one first moves to a later time. If this server stops halfway,
/// another one, or the next one, takes over then.
const CLAIM: &str = "UPDATE op_mail SET tries = tries + 1, due = now() + least(5 * 3 ^ tries, 720) * interval '1 minute' \
     WHERE id = (SELECT id FROM op_mail WHERE due <= now() ORDER BY due, id LIMIT 1 FOR UPDATE SKIP LOCKED) \
     RETURNING id, recipient, subject, html, created, tries";
/// How long a mail server may take for one step.
const STEP: Duration = Duration::from_secs(30);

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
    host: String,
    port: u16,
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
    ok.then_some(Server { tls, host: host.into(), port: port.parse().ok()?, account })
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
            eprintln!("[note] OP_MAIL is `log`, so mail is only written here, with all that is in it. Nobody gets any.");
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
    /// `any` says that the address can be anyone's, and not one from a setting.
    pub async fn mail(&self, add: &Query, any: bool, to: &str, subject: &str, html: Html<'_>) -> Result<(), Stop> {
        // Or a stranger could fill someone's mailbox. This says nothing about it
        // to the visitor, who may not own the address. Services that sign what
        // they send are no strangers.
        if any && !self.signed.get() && !self.may_mail(to) {
            eprintln!("[mail] not sent, because the same address already got 10 in 5 minutes");
            return Ok(());
        }
        let mut one_line = self.buf();
        one_line.extend(subject.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }));
        // In mail, an address has to say which site it is on. Only the compiler
        // writes a quote as it is, so this can only be in an attribute.
        let site = SITE.get().map_or("", |s| s);
        let html = html.0.replace(" href=\"/", &format!(" href=\"{site}/")).replace(" src=\"/", &format!(" src=\"{site}/"));
        self.exec(add, &[&to, &&*one_line, &html]).await?;
        self.mailed.set(true);
        Ok(())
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
/// The whole message, as it goes to the mail server.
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
        "From: {name}<{}>\r\nTo: <{to}>\r\nSubject: {}\r\nDate: {date}\r\nMessage-ID: <{id}.{mark}@{domain}>\r\nMIME-Version: 1.0\r\nAuto-Submitted: auto-generated\r\nContent-Type: multipart/alternative; boundary=\"{mark}\"\r\n\r\n{}{}--{mark}--\r\n",
        from.address, header(subject), part("plain", &plain(html)), part("html", &page),
    )
}

/// Why a mail did not go out: because nobody has this address, or for a reason
/// that can pass, such as a setting that someone still corrects.
enum Failed {
    Never(String),
    Later(String),
}
impl From<String> for Failed {
    fn from(why: String) -> Self {
        Failed::Later(why)
    }
}

fn refusal(said: &str, what: &str) -> String {
    format!("the mail server answers {} to {what}", said.trim())
}
/// A conversation with a mail server.
struct Talk(BufReader<Box<dyn Stream>>);
impl Talk {
    /// Reads one answer: its number, and all of its lines.
    async fn hear(&mut self) -> Result<(u16, String), String> {
        let mut all = String::new();
        loop {
            let (mut line, mut some) = (Vec::new(), (&mut self.0).take(2000));
            timeout(STEP, some.read_until(b'\n', &mut line)).await.map_err(|_| "the mail server takes too long")?.map_err(|e| e.to_string())?;
            let line = String::from_utf8_lossy(&line);
            let code = line.get(..3).and_then(|c| c.parse().ok()).filter(|_| line.ends_with('\n') && all.len() < 50_000).ok_or("this is not how a mail server answers")?;
            all.push_str(&line);
            if line.as_bytes().get(3) != Some(&b'-') {
                return Ok((code, all));
            }
        }
    }
    async fn say(&mut self, text: &str) -> Result<(u16, String), String> {
        let all = async {
            self.0.write_all(text.as_bytes()).await?;
            self.0.write_all(b"\r\n").await?;
            self.0.flush().await
        };
        timeout(STEP, all).await.map_err(|_| "the mail server takes too long")?.map_err(|e| e.to_string())?;
        self.hear().await
    }
    /// `what` stands for the text in messages, because that can be a password.
    async fn must(&mut self, text: &str, what: &str, want: u16) -> Result<String, String> {
        let (code, said) = self.say(text).await?;
        if code == want { Ok(said) } else { Err(refusal(&said, what)) }
    }

    async fn open(to: &Server) -> Result<Talk, String> {
        let site = SITE.get().and_then(|s| s.split_once("://")).map_or("localhost", |s| s.1.split(':').next().unwrap_or("localhost"));
        let hello = format!("EHLO {}", if site.contains('[') { "localhost" } else { site });
        let tcp = connect(&to.host, to.port).await?;
        let c = if to.tls { secure(&to.host, tcp).await? } else { Box::new(tcp) };
        let mut t = Talk(BufReader::new(c));
        if t.hear().await?.0 != 220 {
            return Err("the mail server does not want to talk".into());
        }
        let mut can = t.must(&hello, "EHLO", 250).await?;
        // On the same computer there is nobody in between.
        if !to.tls && !matches!(&*to.host, "localhost" | "127.0.0.1") {
            t.must("STARTTLS", "STARTTLS", 220).await.map_err(|why| format!("{why}. Without encryption, no mail is sent"))?;
            // What came before that could be from anyone.
            if !t.0.buffer().is_empty() {
                return Err("someone else is talking for the mail server".into());
            }
            t = Talk(BufReader::new(secure(&to.host, t.0.into_inner()).await?));
            can = t.must(&hello, "EHLO", 250).await?;
        }
        if let Some((user, password)) = &to.account {
            let ways = can.lines().find_map(|l| l.get(4..)?.strip_prefix("AUTH ")).unwrap_or("PLAIN").to_ascii_uppercase();
            if ways.split_whitespace().any(|w| w == "PLAIN") {
                t.must(&format!("AUTH PLAIN {}", STANDARD.encode(format!("\0{user}\0{password}"))), "the name and password", 235).await?;
            } else {
                t.must("AUTH LOGIN", "AUTH LOGIN", 334).await?;
                t.must(&STANDARD.encode(user), "the name", 334).await?;
                t.must(&STANDARD.encode(password), "the password", 235).await?;
            }
        }
        Ok(t)
    }
    async fn send(&mut self, from: &str, to: &str, message: &str) -> Result<(), Failed> {
        // Another program can have written it into the database.
        if !to.is_ascii() || !parse::email(to) {
            return Err(Failed::Never("mail servers do not know such an address".into()));
        }
        self.must(&format!("MAIL FROM:<{from}>"), "the sender", 250).await?;
        let (code, said) = self.say(&format!("RCPT TO:<{to}>")).await?;
        match code {
            250 | 251 => {}
            // 5.7 is not about the address, but about who may send here.
            500..=599 if said.get(4..8) != Some("5.7.") => return Err(Failed::Never(refusal(&said, "the address"))),
            _ => return Err(refusal(&said, "the address").into()),
        }
        self.must("DATA", "DATA", 354).await?;
        // No line starts with a dot: they are headers, base64 or a mark.
        self.must(&format!("{message}."), "the message", 250).await?;
        Ok(())
    }
}

/// Sends everything that is due, until the server stops. Fails if that cannot
/// work now.
pub(crate) async fn deliver(db: &Client, stop: &watch::Receiver<bool>) -> Result<(), String> {
    let post = POST.get().ok_or("not ready")?;
    let query = |e: tokio_postgres::Error| e.to_string();
    let any = db.query_one("SELECT EXISTS (SELECT FROM op_mail WHERE due <= now())", &[]).await.map_err(query)?;
    if !any.get::<_, bool>(0) {
        return Ok(());
    }
    // First, so that a server that is down does not use up any tries.
    let mut talk = match &post.server {
        Some(s) => Some(Talk::open(s).await?),
        None => None,
    };
    while !*stop.borrow() {
        let Some(r) = db.query_opt(CLAIM, &[]).await.map_err(query)? else { break };
        let (id, to, subject, html, at, tries): (i64, &str, &str, &str, Time, i64) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        let sent = match &mut talk {
            Some(t) => t.send(&post.address, to, &message(post, to, subject, html, at, id)).await,
            None => {
                let text = plain(html).lines().map(|l| format!("\n[mail]   {}", l.escape_debug())).collect::<String>();
                eprintln!("[mail] to {}: {}{text}", to.escape_debug(), subject.escape_debug());
                Ok(())
            }
        };
        let done = match &sent {
            Ok(()) => true,
            // Who it was for is nobody's business, also not of who reads the log.
            // Mail servers like to repeat the address.
            Err(Failed::Never(why)) => {
                eprintln!("[mail] {id} cannot be delivered: {}", why.replace(to, "...").escape_debug());
                true
            }
            Err(Failed::Later(why)) => {
                let last = tries >= MAX_TRIES;
                eprintln!("[mail] {id} did not go out, {}: {}", if last { "and this was the last try" } else { "and will be tried again" }, why.replace(to, "...").escape_debug());
                last
            }
        };
        if done {
            db.execute("DELETE FROM op_mail WHERE id = $1", &[&id]).await.map_err(query)?;
        }
        if let (Err(_), Some(t)) = (sent, &mut talk) {
            // Starts over with the next one, if the server is still there.
            t.must("RSET", "RSET", 250).await.map_err(|_| "the mail server hung up")?;
        }
    }
    if let Some(t) = &mut talk {
        let _ = t.say("QUIT").await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings() {
        let s = server("smtps://me%40shop.example:p%3A%40s:s%2F@smtp.example.com").unwrap();
        assert_eq!((s.tls, &*s.host, s.port, s.account), (true, "smtp.example.com", 465, Some(("me@shop.example".into(), "p:@s:s/".into()))));
        let s = server("smtp://localhost:25/").unwrap();
        assert_eq!((s.tls, &*s.host, s.port, s.account), (false, "localhost", 25, None));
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
        let long = header(&"\u{e9}\u{4e2d}".repeat(40));
        assert!(long.split("\r\n ").count() > 3 && long.split("\r\n ").all(|l| l.len() <= 75));
    }
}
