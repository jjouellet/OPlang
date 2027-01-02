//! For tests that open pages: a real server with an empty database of its own, and
//! visitors who each have their own cookies.
use crate::server::App;
use crate::tls::Database;
use crate::upload::{form_with, Files};
use crate::{Bump, Ctx, Pool, Req, SecretKey, Signer, Stop};
use std::collections::BTreeMap;
use std::future::Future;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Where such databases can be made. Never `DATABASE_URL`, because that can be one that
/// people use.
const PLACE: &str = "OP_TEST_DATABASE";
const WAIT: Duration = Duration::from_secs(30);

pub struct World {
    server: Child,
    port: u16,
    /// The cookies of each visitor.
    all: BTreeMap<&'static str, BTreeMap<String, String>>,
    database: Option<(String, String)>,
    log: PathBuf,
    own: PathBuf,
    /// The settings that its server has.
    made_up: &'static [(&'static str, &'static str)],
}
/// What someone sends: the fields of a form, or of an object in JSON, without its braces.
pub enum Sends<'a> {
    Form(&'a [(&'a str, &'a str)]),
    /// A form with files in it.
    Files(&'a [(&'a str, &'a str)], Files<'a>),
    Json(&'a str),
}
/// How a service signs that, and the setting with its key.
type Signed = Option<(Signer, &'static str)>;
/// What came back.
pub struct Seen<'a> {
    pub status: i64,
    /// What a person can read, and all of it.
    pub text: &'a str,
    pub html: &'a str,
    /// Where a redirect goes, or nothing.
    pub leads_to: &'a str,
}

fn asks(url: &str, sql: &str) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let database = Database::new(url)?;
    rt.block_on(async { crate::connect(&database).await?.batch_execute(sql).await.map_err(|e| crate::why(&e)) })
}
/// The same address with another database.
fn within(url: &str, name: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let (server, more) = rest.split_once('/').unwrap_or((rest, ""));
    let options = more.split_once('?').map_or(String::new(), |o| format!("?{}", o.1));
    Some(format!("{scheme}://{server}/{name}{options}"))
}

/// What a server says when someone else has its port.
const TAKEN: &str = "in use";

