//! Programs of the server that jobs start. A run waits as a row, saved together with
//! what the job did. The server that visitors ask never starts one: `app work` does,
//! which is a process of its own. What a program says and how it ends become jobs, each
//! saved together with the row, so nothing is told twice or gets lost on the way.
//!
//! Between that worker and each program is a small process, `hold`: this program again,
//! with only the environment that the program may have. It adopts all that the program
//! leaves behind, and it ends all of it when it is told to, or when the worker is gone.
use crate::schema::{OURS, PLAIN};
use crate::server::{App, STOP_TIME};
use crate::tls::Database;
use crate::{Bad, Column, Ctx, Json, Query, SecretKey, Stop, Table};
use rustix::process::{kill_process_group, set_child_subreaper, wait, Pid, Signal, WaitOptions};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinSet;
use tokio::time::{sleep, sleep_until, timeout};
use tokio_postgres::Client;

const LIST: Column = Column { sql: "text[]", ..PLAIN };
const TIME: Column = Column { sql: "timestamp with time zone", null: true, ..PLAIN };
/// Runs that wait for a worker, or that one is busy with. A row is taken once and never
/// again, and goes when the run is over, so nobody can write for a run that has ended.
pub const PROGRAMS_TABLE: Table = Table {
    name: "op_program",
    columns: &[
        Column { name: "name", ..PLAIN },
        // The id of the row that the run is about, as JSON.
        Column { name: "whose", ..PLAIN },
        Column { name: "args", ..LIST },
        // The job that hears it, and what its values are called.
        Column { name: "heard", ..LIST },
        Column { name: "ended", ..LIST },
        // Whom it counts for, as in `op_job`.
        Column { name: "starter", null: true, ..PLAIN },
        Column { name: "since", sql: "timestamp with time zone", default: Some("now()"), ..PLAIN },
        Column { name: "taken", ..TIME },
        // The last sign of life of the worker that has it.
        Column { name: "seen", ..TIME },
        Column { name: "stop", sql: "boolean", default: Some("false"), ..PLAIN },
        Column { name: "parts", sql: "bigint", default: Some("0"), ..PLAIN },
    ],
    indexes: &["(\"starter\")"],
    uniques: &["\"name\", \"whose\""],
    ..OURS
};

/// Whoever has the fewest that run comes first. Those are counted once, and not again for
/// each one that waits.
const TAKE: &str = "WITH busy AS (SELECT starter, count(*) AS n FROM op_program WHERE taken IS NOT NULL GROUP BY starter) \
     UPDATE op_program SET taken = now(), seen = now() WHERE id = (\
     SELECT p.id FROM op_program p LEFT JOIN busy ON busy.starter IS NOT DISTINCT FROM p.starter \
     WHERE p.taken IS NULL AND p.name = ANY($1) AND (p.starter IS NULL OR p.starter <> ALL($2)) \
     ORDER BY coalesce(busy.n, 0), p.id LIMIT 1 FOR UPDATE OF p SKIP LOCKED) RETURNING id, name, args, starter";
const LOOK: &str = "SELECT id, stop FROM op_program WHERE id = ANY($1)";
const SIGN: &str = "UPDATE op_program SET seen = now() WHERE id = ANY($1) RETURNING id, stop";
/// Saves the next part of what came out. When this is asked again because nobody knows
/// whether it went well, it does nothing the second time.
const SAVE: &str = "WITH run AS (UPDATE op_program SET parts = $2 WHERE id = $1 AND parts + 1 = $2 RETURNING heard, whose, starter) \
     INSERT INTO op_job (name, input, starter) \
     SELECT heard[1], jsonb_build_object(heard[2], whose::jsonb, heard[3], $2::bigint, heard[4], to_jsonb($3::text[])), starter FROM run";
macro_rules! end {
    ($which:literal, $how:literal, $code:literal, $errors:literal) => {
        concat!("WITH run AS (DELETE FROM op_program WHERE ", $which, " RETURNING name, ended, whose, starter, parts) INSERT INTO op_job (name, input, starter) \
             SELECT ended[1], jsonb_build_object(ended[2], whose::jsonb, ended[3], jsonb_build_object('how', ", $how, "::text, 'code', ", $code, "::bigint, 'errors', ", $errors, "::text, 'parts', parts)), starter FROM run RETURNING id")
    };
}
const END: &str = end!("id = $1", "$2", "$3", "$4");
const CALL_OFF: &str = end!("name = $1 AND whose = $2 AND taken IS NULL", "'stopped'", "NULL", "''");
/// Of these, the worker is gone. Nobody starts them again: what they did stays done.
const LOST: &str = end!("taken IS NOT NULL AND seen < now() - interval '60 seconds'", "'lost'", "NULL", "''");
/// The app has no such program any more, so no worker takes these. Not at once, because
/// while an app is updated, a newer version of it can have programs that this one does not know.
const UNKNOWN: &str = end!("taken IS NULL AND name <> ALL($1) AND since < now() - interval '1 day'", "'none'", "NULL", "'The app has no program ' || name || ' any more'");
/// Whether something of a program can come at any moment, or as soon as a worker starts. Of one
/// that was taken, the first is so until its row is gone: when its worker is gone, someone
/// still says that it is lost.
const BUSY: &str = "SELECT EXISTS (SELECT FROM op_program WHERE taken IS NOT NULL OR since > now() - interval '60 seconds'), EXISTS (SELECT FROM op_program)";

/// How often the worker looks for new runs, and for those that someone wants to stop.
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// How often it gives a sign of life. After `ALONE` without one that arrived, it ends its
/// programs, and after a minute others say that they are lost.
const SIGN_AGAIN: Duration = Duration::from_secs(5);
const ALONE: Duration = Duration::from_secs(40);
const LOST_AGAIN: Duration = Duration::from_secs(20);
/// How long it only takes programs that wait, before it looks after those that run again.
const TAKING: Duration = Duration::from_secs(1);
/// How long a program gets to end by itself, and how long until nobody waits any more.
const POLITE: Duration = Duration::from_secs(5);
const SWEEP: Duration = Duration::from_secs(5);
const AT_LAST: Duration = Duration::from_secs(20);
/// When a program ends because the whole service does, `hold` hears of that so soon.
const AS_WELL: Duration = Duration::from_millis(50);
/// What came out waits this long for more.
const GATHER: Duration = Duration::from_millis(200);
/// The longest line, and the most in one part. A longer line becomes more of them.
const LONGEST: usize = 16_000;
const PART_LINES: usize = 200;
const PART_BYTES: usize = 64_000;
/// The most that one run may say in all, and how much of its errors is kept. Many short lines
/// are little to read, but a lot of jobs.
const MOST: usize = 10_000_000;
const MOST_LINES: usize = 200_000;
const ERRORS: usize = 4_000;

/// A program that the app declares. Where it is and what it gets are settled before the
/// first job starts it.
pub struct Runs {
    pub(crate) name: &'static str,
    most: Duration,
    silent: Duration,
    how: OnceLock<How>,
}
struct How {
    path: String,
    env: Vec<(&'static str, String)>,
    /// The keys among that, longest first, and what is written in place of each.
    keys: Vec<(String, String)>,
}
impl Runs {
    pub const fn new(name: &'static str, most: u64, silent: u64) -> Self {
        Runs { name, most: Duration::from_secs(most), silent: Duration::from_secs(silent), how: OnceLock::new() }
    }
    pub fn ready(&self, path: &str, env: Vec<(&'static str, String)>, keys: Vec<(&'static str, SecretKey)>) -> Result<(), String> {
        if !path.starts_with('/') {
            return Err(format!("the program {}: its path has to be a whole one, from the first `/`", self.name));
        }
        let mut keys: Vec<_> = keys.into_iter().filter(|k| !k.1.0.is_empty()).map(|(name, k)| (k.0.to_string(), format!("[{name}]"))).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.0.len()));
        let _ = self.how.set(How { path: path.into(), env, keys });
        Ok(())
    }
}

/// How a run ended.
#[derive(Clone, Copy)]
pub struct Ended<'a> {
    how: &'a str,
    code: Option<i64>,
    errors: &'a str,
    parts: i64,
}
impl<'a> Ended<'a> {
    pub fn read(j: &mut Json<'a>) -> Result<Self, Bad> {
        let (mut how, mut code, mut errors, mut parts) = (None, None, None, None);
        j.object(|j, n| match n {
            "how" => j.member(&mut how, "how", Json::text),
            "code" => j.member(&mut code, "code", Json::int),
            "errors" => j.member(&mut errors, "errors", Json::text),
            "parts" => j.member(&mut parts, "parts", Json::int),
            _ => j.skip(),
        })?;
        Ok(Ended { how: crate::given("how", how)?, code: code.flatten(), errors: crate::given("errors", errors)?, parts: crate::given("parts", parts)? })
    }
    pub fn ok(self) -> bool {
        self.how == "status" && self.code == Some(0)
    }
    pub fn stopped(self) -> bool {
        self.how == "stopped"
    }
    pub fn lost(self) -> bool {
        self.how == "lost"
    }
    pub fn code(self) -> Option<i64> {
        self.code.filter(|_| self.how == "status")
    }
    pub fn errors(self) -> &'a str {
        self.errors
    }
    pub fn parts(self) -> i64 {
        self.parts
    }
    pub fn why(self) -> &'static str {
        match (self.how, self.code) {
            ("status", Some(0)) => "it ended well",
            ("status", _) => "it ended with an error",
            ("signal", _) => "something ended it by force",
            ("stopped", _) => "it was stopped",
            ("slow", _) => "it took too long",
            ("silent", _) => "it said nothing for too long",
            ("much", _) => "it said too much",
            ("none", _) => "it could not be started",
            _ => "the server that it ran on stopped",
        }
    }
}