/// Runs one test. A test that opens pages can add rows before that, in the database that
/// its server has, which is one that nothing else uses.
pub(crate) fn run<A: App>(n: usize, pages: bool) -> Result<(), String> {
    // It makes and removes that database itself, so it comes before what follows and goes
    // after it.
    let mut w = if pages { Some(World::new::<A>()?) } else { None };
    let to = match w.as_ref().and_then(|w| w.database.as_ref()) {
        Some((url, _)) => Database::new(url)?,
        None => Database::none(),
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    // Only what changes something is saved in one go.
    let (parts, _) = hyper::Request::post("/").body(()).map_err(|e| e.to_string())?.into_parts();
    let req = Req::new(parts, [127, 0, 0, 1].into(), None);
    let arena = Bump::new();
    tokio::task::LocalSet::new().block_on(&rt, async {
        let pool = Pool::new(to, 1, 0, 1, 0);
        let cx = Ctx::new(&arena, &req, &pool);
        waiting(&cx, A::test(&cx, n, &mut w)).await
    })
}
/// Puts in what a new site starts with, all of it or nothing, and only once. Gives whether it
/// did: false if someone had put something in there before, and None if this was done earlier.
pub(crate) async fn first<A: App>(to: Database) -> Result<Option<bool>, String> {
    // What a connection does beside this goes into such a set, also when it ends.
    tokio::task::LocalSet::new().run_until(added::<A>(to)).await
}
async fn added<A: App>(to: Database) -> Result<Option<bool>, String> {
    let (parts, _) = hyper::Request::post("/").body(()).map_err(|e| e.to_string())?.into_parts();
    let (req, arena, pool) = (Req::new(parts, [127, 0, 0, 1].into(), None), Bump::new(), Pool::new(to, 1, 0, 1, 0));
    let cx = Ctx::new(&arena, &req, &pool);
    let failed = |why: Stop| ended("the first rows", why);
    // Another `migrate` at the same moment waits here for the end of this one.
    if cx.own("INSERT INTO op_first (what) VALUES ('rows') ON CONFLICT DO NOTHING RETURNING id", &[]).await.map_err(failed)?.is_empty() {
        return Ok(None);
    }
    let some: Vec<String> = A::FIRST.iter().map(|t| format!("EXISTS (SELECT FROM {t})")).collect();
    let there: bool = cx.own(&format!("SELECT {}", some.join(" OR ")), &[]).await.map_err(failed)?[0].get(0);
    if !there {
        waiting(&cx, A::first(&cx)).await.map_err(|why| format!("the first rows could not be added, so none of them is there. {why}"))?;
    }
    cx.end(true, WAIT).await.map_err(failed)?;
    Ok(Some(!there))
}
/// Waiting for the database or a page is no work of a loop, as in `guarded`.
async fn waiting<T>(cx: &Ctx<'_>, f: impl Future<Output = T>) -> T {
    let mut f = std::pin::pin!(f);
    std::future::poll_fn(|c| {
        cx.paused();
        f.as_mut().poll(c)
    })
    .await
}
/// An `assert` that is not true. The line says the rest.
pub fn untrue() -> Stop {
    Stop::Internal(String::new())
}
/// How much of a page such a line has.
const SHOWN: usize = 300;
/// The same for one about a page, with what that has instead. `asked` are the names that the
/// `assert` has, and `sought` the texts in it.
pub fn unlike(seen: &Seen, asked: &[&str], sought: &[&str]) -> Stop {
    if seen.status == 0 {
        return Stop::Internal("no page has been opened before this".into());
    }
    let asks = |name: &str| asked.contains(&name);
    let mut all = vec![format!("status {}", seen.status)];
    if asks("leads_to") || !seen.leads_to.is_empty() {
        all.push(format!("leads_to {:?}", seen.leads_to));
    }
    // A page that refuses something says why.
    if asks("text") || seen.status >= 400 && !asks("html") {
        all.push(format!("text {}", around(seen.text, sought)));
    }
    if asks("html") {
        all.push(format!("html {}", around(seen.html, sought)));
    }
    Stop::Internal(format!("the answer has {}", all.join(", ")))
}
/// A long page is cut to the part that is most like one of the texts that it should have.
fn around(page: &str, sought: &[&str]) -> String {
    if page.chars().count() <= SHOWN {
        return format!("{page:?}");
    }
    // The longest beginning of one that is somewhere on the page.
    let begins = |t: &&str| t.char_indices().map(|(n, c)| n + c.len_utf8()).take(SHOWN).filter_map(|n| page.find(&t[..n]).map(|at| (n, at))).last();
    let at = sought.iter().filter_map(begins).filter(|f| f.0 > 2).max_by_key(|f| f.0).map_or(0, |f| f.1);
    // Some of what is before it too.
    let before = page[..at].chars().count().saturating_sub(SHOWN / 3);
    let part: String = page.chars().skip(before).take(SHOWN).collect();
    let (open, close) = (if before > 0 { "... " } else { "" }, if before + SHOWN < page.chars().count() { " ..." } else { "" });
    format!("{open}{part:?}{close}")
}
/// A `?` after something that is not there.
pub fn nothing() -> Stop {
    Stop::Internal("there is nothing before the `?`".into())
}
/// This program with what only a test gives it: nothing of a real site, so that a test says
/// the same everywhere.
fn command<A: App>(own: &Path, what: &str, port: u16, database: Option<&(String, String)>) -> Command {
    let mut c = Command::new(own);
    c.arg(what).env_clear().envs(A::MADE_UP.iter().copied());
    // A job would run at some moment, and a test would not always say the same.
    c.envs([("HOST", "127.0.0.1"), ("OP_THREADS", "1"), ("OP_MAIL", "log"), ("OP_JOBS", "0")]).env("PORT", port.to_string()).env("OP_URL", format!("http://127.0.0.1:{port}"));
    if let Some((url, _)) = database {
        c.env("DATABASE_URL", url);
    }
    c.stdin(Stdio::null());
    c
}
/// Which line ended a test, and why.
pub fn ended(at: &str, why: Stop) -> String {
    let why = match why {
        Stop::Internal(why) | Stop::Invalid(why) => why,
        Stop::Refused(_, why) => why.into(),
        Stop::NotFound => "this ends in 404".into(),
        Stop::Conflict => "something here has to be unique, and is taken already".into(),
        Stop::Busy => "the database gives no answer".into(),
        Stop::Forbidden | Stop::SignIn => "nobody is signed in here".into(),
    };
    if why.is_empty() { at.into() } else { format!("{at}: {why}") }
}

impl World {
    pub fn new<A: App>() -> Result<World, String> {
        // Its server would look for them in the empty database, or ask for the address of another.
        let others = A::NEEDS.tables.iter().any(|t| t.theirs);
        #[cfg(feature = "mysql")]
        let others = others || !A::AWAY.is_empty();
        if others {
            return Err("this test opens pages or adds rows, and that needs an empty database with all tables. This program uses tables of another program, which are not in there. Tests of functions work".into());
        }
        // Nobody holds the port that it finds until the server takes it.
        for _ in 0..4 {
            match World::with::<A>() {
                Err(why) if why.contains(TAKEN) => {}
                done => return done,
            }
        }
        World::with::<A>()
    }
    fn with<A: App>() -> Result<World, String> {
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let name = format!("op_test_{}", crate::auth::hex(&crate::auth::random::<16>()));
        // Others on this computer can write there too, so it has to be new, and only ours.
        let log = std::env::temp_dir().join(&name);
        let to = std::fs::OpenOptions::new().create_new(true).append(true).mode(0o600).open(&log).map_err(|e| e.to_string())?;
        let mut database = None;
        if !A::NEEDS.tables.is_empty() {
            let place = std::env::var(PLACE).map_err(|_| format!("this test opens pages, so it needs an empty database. `./oplang test` starts one. Without that, put the address of a Postgres for tests in {PLACE}"))?;
            asks(&place, &format!("CREATE DATABASE {name}")).inspect_err(|_| _ = std::fs::remove_file(&log))?;
            database = Some((within(&place, &name).ok_or_else(|| format!("{PLACE} is not an address of a database"))?, place));
        }
        let own = std::env::current_exe().map_err(|e| e.to_string())?;
        let to_log = |what: &str| -> Result<Command, String> {
            let out = to.try_clone().map_err(|e| e.to_string())?;
            let mut c = command::<A>(&own, what, port, database.as_ref());
            c.stdout(out.try_clone().map_err(|e| e.to_string())?).stderr(out);
            Ok(c)
        };
        let said = || std::fs::read_to_string(&log).unwrap_or_default().trim().to_string();
        let ready = || -> Result<Child, String> {
            // A test starts with an empty database, unless it says `first_rows`.
            if database.is_some() && !to_log("migrate")?.arg("tables").status().map_err(|e| e.to_string())?.success() {
                return Err(said());
            }
            let mut server = to_log("serve")?.spawn().map_err(|e| e.to_string())?;
            let end = Instant::now() + WAIT;
            // Whatever answers there could also be something else.
            while !said().lines().any(|l| l.starts_with("Listening on ")) {
                if server.try_wait().map_err(|e| e.to_string())?.is_some() || Instant::now() > end {
                    let _ = server.kill();
                    let _ = server.wait();
                    return Err(said());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(server)
        };
        match ready() {
            Ok(server) => Ok(World { server, port, all: BTreeMap::new(), database, log, own, made_up: A::MADE_UP }),
            Err(why) => {
                clear(&database, &log);
                Err(format!("the program does not start: {why}"))
            }
        }
    }

    /// What a new site has in its database, put there as on a real server.
    pub fn first_rows<A: App>(&self) -> Result<(), Stop> {
        let done = command::<A>(&self.own, "migrate", self.port, self.database.as_ref()).output().map_err(|e| Stop::Internal(e.to_string()))?;
        if done.status.success() { Ok(()) } else { Err(Stop::Internal(String::from_utf8_lossy(&done.stderr).trim().into())) }
    }
    /// Someone asks for a page, or sends a form.
    pub async fn step<'a>(&mut self, cx: &Ctx<'a>, who: &'static str, method: &str, to: &str, sends: Sends<'_>, signed: Signed) -> Result<Seen<'a>, Stop> {
        // The server only sees rows once they are saved.
        cx.end(true, WAIT).await?;
        let seen = self.ask(cx, who, method, to, sends, signed).map_err(Stop::Internal);
        // That was waiting too, and all in one turn.
        cx.paused();
        seen
    }
    /// Lets a program say something, or end. The jobs that wait run before that, because one of
    /// them can start it, and those that hear of it run after that.
    #[cfg(feature = "programs")]
    async fn play<A: App>(&mut self, cx: &Ctx<'_>, p: &crate::Runs, what: crate::programs::Play<'_>) -> Result<(), Stop> {
        cx.end(true, WAIT).await?;
        let done = async {
            self.due::<A>()?;
            let (url, _) = self.database.as_ref().ok_or("there is no database")?;
            let db = crate::connect(&Database::new(url)?).await?;
            crate::programs::play(&db, p, what).await?;
            self.due::<A>()
        };
        let done = done.await.map_err(Stop::Internal);
        cx.paused();
        done
    }
    #[cfg(feature = "programs")]
    fn due<A: App>(&self) -> Result<(), String> {
        let done = command::<A>(&self.own, "due", self.port, self.database.as_ref()).output().map_err(|e| e.to_string())?;
        let said = String::from_utf8_lossy(&done.stderr);
        // It would run again later, which no test waits for.
        for l in said.lines().filter(|l| l.starts_with("[job]")) {
            say!("      {l}");
        }
        if done.status.success() { Ok(()) } else { Err(format!("its jobs do not run: {}", said.trim())) }
    }
    #[cfg(feature = "programs")]
    pub async fn says<A: App>(&mut self, cx: &Ctx<'_>, p: &crate::Runs, lines: &[&str]) -> Result<(), Stop> {
        self.play::<A>(cx, p, crate::programs::Play::Says(lines)).await
    }
    #[cfg(feature = "programs")]
    pub async fn ends<A: App>(&mut self, cx: &Ctx<'_>, p: &crate::Runs, code: i64, errors: &str, files: &[(&str, &str)]) -> Result<(), Stop> {
        self.play::<A>(cx, p, crate::programs::Play::Ends { code, errors, files }).await
    }
    #[cfg(feature = "programs")]
    pub async fn loses<A: App>(&mut self, cx: &Ctx<'_>, p: &crate::Runs) -> Result<(), Stop> {
        self.play::<A>(cx, p, crate::programs::Play::Lost).await
    }
    fn ask<'a>(&mut self, cx: &Ctx<'a>, who: &'static str, method: &str, to: &str, sends: Sends<'_>, signed: Signed) -> Result<Seen<'a>, String> {
        let to = to.split('#').next().unwrap_or("");
        let own = format!("http://127.0.0.1:{}", self.port);
        let to = to.strip_prefix(&own).unwrap_or(to);
        if !to.starts_with('/') || to.contains(|c: char| c.is_control() || c == ' ') {
            return Err(format!("`{to}` is not an address of this site"));
        }
        let (mut form, mut body) = (crate::Buf::new_in(cx.arena), vec![]);
        let kind: String = match sends {
            Sends::Form(fields) => {
                for (name, value) in fields {
                    if !form.is_empty() {
                        form.push('&');
                    }
                    crate::value::percent(&mut form, name);
                    form.push('=');
                    crate::value::percent(&mut form, value);
                }
                "application/x-www-form-urlencoded".into()
            }
            Sends::Files(fields, files) => {
                let (all, kind) = form_with(fields, files);
                body = all;
                kind
            }
            Sends::Json(fields) => {
                form.extend(["{", fields, "}"]);
                "application/json".into()
            }
        };
        if body.is_empty() {
            body = form.as_bytes().to_vec();
        }
        let mine = self.all.entry(who).or_default();
        let cookies: Vec<String> = mine.iter().map(|(n, v)| format!("{n}={v}")).collect();
        let mut ask = format!("{method} {to} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept: text/html\r\n", self.port);
        if !cookies.is_empty() {
            ask += &format!("Cookie: {}\r\n", cookies.join("; "));
        }
        if method != "GET" {
            ask += &format!("Content-Type: {kind}\r\nContent-Length: {}\r\n", body.len());
        }
        if let Some((by, key)) = signed {
            let key = self.made_up.iter().find(|s| s.0 == key).ok_or_else(|| format!("{key} has no value in a test"))?.1;
            by.sign(SecretKey(key), &body).iter().for_each(|(name, value)| ask += &format!("{name}: {value}\r\n"));
        }
        let send = |work: &str| {
            let ask = [format!("{ask}{work}\r\n").as_bytes(), &body].concat();
            let mut s = TcpStream::connect(("127.0.0.1", self.port))?;
            s.set_read_timeout(Some(WAIT))?;
            s.write_all(&ask)?;
            let mut out = vec![];
            s.read_to_end(&mut out).map(|_| out)
        };
        let mut answer = send("");
        // In a browser, our script does that work.
        if answer.as_ref().is_ok_and(|a| a.windows(crate::work::NEEDED.len()).any(|w| w == crate::work::NEEDED.as_bytes())) {
            answer = send(&format!("Op-Work: {}\r\n", crate::work::solve(to.split('?').next().unwrap_or(""))));
        }
        let answer = answer.map_err(|e: std::io::Error| format!("{method} {to}: no answer: {e}"))?;
        let at = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| format!("{method} {to}: no answer"))?;
        let head = String::from_utf8_lossy(&answer[..at]).into_owned();
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let (mut leads_to, mut page) = ("", false);
        for (name, value) in head.lines().skip(1).filter_map(|l| l.split_once(": ")) {
            match name.to_ascii_lowercase().as_str() {
                "location" => leads_to = cx.arena.alloc_str(value),
                "content-type" => page = value.starts_with("text/html"),
                "set-cookie" => {
                    let (cookie, more) = value.split_once(';').unwrap_or((value, ""));
                    let Some((n, v)) = cookie.split_once('=') else { continue };
                    // One without a value is still there, as in a browser.
                    if more.to_ascii_lowercase().replace(' ', "").split(';').any(|m| m == "max-age=0") {
                        mine.remove(n);
                    } else {
                        mine.insert(n.into(), v.into());
                    }
                }
                _ => {}
            }
        }
        if status == 500 {
            let log = std::fs::read_to_string(&self.log).unwrap_or_default();
            if let Some(why) = log.lines().rev().find(|l| l.starts_with("[error]")) {
                say!("      {why}");
            }
        }
        let html = &*cx.arena.alloc_str(&String::from_utf8_lossy(&answer[at + 4..]));
        let text = if page { cx.arena.alloc_str(&readable(html)) } else { html };
        Ok(Seen { status, text, html, leads_to })
    }
}
impl Drop for World {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        clear(&self.database, &self.log);
    }
}
fn clear(database: &Option<(String, String)>, log: &PathBuf) {
    if let Some((url, place)) = database {
        let name = url.rsplit('/').next().and_then(|n| n.split('?').next()).unwrap_or_default();
        if name.starts_with("op_test_") {
            let _ = asks(place, &format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
        }
    }
    let _ = std::fs::remove_file(log);
}

/// What someone reads on a page: without the elements, and with one space where there
/// are some.
fn readable(html: &str) -> String {
    let (mut out, mut rest) = (String::new(), html);
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // What is in a script is for the browser.
        let end = if rest.starts_with("<script") { rest.find("</script>").map(|n| n + 8) } else { rest.find('>') };
        let Some(end) = end else { break };
        // Only elements that stand in the middle of a line leave words together.
        let name = rest[1..].trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
        if !["a", "abbr", "b", "code", "em", "i", "mark", "q", "s", "small", "span", "strong", "sub", "sup", "time", "u", "wbr"].contains(&name) {
            out.push(' ');
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    let out = out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&nbsp;", " ").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loop that adds rows waits most of the time, and that is no reason to stop it.
    #[test]
    fn waiting_is_no_work() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        crate::testing(|cx| {
            rt.block_on(waiting(cx, async {
                cx.tick();
                tokio::time::sleep(crate::LOOP_TIME + Duration::from_millis(100)).await;
                cx.tick();
            }));
        });
    }
    /// Neither is a page that takes long.
    #[test]
    fn a_slow_page_is_no_work() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let site = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = site.local_addr().unwrap().port();
        let slow = std::thread::spawn(move || {
            let mut one = site.accept().unwrap().0;
            let _ = one.read(&mut [0; 4096]);
            std::thread::sleep(crate::LOOP_TIME + Duration::from_millis(100));
            one.write_all(b"HTTP/1.1 200 OK\r\n\r\nslow").unwrap();
        });
        let log = std::env::temp_dir().join(format!("op_slow_{port}"));
        let mut w = World { server: Command::new("true").spawn().unwrap(), port, all: BTreeMap::new(), database: None, log, own: PathBuf::new(), made_up: &[] };
        crate::testing(|cx| {
            rt.block_on(waiting(cx, async {
                cx.tick();
                let seen = w.step(cx, "ann", "GET", "/", Sends::Form(&[]), None).await.unwrap_or_else(|why| panic!("{}", ended("", why)));
                assert_eq!((seen.status, seen.text), (200, "slow"));
                cx.tick();
            }));
        });
        slow.join().unwrap();
    }
    /// Every way in which a line can end a test says something.
    #[test]
    fn why_a_test_ended() {
        assert_eq!(ended("a.opl:1: x", untrue()), "a.opl:1: x");
        for why in [nothing(), Stop::NotFound, Stop::Conflict, Stop::Busy, Stop::SignIn, Stop::Forbidden, Stop::Invalid("too long".into())] {
            let said = ended("a.opl:1: x", why);
            assert!(said.strip_prefix("a.opl:1: x: ").is_some_and(|w| w.len() > 5), "{said}");
        }
    }
    /// An `assert` about a page says what that has instead.
    #[test]
    fn what_the_page_has_instead() {
        let long = format!("{}Total: 12 in all{}", "a ".repeat(400), " z".repeat(400));
        let say = |seen: Seen, asked: &[&str], sought: &[&str]| ended("x", unlike(&seen, asked, sought));
        let seen = |status, text, leads_to| Seen { status, text, html: "<p>", leads_to };
        assert_eq!(say(seen(200, "1 \"shop\"", ""), &["text"], &["2 shops"]), r#"x: the answer has status 200, text "1 \"shop\"""#);
        assert_eq!(say(seen(303, "", "/login"), &["status"], &[]), r#"x: the answer has status 303, leads_to "/login""#);
        assert_eq!(say(seen(400, "Too long", ""), &["status"], &[]), r#"x: the answer has status 400, text "Too long""#);
        assert_eq!(say(seen(404, "Nothing", ""), &["html", "leads_to"], &[]), r#"x: the answer has status 404, leads_to "", html "<p>""#);
        assert_eq!(say(seen(0, "", ""), &["text"], &[]), "x: no page has been opened before this");
        let near = around(&long, &["zz", "Total: 13"]);
        assert!(near.contains("Total: 12 in all") && near.starts_with("... \"a ") && near.ends_with("z\" ...") && near.chars().count() < SHOWN + 20, "{near}");
        // Without anything like it, the beginning. Letters of several bytes stay whole.
        assert!(around(&long, &["q", ""]).starts_with("\"a a"));
        assert!(around(&"é".repeat(400), &["éa"]).starts_with("\"é"));
    }
    #[test]
    fn what_a_person_reads() {
        let page = "<title>A &amp; B</title><script type=\"module\">if (a < b) x()</script><h1>Hello, <b>Ann</b>!</h1><p>1 &lt; 2</p>\n <p>&amp;lt;</p>";
        assert_eq!(readable(page), "A & B Hello, Ann! 1 < 2 &lt;");
    }

    #[test]
    fn another_database() {
        for (from, to) in [("postgres://a:b@c:1/d?sslmode=disable", "postgres://a:b@c:1/x?sslmode=disable"), ("postgres://c", "postgres://c/x"), ("postgresql://c/d", "postgresql://c/x")] {
            assert_eq!(within(from, "x").as_deref(), Some(to));
        }
    }
}