impl<'a> Ctx<'a> {
    /// Lets a worker start one, if this job ends well.
    pub async fn start_program(&self, add: &Query, name: &str, whose: &str, args: &[String], heard: &[&str], ended: &[&str]) -> Result<(), Stop> {
        let free = self.signed.get() || self.chosen.get();
        if self.exec(add, &[&name, &whose, &args, &heard, &ended, &(!free).then(|| self.sender())]).await? == 0 {
            return Err(Stop::Invalid(format!("{name} still runs for {whose}, or 100 that the same person has started are not done yet")));
        }
        Ok(())
    }
    pub async fn stop_program(&self, name: &str, whose: &str) -> Result<(), Stop> {
        // One that waits is over at once. If a worker takes it just now, the first of these
        // waits for that and finds nothing, and the second one sees that it runs.
        if self.own(CALL_OFF, &[&name, &whose]).await?.is_empty() {
            self.own("UPDATE op_program SET stop = true WHERE name = $1 AND whose = $2", &[&name, &whose]).await?;
        }
        Ok(())
    }
}

/// Keeps other processes of the same user from reading what is in the environment of this
/// one, like the address of the database and the keys of the app.
pub(crate) fn hide() {
    use rustix::process::{set_dumpable_behavior, DumpableBehavior};
    if let Err(e) = set_dumpable_behavior(DumpableBehavior::NotDumpable) {
        log!("[note] The programs that this app starts could read its keys: {e}.");
    }
}
/// Says of runs whose worker is gone that they are over, and of those that no worker takes.
pub(crate) async fn lost(db: &Client, names: &[&str]) -> Result<(), tokio_postgres::Error> {
    match db.execute(LOST, &[]).await? {
        0 => {}
        n => log!("[note] {n} programs are lost, because the worker that ran them has stopped."),
    }
    match db.execute(UNKNOWN, &[&names]).await? {
        0 => {}
        n => log!("[note] {n} programs that waited do not start, because the app does not have them any more."),
    }
    Ok(())
}
/// How long the server can rest until it looks for news of programs, if there can be any.
pub(crate) async fn news(db: &Client) -> Result<Option<Duration>, tokio_postgres::Error> {
    let r = db.query_one(BUSY, &[]).await?;
    Ok(match (r.get(0), r.get(1)) {
        (true, _) => Some(Duration::from_millis(300)),
        (_, true) => Some(Duration::from_secs(1)),
        _ => None,
    })
}

// ---- the worker --------------------------------------------------------------

/// One that this worker has taken.
struct Run {
    id: i64,
    name: String,
    starter: Option<String>,
    /// Someone wants it to stop, or it is no longer ours.
    stop: Cell<bool>,
    gone: Cell<bool>,
    parts: Cell<i64>,
    /// When it last said something, and how much in all.
    last: Cell<Instant>,
    said: Cell<usize>,
    lines: Cell<usize>,
}
impl Run {
    fn too_much(&self) -> bool {
        self.said.get() > MOST || self.lines.get() > MOST_LINES
    }
}
struct Boss {
    at: Database,
    db: Mutex<Option<Rc<Client>>>,
    runs: RefCell<HashMap<i64, Rc<Run>>>,
    stopping: Cell<bool>,
}
impl Boss {
    async fn db(&self) -> Result<Rc<Client>, String> {
        let mut db = self.db.lock().await;
        if let Some(open) = db.as_ref().filter(|c| !c.is_closed()) {
            return Ok(open.clone());
        }
        let new = Rc::new(crate::connect(&self.at).await?);
        *db = Some(new.clone());
        Ok(new)
    }
    /// Asks this until there is an answer, or until the run is not ours any more.
    async fn surely(&self, run: &Run, sql: &str, with: &[&(dyn tokio_postgres::types::ToSql + Sync)]) -> u64 {
        while !run.gone.get() {
            let asked = async { self.db().await?.execute(sql, with).await.map_err(|e| crate::why(&e)) };
            match asked.await {
                Ok(n) => return n,
                Err(why) => {
                    log!("[later] program {} {}: {}", run.name, run.id, why.escape_debug());
                    sleep(Duration::from_secs(1)).await;
                }
            }
        }
        0
    }
    async fn save(&self, run: &Run, lines: &mut Vec<String>) {
        while !lines.is_empty() && !run.gone.get() {
            let (mut n, mut bytes) = (0, 0);
            while n < lines.len().min(PART_LINES) && (n == 0 || bytes + lines[n].len() <= PART_BYTES) {
                bytes += lines[n].len();
                n += 1;
            }
            let part = run.parts.get() + 1;
            // When it changes nothing, that part is there already, or the row is gone. What
            // looks at all of them once in a while says so then.
            self.surely(run, SAVE, &[&run.id, &part, &&lines[..n]]).await;
            run.parts.set(part);
            lines.drain(..n);
        }
        lines.clear();
        run.last.set(Instant::now());
    }
}

/// Starts what jobs ask for, until it is told to stop.
pub(crate) fn work<A: App>(main: tokio::runtime::Runtime, database: Database, places: usize) -> Result<(), String> {
    use tokio::signal::unix::{signal, SignalKind};
    let names: Vec<&str> = A::PROGRAMS.iter().map(|p| p.name).collect();
    for p in A::PROGRAMS {
        if let Some(how) = p.how.get().filter(|h| !Path::new(&h.path).is_file()) {
            log!("[note] There is no program {} on this computer, so each start of {} fails.", how.path, p.name);
        }
    }
    let (stop, stopping) = watch::channel(false);
    say!("Starts {} when a job asks for it, at most {places} at a time", names.join(", "));
    crate::server::started();
    tokio::task::LocalSet::new().block_on(&main, async {
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut told = async || tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} };
        let mut busy = Box::pin(look::<A>(database, names, places, stopping));
        tokio::select! { _ = &mut busy => return Ok(()), _ = told() => {} }
        stop.send_replace(true);
        // Until all of them have ended, or someone insists. Then `hold` sees to that alone.
        tokio::select! { _ = busy => {}, _ = told() => {} }
        Ok(())
    })
}
async fn look<A: App>(at: Database, names: Vec<&str>, places: usize, mut stop: watch::Receiver<bool>) {
    let boss = Rc::new(Boss { at, db: Mutex::default(), runs: RefCell::default(), stopping: Cell::new(false) });
    let mut running = JoinSet::new();
    let (mut signed, mut swept, mut well) = (Instant::now(), None::<Instant>, true);
    while !*stop.borrow() {
        let round = async {
            let trouble = |e: tokio_postgres::Error| crate::why(&e);
            let db = boss.db().await?;
            let mine: Vec<i64> = boss.runs.borrow().keys().copied().collect();
            if !mine.is_empty() {
                let (now, sign) = (Instant::now(), signed.elapsed() >= SIGN_AGAIN);
                let found: HashMap<i64, bool> = db.query(if sign { SIGN } else { LOOK }, &[&mine]).await.map_err(trouble)?.iter().map(|r| (r.get(0), r.get(1))).collect();
                if sign {
                    signed = now;
                }
                // One that has ended since then is not in `runs` any more.
                for (id, run) in boss.runs.borrow().iter().filter(|(id, _)| mine.contains(id)) {
                    match found.get(id) {
                        Some(stop) => run.stop.set(*stop),
                        None => run.gone.set(true),
                    }
                }
            } else {
                signed = Instant::now();
            }
            if swept.is_none_or(|t| t.elapsed() >= LOST_AGAIN) {
                lost(&db, &names).await.map_err(trouble)?;
                swept = Some(Instant::now());
            }
            // Places come free all the time, so with many that wait this could go on for long.
            let since = Instant::now();
            while boss.runs.borrow().len() < places {
                if since.elapsed() >= TAKING {
                    return Ok(true);
                }
                // The last place is for someone else.
                let full: Vec<String> = {
                    let runs = boss.runs.borrow();
                    let of = |who: &String| runs.values().filter(|r| r.starter.as_ref() == Some(who)).count();
                    runs.values().filter_map(|r| r.starter.clone()).filter(|w| places > 1 && of(w) >= places - 1).collect()
                };
                let Some(r) = db.query_opt(TAKE, &[&names, &full]).await.map_err(trouble)? else { break };
                let (name, args): (String, Vec<String>) = (r.get(1), r.get(2));
                let Some(p) = A::PROGRAMS.iter().find(|p| p.name == name) else { continue };
                let run = Rc::new(Run {
                    id: r.get(0), name, starter: r.get(3), stop: Cell::new(false), gone: Cell::new(false), parts: Cell::new(0), last: Cell::new(Instant::now()), said: Cell::new(0), lines: Cell::new(0),
                });
                boss.runs.borrow_mut().insert(run.id, run.clone());
                let boss = boss.clone();
                running.spawn_local(async move {
                    if crate::server::caught(one(&boss, p, &run, &args)).await.is_none() {
                        // Nobody gives a sign of life for it now, so it is lost in a minute.
                        log!("[error] program {} {}: watching it crashed, so it ends.", run.name, run.id);
                    }
                    boss.runs.borrow_mut().remove(&run.id);
                });
            }
            Ok::<bool, String>(false)
        };
        let mut more = false;
        // A database that says nothing must not keep it from seeing that it is alone.
        match timeout(SIGN_AGAIN * 2, round).await.unwrap_or(Err("the database does not answer".into())) {
            Ok(waiting) => (well, more) = (true, waiting),
            Err(why) => {
                if std::mem::take(&mut well) {
                    log!("[later] programs: {}", why.escape_debug());
                }
                if signed.elapsed() > ALONE {
                    boss.runs.borrow().values().for_each(|r| r.gone.set(true));
                }
            }
        }
        while running.try_join_next().is_some() {}
        if !more {
            tokio::select! { biased; _ = stop.wait_for(|s| *s) => {}, _ = sleep(LOOK_AGAIN) => {} }
        }
    }
    boss.stopping.set(true);
    let all = async { while running.join_next().await.is_some() {} };
    if timeout(AT_LAST + STOP_TIME, all).await.is_err() {
        log!("[error] The worker stops before all of its programs have ended.");
    }
}

/// Runs one from its start to its end, and says how it ended.
async fn one(boss: &Boss, p: &Runs, run: &Run, args: &[String]) {
    let Some(how) = p.how.get() else { return };
    log!("[program] {} {} starts", run.name, run.id);
    let mut tail = Tail::default();
    let folder = folder(how);
    let (how, code) = match folder.as_ref().map_err(|e| std::io::Error::other(e.to_string())).and_then(|f| hold_it(how, f, args)) {
        Err(why) => {
            tail.push(format!("{}: {why}", how.path).as_bytes());
            ("none", None)
        }
        Ok((mut child, mut line, out, err)) => {
            // Kept out here, because nobody may wait for the end of it.
            let (why, said, start) = (Cell::new(None::<&str>), RefCell::new(vec![]), Instant::now());
            let end_group = || {
                if let Some(group) = word(&text(&said.borrow()), "pid ").and_then(|n| Pid::from_raw(n.parse().ok()?)) {
                    let _ = kill_process_group(group, Signal::KILL);
                }
            };
            let (mut ear, mut mouth) = line.split();
            let end = {
                let hear = async {
                    let mut piece = [0; 256];
                    while let Ok(n @ 1..) = ear.read(&mut piece).await {
                        said.borrow_mut().extend_from_slice(&piece[..n]);
                    }
                    if !over(&text(&said.borrow())) {
                        end_group();
                    }
                };
                let work = async { tokio::join!(listen(boss, run, how, out, err, &mut tail), hear) };
                let limits = async {
                    let reason = loop {
                        sleep(LOOK_AGAIN / 2).await;
                        break match () {
                            _ if run.gone.get() || boss.stopping.get() => "lost",
                            _ if run.stop.get() => "stopped",
                            _ if start.elapsed() > p.most => "slow",
                            _ if run.last.get().elapsed() > p.silent => "silent",
                            _ if run.too_much() => "much",
                            _ => continue,
                        };
                    };
                    why.set(Some(reason));
                    let _ = mouth.write_all(b"s").await;
                    sleep(AT_LAST).await;
                };
                tokio::select! { _ = work => true, _ = limits => false }
            };
            if !end {
                end_group();
            }
            let said = text(&said.take());
            if !end || !over(&said) {
                // Someone has ended `hold` itself, or it cannot end the program.
                log!("[error] program {} {}: it could not be watched to its end, so something of it may still run.", run.name, run.id);
                let _ = child.start_kill();
            }
            let _ = timeout(POLITE, child.wait()).await;
            if said.lines().any(|l| l == "left") {
                log!("[error] program {} {}: something that it started cannot be ended, and still runs.", run.name, run.id);
            }
            match why.get() {
                Some(why) => (why, None),
                // The whole service ends, so nobody knows what the program still had to do.
                None if said.lines().any(|l| l == "told") => ("lost", None),
                // It ended before anyone looked at how much that was.
                None if run.too_much() => ("much", None),
                None => match (word(&said, "code "), word(&said, "signal "), word(&said, "none ")) {
                    (Some(n), ..) => ("status", n.parse::<i64>().ok()),
                    (_, Some(n), _) => ("signal", n.parse().ok()),
                    (.., Some(why)) => {
                        tail.push(format!("{}: {why}", how.path).as_bytes());
                        ("none", None)
                    }
                    _ => ("lost", None),
                },
            }
        }
    };
    // `hold` does that itself, unless someone has ended it by force.
    if let Ok(folder) = folder {
        let _ = tokio::task::spawn_blocking(|| std::fs::remove_dir_all(folder)).await;
    }
    let errors = tail.text(&p.how.get().unwrap().keys);
    boss.surely(run, END, &[&run.id, &how, &code, &errors]).await;
    let shown = code.map_or(String::new(), |c| format!(" {c}"));
    log!("[program] {} {} is over: {how}{shown}", run.name, run.id);
}
/// What comes after `w` in what `hold` said.
fn word<'s>(said: &'s str, w: &str) -> Option<&'s str> {
    said.lines().find_map(|l| l.strip_prefix(w))
}
/// Whether it said how the program ended.
fn over(said: &str) -> bool {
    ["code ", "signal ", "none "].iter().any(|w| word(said, w).is_some())
}

type Held = (tokio::process::Child, tokio::net::UnixStream, tokio::process::ChildStdout, tokio::process::ChildStderr);
/// Starts `hold` with the program in it, and gives the line to it and what comes out.
fn hold_it(how: &How, folder: &Path, args: &[String]) -> std::io::Result<Held> {
    let (ours, theirs) = UnixStream::pair()?;
    ours.set_nonblocking(true)?;
    let mut c = Command::new("/proc/self/exe");
    c.arg("hold").arg(folder).arg(&how.path).args(args).env_clear().envs(how.env.iter().map(|(n, v)| (n, v)));
    // In a group of its own, or Ctrl+C would end it before it can end the program.
    c.current_dir("/").stdin(OwnedFd::from(theirs)).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut child = tokio::process::Command::from(c).spawn()?;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else { return Err(std::io::Error::other("nothing to listen to")) };
    Ok((child, tokio::net::UnixStream::from_std(ours)?, out, err))
}

/// Saves what comes out, until nobody can write there any more.
async fn listen(boss: &Boss, run: &Run, how: &How, mut out: impl AsyncRead + Unpin, mut err: impl AsyncRead + Unpin, tail: &mut Tail) {
    let (mut a, mut b) = (vec![0; 32 << 10], vec![0; 4 << 10]);
    let (mut lines, mut ready, mut open) = (Lines::new(&how.keys), vec![], (true, true));
    let mut due = tokio::time::Instant::now();
    let heard = |bytes: &[u8]| {
        run.last.set(Instant::now());
        run.said.set(run.said.get() + bytes.len());
        !run.too_much()
    };
    while open.0 || open.1 {
        tokio::select! {
            r = out.read(&mut a), if open.0 => match r {
                Ok(n) if n > 0 => {
                    run.lines.set(run.lines.get() + memchr::memchr_iter(b'\n', &a[..n]).count());
                    if heard(&a[..n]) {
                        if ready.is_empty() {
                            due = tokio::time::Instant::now() + GATHER;
                        }
                        lines.push(&a[..n], &mut ready);
                    }
                }
                _ => open.0 = false,
            },
            r = err.read(&mut b), if open.1 => match r {
                Ok(n) if n > 0 => if heard(&b[..n]) { tail.push(&b[..n]) },
                _ => open.1 = false,
            },
            _ = sleep_until(due), if !ready.is_empty() => boss.save(run, &mut ready).await,
        }
        if ready.len() >= PART_LINES || ready.iter().map(String::len).sum::<usize>() >= PART_BYTES {
            boss.save(run, &mut ready).await;
        }
    }
    lines.last(&mut ready);
    boss.save(run, &mut ready).await;
}

/// Puts something else where a key is.
fn without(mut text: Vec<u8>, keys: &[(String, String)]) -> Vec<u8> {
    for (key, name) in keys {
        if memchr::memmem::find(&text, key.as_bytes()).is_none() {
            continue;
        }
        let (mut out, mut from) = (Vec::with_capacity(text.len()), 0);
        for at in memchr::memmem::find_iter(&text, key.as_bytes()) {
            out.extend_from_slice(&text[from..at]);
            out.extend_from_slice(name.as_bytes());
            from = at + key.len();
        }
        out.extend_from_slice(&text[from..]);
        text = out;
    }
    text
}
/// The database takes no zeros in a text.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "\u{fffd}")
}
/// The most of `bytes` that fits, without half a letter at the end.
fn cut(bytes: &[u8], most: usize) -> usize {
    if bytes.len() <= most {
        return bytes.len();
    }
    (most - 3..=most).rev().find(|i| bytes[*i] & 0xc0 != 0x80).unwrap_or(most)
}
/// Makes lines of what comes in.
struct Lines<'k> {
    keys: &'k [(String, String)],
    rest: Vec<u8>,
}
impl<'k> Lines<'k> {
    fn new(keys: &'k [(String, String)]) -> Self {
        Lines { keys, rest: vec![] }
    }
    fn push(&mut self, bytes: &[u8], to: &mut Vec<String>) {
        let mut from = 0;
        for end in memchr::memchr_iter(b'\n', bytes) {
            self.rest.extend_from_slice(&bytes[from..end]);
            from = end + 1;
            self.line(to);
        }
        self.rest.extend_from_slice(&bytes[from..]);
        // A program can say a lot without ending the line. A key can still be coming in at
        // the end, so that much more has to be there before the start of it goes out.
        let more = self.keys.first().map_or(0, |k| k.0.len());
        if self.rest.len() > LONGEST + more {
            self.rest = without(std::mem::take(&mut self.rest), self.keys);
            while self.rest.len() > LONGEST + more {
                let n = cut(&self.rest, LONGEST);
                to.push(text(&self.rest[..n]));
                self.rest.drain(..n);
            }
        }
    }
    fn line(&mut self, to: &mut Vec<String>) {
        let line = without(std::mem::take(&mut self.rest), self.keys);
        let mut line = line.strip_suffix(b"\r").unwrap_or(&line);
        loop {
            let n = cut(line, LONGEST);
            to.push(text(&line[..n]));
            line = &line[n..];
            if line.is_empty() {
                break;
            }
        }
    }
    /// A last line can do without its end.
    fn last(&mut self, to: &mut Vec<String>) {
        if !self.rest.is_empty() {
            self.line(to);
        }
    }
}
/// The end of what a program says about its mistakes.
#[derive(Default)]
struct Tail {
    end: Vec<u8>,
    more: bool,
}
impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.end.extend_from_slice(bytes);
        // Enough for the longest key too, see `text`.
        const KEPT: usize = 64 << 10;
        if self.end.len() > 2 * KEPT {
            self.end.drain(..self.end.len() - KEPT);
            self.more = true;
        }
    }
    fn text(&self, keys: &[(String, String)]) -> String {
        // The first half of a key can be gone, and then nothing knows the rest of it.
        let half = if self.more { keys.first().map_or(0, |k| k.0.len()).min(self.end.len()) } else { 0 };
        let all = text(&without(self.end[half..].to_vec(), keys));
        let all = all.trim_end();
        match all.char_indices().rev().nth(ERRORS - 1) {
            Some((at, _)) => all[at..].into(),
            None => all.into(),
        }
    }
}

// ---- the process around each program -----------------------------------------

enum News {
    Stop,
    /// Someone told this process itself to end, as systemd does with all of a service at once.
    Told,
    /// It has ended, with what there is to say about that.
    Over(String),
    /// Nothing that it started is there any more.
    Alone,
}
/// Runs one program, and ends all that it started. Its own input is the line to the worker.
pub(crate) fn hold() -> Result<(), String> {
    let mut args = std::env::args_os().skip(2);
    let (Some(folder), Some(path), line) = (args.next(), args.next(), std::io::stdin().as_fd().try_clone_to_owned()) else { return Err("only `work` starts this".into()) };
    let mut line = UnixStream::from(line.map_err(|e| e.to_string())?);
    line.peer_addr().map_err(|_| "only `work` starts this")?;
    // What loses its parent in here comes to this process, wherever it went.
    set_child_subreaper(Some(rustix::process::getpid())).map_err(|e| e.to_string())?;
    // Before there is a program, because this has to last longer than that.
    let (tell, news) = mpsc::channel();
    told(tell.clone())?;
    // One that is there already is not ours, so this fails, and nothing of it is removed.
    std::fs::DirBuilder::new().mode(0o700).create(&folder).map_err(|e| e.to_string())?;
    let started = Command::new(&path).args(args).stdin(Stdio::null()).current_dir(&folder).process_group(0).spawn();
    let said = match started {
        Err(e) => format!("none {e}"),
        Ok(child) => watch_over(child.id(), &line, tell, &news),
    };
    let _ = std::fs::remove_dir_all(&folder);
    let _ = writeln!(line, "{said}");
    Ok(())
}
/// Without this, the end of the service would end this process at once, and nobody would let
/// the program end by itself, or take away its folder.
fn told(tell: mpsc::Sender<News>) -> Result<(), String> {
    use tokio::signal::unix::{signal, SignalKind};
    let main = crate::server::one_thread()?;
    let on = |kind| {
        let _in = main.enter();
        signal(kind).map_err(|e| e.to_string())
    };
    let (mut a, mut b, mut c) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?, on(SignalKind::hangup())?);
    std::thread::spawn(move || main.block_on(async {
        loop {
            tokio::select! { _ = a.recv() => {}, _ = b.recv() => {}, _ = c.recv() => {} }
            let _ = tell.send(News::Told);
        }
    }));
    Ok(())
}
/// Where one run gets a folder that nobody else can look into. `hold` makes it.
fn folder(how: &How) -> std::io::Result<PathBuf> {
    let mut name = [0; 12];
    getrandom::fill(&mut name).map_err(|e| std::io::Error::other(e.to_string()))?;
    // Only a whole path is the same place for `hold`, which runs in another folder than this.
    let place = how.env.iter().find(|(n, _)| *n == "TMPDIR").map(|(_, to)| to.as_str()).filter(|to| to.starts_with('/')).unwrap_or("/tmp");
    Ok(Path::new(place).join(format!("op-{}", name.iter().map(|b| format!("{b:02x}")).collect::<String>())))
}
fn watch_over(id: u32, line: &UnixStream, tell: mpsc::Sender<News>, news: &mpsc::Receiver<News>) -> String {
    let Some(pid) = i32::try_from(id).ok().and_then(Pid::from_raw) else { return "none it has no number".into() };
    let mut line = line;
    let _ = writeln!(line, "pid {id}");
    let stop = tell.clone();
    if let Ok(mut line) = line.try_clone() {
        std::thread::spawn(move || {
            // Anything means stop, also that the worker is not there any more.
            let _ = line.read(&mut [0]);
            let _ = stop.send(News::Stop);
        });
    }
    std::thread::spawn(move || loop {
        match wait(WaitOptions::empty()) {
            Ok(Some((who, how))) if who == pid => {
                let said = match (how.exit_status(), how.terminating_signal()) {
                    (Some(n), _) => format!("code {n}"),
                    (_, n) => format!("signal {}", n.unwrap_or(0)),
                };
                let _ = tell.send(News::Over(said));
            }
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => {
                let _ = tell.send(News::Alone);
                return;
            }
        }
    });
    let end = |s: Signal| _ = kill_process_group(pid, s);
    let (mut said, mut alone, mut told, mut until) = (None, false, false, None::<Instant>);
    while said.is_none() && !alone {
        let next = match until {
            None => news.recv().ok(),
            Some(t) => news.recv_timeout(t.saturating_duration_since(Instant::now())).ok(),
        };
        match next {
            Some(n @ (News::Stop | News::Told)) => {
                told |= matches!(n, News::Told);
                end(Signal::TERM);
                until = until.or(Some(Instant::now() + POLITE));
            }
            Some(News::Over(s)) => said = Some(s),
            Some(News::Alone) => alone = true,
            None => {
                end(Signal::KILL);
                until = Some(Instant::now() + POLITE);
            }
        }
    }
    // What it left behind has no use any more. Each that ends can leave us others.
    let last = Instant::now() + SWEEP;
    end(Signal::KILL);
    while !alone && Instant::now() < last {
        for p in children() {
            let _ = rustix::process::kill_process(p, Signal::KILL);
        }
        match news.recv_timeout(Duration::from_millis(20)) {
            Ok(News::Alone) => alone = true,
            Ok(News::Told) => told = true,
            _ => {}
        }
    }
    // The end of the service can have reached the program before it reaches this process.
    told |= until.is_none() && matches!(news.recv_timeout(AS_WELL), Ok(News::Told));
    format!("{}{}{}", if alone { "" } else { "left\n" }, if told { "told\n" } else { "" }, said.unwrap_or_else(|| "signal 0".into()))
}
/// Every process that has this one as its parent.
fn children() -> Vec<Pid> {
    let me = std::process::id();
    let parent = |stat: &str| stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse::<u32>().ok();
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let numbers = all.filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
    numbers.filter(|n| std::fs::read_to_string(format!("/proc/{n}/stat")).is_ok_and(|s| parent(&s) == Some(me))).filter_map(Pid::from_raw).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(keys: &[(&str, &str)], pieces: &[&[u8]]) -> Vec<String> {
        let keys: Vec<_> = keys.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let (mut l, mut out) = (Lines::new(&keys), vec![]);
        pieces.iter().for_each(|p| l.push(p, &mut out));
        l.last(&mut out);
        out
    }
    #[test]
    fn a_folder_that_is_the_same_place_for_everyone() {
        for (to, want) in [(None, "/tmp"), (Some("/var/tmp"), "/var/tmp"), (Some(""), "/tmp"), (Some("own"), "/tmp"), (Some("../own"), "/tmp")] {
            let env = to.map(|to| ("TMPDIR", to.to_string())).into_iter().collect();
            let got = folder(&How { path: "/bin/true".into(), env, keys: vec![] }).unwrap();
            assert_eq!(got.parent(), Some(Path::new(want)), "{to:?}");
        }
    }
    #[test]
    fn lines_of_what_comes_in() {
        assert_eq!(all(&[], &[b"a\nb", b"c\r\n\nd"]), ["a", "bc", "", "d"]);
        assert_eq!(all(&[], &[b"a\n"]), ["a"]);
        assert_eq!(all(&[], &[b"\xff\0"]), ["\u{fffd}\u{fffd}"]);
        // A letter that arrives in two halves.
        assert_eq!(all(&[], &["é".as_bytes().split_at(1).0, "é\n".as_bytes().split_at(1).1]), ["é"]);
    }
    #[test]
    fn a_long_line_becomes_more_of_them() {
        let long = "é".repeat(20_000);
        for pieces in [vec![long.as_bytes()], long.as_bytes().chunks(7).collect(), [long.as_bytes(), b"\n"].to_vec()] {
            let got = all(&[], &pieces);
            assert!(got.len() == 3 && got.iter().all(|l| l.len() <= LONGEST) && got.concat() == long);
        }
    }
    #[test]
    fn keys_never_come_out() {
        let keys = [("secret-key-that-is-long", "[APP_A]"), ("secret-key", "[APP_B]")];
        assert_eq!(all(&keys, &[b"x secret-key-that-", b"is-long y secret-key\n"]), ["x [APP_A] y [APP_B]"]);
        // Wherever a long line is cut.
        for before in LONGEST - 30..LONGEST + 30 {
            let line = format!("{}secret-key-that-is-long{}", "x".repeat(before), "y".repeat(100));
            for size in [1000, LONGEST + 7] {
                let got = all(&keys, &line.as_bytes().chunks(size).collect::<Vec<_>>()).concat();
                assert!(!got.contains("secret") && got.contains("[APP_A]"), "{before} {size}");
            }
        }
        let long: Vec<_> = keys.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut t = Tail::default();
        (0..20_000).for_each(|_| t.push(b"secret-key-that-is-long "));
        let said = t.text(&long);
        assert!(said.chars().count() <= ERRORS && !said.contains("key") && said.ends_with("[APP_A]"));
    }
    #[test]
    fn how_one_ended() {
        let arena = crate::Bump::new();
        let read = |s| Json::read(&arena, s, false, Ended::read).ok().unwrap();
        let e = read(r#"{"how": "status", "code": 0, "parts": 3, "errors": ""}"#);
        assert!(e.ok() && !e.stopped() && e.code() == Some(0) && e.parts() == 3);
        let e = read(r#"{"how": "signal", "code": 9, "parts": 0, "errors": "oh"}"#);
        assert!(!e.ok() && e.code().is_none() && e.errors() == "oh" && e.why() == "something ended it by force");
        assert!(read(r#"{"how": "lost", "code": null, "parts": 0, "errors": ""}"#).lost());
    }
}
