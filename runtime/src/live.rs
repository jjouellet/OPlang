//! Pages with parts that change by themselves. A browser keeps a connection open at the
//! address of the page, so its access rule has let it in. All that ever comes over it is
//! that something changed. Then the browser asks for the page again, like anyone else.
//! The answers that `kept.rs` keeps go by the same counts.
use crate::limits::{Place, Places};
use crate::tls::Database;
use bytes::{Bytes, BytesMut};
use std::collections::BTreeSet;
use std::future::{poll_fn, Future};
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::{Relaxed, SeqCst}};
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::task::{ready, Context, Poll};
use std::time::Duration;
use tokio::sync::{watch, Notify};
use tokio::time::{sleep, timeout, timeout_at, Instant};
use tokio_postgres::types::{IsNull, ToSql, Type};
use tokio_postgres::AsyncMessage;

/// The script for those pages, and its fingerprint. The policy of a page allows
/// nothing else to run.
pub(crate) const SCRIPT: &str = include_str!("live.js");
#[cfg(test)]
const PRINT: &str = include_str!("live.print");
/// The same for `oplang run`, which starts a new version when the program changes.
const RELOAD: &str = include_str!("reload.js");
const RELOAD_PRINT: &str = include_str!("reload.print");

/// While someone writes the program: what stands for this start of it.
static WRITING: OnceLock<u64> = OnceLock::new();
/// Its pages may then run one more script.
static POLICIES: OnceLock<[&str; 2]> = OnceLock::new();
/// Lets pages show scripts of others that have an address of their own.
pub(crate) fn framing(usual: &'static str, live: &'static str, apart: &str) {
    if !apart.is_empty() {
        let _ = POLICIES.set([usual, live.replacen("frame-src", &format!("frame-src {apart}"), 1).leak()]);
    }
}
/// `oplang run` holds the other end of our input. When that ends, so does this.
pub(crate) fn writing(usual: &'static str, live: &'static str, apart: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let _ = WRITING.set(now);
    let print = format!("'sha256-{}'", RELOAD_PRINT.trim());
    let live = if apart.is_empty() { live.into() } else { live.replacen("frame-src", &format!("frame-src {apart}"), 1) };
    let more = |p: &str| p.replacen("script-src ", &format!("script-src {print} "), 1);
    // One that says it twice only counts the first time.
    let usual = if usual.contains("script-src ") { more(usual) } else { format!("{usual}; script-src {print}") };
    let new = [format!("{usual}; connect-src 'self'"), more(&live)];
    let _ = POLICIES.set(new.map(|p| &*p.leak()));
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        LEFT.notify_one();
    });
}
pub(crate) static LEFT: Notify = Notify::const_new();
/// What browsers may do on a page, or on one with our script.
pub(crate) fn policy(own: &'static str, live: bool) -> &'static str {
    POLICIES.get().map_or(own, |p| p[usize::from(live)])
}
/// The script for that, if it is wanted.
pub(crate) fn reload() -> Option<&'static str> {
    WRITING.get().map(|_| RELOAD)
}

/// A table that a program follows, as the compiler writes it.
pub struct Follow {
    pub name: &'static str,
    pub cols: &'static [&'static str],
    /// The columns that say which rows a query is about, `SLOTS` at most.
    pub keys: &'static [&'static str],
}
/// What a query looks at: some columns of a table, and `ROWS` if it matters which rows
/// there are. With a `key`, only rows that have that value of the query in that column.
pub struct Read {
    pub table: u16,
    pub cols: u64,
    pub key: Option<(u8, u8)>,
}
/// What a query changes: these columns, in rows that have those values in the columns of
/// `keys`. A 0 stands for any value.
pub struct Write {
    pub table: u16,
    pub cols: u64,
    pub keys: Keys,
}
pub struct Keys(pub u8, pub u8, pub u8, pub u8);
impl Write {
    /// Whether it gives back the number of the row that it adds.
    pub(crate) fn gives(&self) -> bool {
        [self.keys.0, self.keys.1, self.keys.2, self.keys.3].contains(&GIVEN)
    }
}
const SLOTS: usize = 4;
const GIVEN: u8 = u8::MAX;
/// What the last two bits of `cols` stand for: `+` and `-`. See `check/news.rs`.
const ROWS: usize = 63;
const GONE: usize = 62;
/// The last bit for columns, which all have that come after that many.
const LAST: usize = 61;
const ALL: u64 = u64::MAX;

/// Stands for a value. Other servers get this too, and one with another version of the
/// program has to come to the same. Two values with the same number only mean that a page
/// asks again without a need.
fn number(p: &dyn ToSql) -> Option<u64> {
    let mut is = BytesMut::new();
    let done = [Type::INT8, Type::TEXT].iter().any(|t| {
        is.clear();
        matches!(p.to_sql_checked(t, &mut is), Ok(IsNull::No))
    });
    let mixed = is.iter().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    done.then_some(mixed ^ (mixed >> 32))
}
/// What a request has looked at.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    table: u16,
    cols: u64,
    key: Option<(u8, u64)>,
}
/// All that a request has looked at, each with how often that had changed before.
#[derive(Default)]
pub(crate) struct Seen(Vec<(Look, u64)>);
/// After so many, a request looks at whole tables. Whoever waits compares all of them.
const LOOKS: usize = 100;
impl Seen {
    /// Before the query.
    pub(crate) fn add(&mut self, reads: &[Read], p: &[&(dyn ToSql + Sync)]) {
        for r in reads {
            let value = |n: u8| p.get(usize::from(n).wrapping_sub(1)).and_then(|p| number(*p));
            let key = r.key.and_then(|(slot, n)| Some((slot, value(n)?)));
            let mut look = Look { table: r.table, cols: r.cols, key };
            if self.0.len() >= LOOKS {
                look = Look { cols: ALL, key: None, ..look };
            }
            // The first time counts.
            if !self.0.iter().any(|s| s.0 == look) {
                let had = count(&look);
                self.0.push((look, had));
            }
        }
    }
    /// Whether nothing of it has changed since.
    pub(crate) fn same(&self) -> bool {
        self.0.iter().all(|(look, had)| count(look) == *had)
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}
/// What a request has changed. Others hear of it once that is saved.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Change {
    table: u16,
    cols: u64,
    keys: [Option<u64>; SLOTS],
}
impl Change {
    pub(crate) fn of(w: &Write, p: &[&(dyn ToSql + Sync)], id: Option<i64>) -> Change {
        let keys = [w.keys.0, w.keys.1, w.keys.2, w.keys.3].map(|n| match n {
            0 => None,
            GIVEN => id.and_then(|id| number(&id)),
            n => p.get(usize::from(n) - 1).and_then(|p| number(*p)),
        });
        Change { table: w.table, cols: w.cols, keys }
    }
    fn whole(table: u16) -> Change {
        Change { table, cols: ALL, keys: [None; SLOTS] }
    }
}
/// A request can change thousands of rows, one by one. Then it is the whole table.
const CHANGES: usize = 200;
pub(crate) fn more(all: &mut Vec<Change>, new: impl Iterator<Item = Change>) {
    for c in new {
        if all.contains(&c) || all.contains(&Change::whole(c.table)) {
            continue;
        }
        if all.len() >= CHANGES {
            all.retain(|a| a.table != c.table);
            all.push(Change::whole(c.table));
        } else {
            all.push(c);
        }
    }
}

/// How often something has changed in a table.
struct Counts {
    /// Each column, whichever rows it was.
    any: [AtomicU64; 64],
    slots: Box<[Slot]>,
}
struct Slot {
    /// Each column, where nobody knows which value those rows have.
    loose: [AtomicU64; 64],
    /// The same for rows with one value. Several share a place.
    near: Box<[AtomicU64]>,
}
const PLACES: usize = 1024;
fn none<const N: usize>() -> [AtomicU64; N] {
    std::array::from_fn(|_| AtomicU64::new(0))
}
fn place(value: u64, bit: usize) -> usize {
    (value.wrapping_add((bit as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)) >> 7) as usize % PLACES
}
fn bits(mut cols: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let bit = cols.trailing_zeros() as usize;
        cols &= cols.wrapping_sub(1);
        (bit < 64).then_some(bit)
    })
}
/// The tables that can change, and how often each has.
static TABLES: OnceLock<(&'static [Follow], Box<[Counts]>)> = OnceLock::new();
/// Goes up when any of them has. `None` once the server stops.
static NEWS: LazyLock<watch::Sender<Option<u64>>> = LazyLock::new(|| watch::channel(Some(0)).0);
static STOPPED: AtomicBool = AtomicBool::new(false);
/// Those that other servers with the same database still have to hear about.
static UNTOLD: Mutex<BTreeSet<Change>> = Mutex::new(BTreeSet::new());
static HERE: Notify = Notify::const_new();
static THERE: Notify = Notify::const_new();
/// So many changes at once are one for whoever waits.
const PAUSE: Duration = Duration::from_millis(50);
/// Proxies end a connection on which nothing happens.
const BEAT: Duration = Duration::from_secs(20);
/// So long after someone came, their browser comes again, and the page says whether they
/// may still see it. Without that, whoever has signed out would hear of changes for ever.
const LIFE: Duration = Duration::from_secs(600);
const AGAIN: Duration = Duration::from_secs(3);
/// A site that nobody looks at keeps no connection to its database.
const UNUSED: Duration = Duration::from_secs(30);
/// The most that Postgres passes on at once is 8,000 bytes.
const MOST: usize = 7_000;
const CHANNEL: &str = "op_live";

/// Stands for this server. A browser that has heard of a change here says so when it asks
/// for the page again. Then it can get the same answer as others, because this server
/// knows of that change.
static ME: LazyLock<u64> = LazyLock::new(|| std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), std::process::id()));
pub(crate) fn is_me(said: &str) -> bool {
    said.len() > 1 && u64::from_str_radix(said, 16) == Ok(*ME)
}

static LINES: Places = LazyLock::new(Default::default);
/// How many of these connections there may be, for all threads together.
static MOST_LINES: AtomicUsize = AtomicUsize::new(0);
/// How many there are.
static OPEN: AtomicUsize = AtomicUsize::new(0);
struct Open;
impl Open {
    fn new() -> Open {
        if OPEN.fetch_add(1, SeqCst) == 0 {
            THERE.notify_one();
        }
        Open
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, SeqCst);
    }
}
/// Whether we hear now what other servers change.
static HEARS: AtomicBool = AtomicBool::new(false);
/// When an answer was last asked for that could be kept, in milliseconds since `FROM`, and
/// 0 for never.
static KEEPING: AtomicU64 = AtomicU64::new(0);
static FROM: LazyLock<Instant> = LazyLock::new(Instant::now);
/// Whether an answer that is kept can be given now. If not, asking starts that.
pub(crate) fn hears() -> bool {
    // Not each time, because all threads would then write to the same place.
    let now = FROM.elapsed().as_millis() as u64 + 1;
    if now > KEEPING.load(Relaxed) + 1000 || KEEPING.load(Relaxed) == 0 {
        KEEPING.store(now, Relaxed);
    }
    let hears = HEARS.load(SeqCst);
    if !hears {
        THERE.notify_one();
    }
    hears
}
/// What another server is being told. If that breaks off, it still has to be.
struct Telling(BTreeSet<Change>);
impl Telling {
    fn all() -> Telling {
        Telling(std::mem::take(&mut *UNTOLD.lock().unwrap_or_else(PoisonError::into_inner)))
    }
    fn told(mut self) {
        self.0.clear();
    }
}
impl Drop for Telling {
    fn drop(&mut self) {
        UNTOLD.lock().unwrap_or_else(PoisonError::into_inner).append(&mut self.0);
    }
}
struct Hearing;
impl Drop for Hearing {
    fn drop(&mut self) {
        HEARS.store(false, SeqCst);
    }
}
/// Whether there is nobody who has to hear of others, and nothing to tell them.
fn unused() -> bool {
    let keeping = KEEPING.load(Relaxed);
    let kept = keeping > 0 && FROM.elapsed().as_millis() as u64 <= keeping + UNUSED.as_millis() as u64;
    !kept && OPEN.load(SeqCst) == 0 && UNTOLD.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
}

pub(crate) fn start(tables: &'static [Follow], lines: usize) {
    MOST_LINES.store(lines, SeqCst);
    let slots = |t: &Follow| t.keys.iter().take(SLOTS).map(|_| Slot { loose: none(), near: (0..PLACES).map(|_| AtomicU64::new(0)).collect() }).collect();
    let _ = TABLES.set((tables, tables.iter().map(|t| Counts { any: none(), slots: slots(t) }).collect()));
}
/// Lets go of all who wait. They come back to the next start of this program.
pub(crate) fn stop() {
    STOPPED.store(true, SeqCst);
    NEWS.send_replace(None);
}
/// How often that has changed. Whoever reads it asks this first, so that they hear of
/// what changes while they do. It only ever goes up, whatever changes in between.
fn count(look: &Look) -> u64 {
    let Some(t) = TABLES.get().and_then(|t| t.1.get(usize::from(look.table))) else { return 0 };
    let sum = |of: &dyn Fn(usize) -> u64| bits(look.cols).fold(0, |all: u64, bit| all.wrapping_add(of(bit)));
    match look.key.and_then(|(slot, value)| Some((t.slots.get(usize::from(slot))?, value))) {
        Some((s, value)) => sum(&|bit| s.loose[bit].load(SeqCst).wrapping_add(s.near[place(value, bit)].load(SeqCst))),
        None => sum(&|bit| t.any[bit].load(SeqCst)),
    }
}
fn note<'c>(all: impl Iterator<Item = &'c Change>) {
    let Some((_, counts)) = TABLES.get() else { return };
    for c in all {
        let Some(t) = counts.get(usize::from(c.table)) else { continue };
        for bit in bits(c.cols) {
            t.any[bit].fetch_add(1, SeqCst);
            for (s, value) in t.slots.iter().zip(&c.keys) {
                match value {
                    Some(value) => &s.near[place(*value, bit)],
                    None => &s.loose[bit],
                }.fetch_add(1, SeqCst);
            }
        }
    }
    HERE.notify_one();
}
/// Once it is saved that this is different.
pub(crate) fn changed(all: &[Change]) {
    if all.is_empty() || TABLES.get().is_none() {
        return;
    }
    note(all.iter());
    let mut untold = UNTOLD.lock().unwrap_or_else(PoisonError::into_inner);
    for c in all {
        // Nobody can hear them now, or not as fast as they come.
        if untold.len() >= CHANGES {
            let tables: BTreeSet<u16> = untold.iter().map(|c| c.table).collect();
            *untold = tables.into_iter().map(Change::whole).collect();
        }
        untold.insert(c.clone());
    }
    drop(untold);
    THERE.notify_one();
}

/// A connection on which a browser hears that its page has changed.
pub(crate) struct Line {
    next: Pin<Box<dyn Future<Output = (Option<Bytes>, Waits)>>>,
    _place: Place,
    _open: Open,
}
struct Waits {
    seen: Vec<(Look, u64)>,
    news: watch::Receiver<Option<u64>>,
    /// When it says something at the latest, and when it ends.
    beat: Instant,
    end: Instant,
}
impl Line {
    /// Says which start of the program this is, and then nothing until that ends.
    pub(crate) fn version(who: IpAddr) -> Option<Line> {
        Line::new(who, Seen::default(), *WRITING.get()?)
    }
    /// For what the page has `seen`. `print` stands for what is in it now. `None` if
    /// there is no place left.
    pub(crate) fn new(who: IpAddr, seen: Seen, print: u64) -> Option<Line> {
        let _place = Place::take(&LINES, who, 1, MOST_LINES.load(SeqCst))?;
        let now = Instant::now();
        let seen = Waits { seen: seen.0, news: NEWS.subscribe(), beat: now + BEAT, end: now + LIFE };
        let first = Bytes::from(format!("id: {:x}\ndata: {print:x}\n\n", *ME));
        Some(Line { next: Box::pin(async move { (Some(first), seen) }), _place, _open: Open::new() })
    }
    pub(crate) fn poll(&mut self, c: &mut Context<'_>) -> Poll<Option<Bytes>> {
        let (said, seen) = ready!(self.next.as_mut().poll(c));
        self.next = Box::pin(wait(seen));
        Poll::Ready(said)
    }
}
async fn wait(mut seen: Waits) -> (Option<Bytes>, Waits) {
    loop {
        // Looks before it waits, so nothing falls in between.
        if STOPPED.load(SeqCst) || Instant::now() >= seen.end {
            return (None, seen);
        }
        seen.news.borrow_and_update();
        let mut new = false;
        for (look, had) in &mut seen.seen {
            let now = count(look);
            new |= std::mem::replace(had, now) != now;
        }
        if new {
            seen.beat = Instant::now() + BEAT;
            return (Some(Bytes::from_static(b"data: \n\n")), seen);
        }
        // Changes elsewhere wake it too, and do not put this off.
        if timeout_at(seen.beat, seen.news.changed()).await.is_err() {
            seen.beat = Instant::now() + BEAT;
            return (Some(Bytes::from_static(b":\n\n")), seen);
        }
    }
}

/// Wakes those who wait here, and passes on what changed to other servers with the
/// same database, and from them. Until the server stops.
pub(crate) async fn work(database: &Database) {
    let here = async {
        loop {
            HERE.notified().await;
            NEWS.send_if_modified(|n| n.as_mut().map(|n| *n += 1).is_some());
            sleep(PAUSE).await;
        }
    };
    let there = async {
        let mut said = false;
        loop {
            while unused() {
                THERE.notified().await;
            }
            let Some(why) = share(database, &mut said).await else { continue };
            if !std::mem::replace(&mut said, true) {
                log!("[later] changes by other servers do not show up in open pages for now, and no answer is kept: {}", why.escape_debug());
            }
            sleep(AGAIN).await;
        }
    };
    tokio::join!(here, there);
}
/// Gives why that ended, or nothing if it was not used any more.
async fn share(database: &Database, said: &mut bool) -> Option<String> {
    let (client, mut connection) = match timeout(Duration::from_secs(10), database.reach()).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return Some(database.trouble(&e)),
        Err(_) => return Some("the database does not answer".into()),
    };
    let me = format!("{}-{:?}", std::process::id(), std::time::SystemTime::now());
    let hear = poll_fn(|c| loop {
        match ready!(connection.poll_message(c)) {
            Some(Ok(AsyncMessage::Notification(n))) if n.channel() == CHANNEL => heard(n.payload(), &me),
            Some(Ok(_)) => {}
            Some(Err(e)) => return Poll::Ready(crate::why(&e)),
            None => return Poll::Ready("the database ended the connection".into()),
        }
    });
    let speak = async {
        client.batch_execute(&format!("LISTEN {CHANNEL}")).await?;
        *said = false;
        // Nobody knows what happened before that.
        let all: Vec<Change> = (0..TABLES.get().map_or(0, |t| t.0.len() as u16)).map(Change::whole).collect();
        note(all.iter());
        HEARS.store(true, SeqCst);
        let _hearing = Hearing;
        loop {
            let all = Telling::all();
            if !all.0.is_empty() {
                client.execute("SELECT pg_notify($1, $2)", &[&CHANNEL, &tell(&all.0, &me).as_str()]).await?;
                all.told();
                sleep(PAUSE).await;
            }
            if timeout(UNUSED, THERE.notified()).await.is_err() && unused() {
                return Ok(());
            }
        }
    };
    tokio::select! {
        why = hear => Some(why),
        done = speak => { let done: Result<(), tokio_postgres::Error> = done; done.err().map(|e| crate::why(&e)) }
    }
}
/// By their names, because the other server can have another version of the program. Those
/// up to 0.4 only know the lines with nothing but a table. What comes after a tab says
/// more about the one that it names: its columns, and the values that say which rows.
fn tell(all: &BTreeSet<Change>, me: &str) -> String {
    let follows = TABLES.get().map_or(&[][..], |t| t.0);
    let (mut names, mut more) = (BTreeSet::new(), String::new());
    for c in all {
        let Some(t) = follows.get(usize::from(c.table)) else { continue };
        names.insert(t.name);
        let cols: Vec<&str> = if c.cols == ALL { vec!["*"] } else {
            bits(c.cols).flat_map(|bit| match bit {
                ROWS => &["+"][..],
                GONE => &["-"][..],
                LAST => t.cols.get(LAST..).unwrap_or_default(),
                n => t.cols.get(n..=n).unwrap_or_default(),
            }).copied().collect()
        };
        let keys: Vec<String> = t.keys.iter().zip(&c.keys).filter_map(|(k, v)| Some(format!("{k}={:x}", (*v)?))).collect();
        more += &format!("\n\t{}\t{}\t{}", t.name, cols.join(","), keys.join(","));
    }
    let names = names.into_iter().collect::<Vec<_>>().join("\n");
    match (me.len() + 1 + names.len(), more.len()) {
        (short, more) if short + more <= MOST => {}
        (short, _) if short <= MOST => more.clear(),
        _ => return format!("{me}\n*"),
    }
    format!("{me}\n{names}{more}")
}
fn heard(said: &str, me: &str) {
    let mut lines = said.split('\n');
    if lines.next() == Some(me) {
        return;
    }
    let follows = TABLES.get().map_or(&[][..], |t| t.0);
    let at = |name: &str| follows.iter().position(|t| t.name == name);
    let (mut names, mut all) = (BTreeSet::new(), vec![]);
    for line in lines {
        let Some(line) = line.strip_prefix('\t') else {
            names.insert(line);
            continue;
        };
        let mut parts = line.split('\t');
        let Some(n) = parts.next().and_then(at) else { continue };
        let (cols, keys) = (parts.next().unwrap_or("*"), parts.next().unwrap_or_default());
        let bit = |name: &str| match name {
            "*" => ALL,
            "+" => 1 << ROWS,
            "-" => 1 << GONE,
            // One that this version does not have, no query here looks at.
            name => follows[n].cols.iter().position(|c| *c == name).map_or(0, |i| 1 << i.min(LAST)),
        };
        let mut c = Change { table: n as u16, cols: cols.split(',').fold(0, |all, name| all | bit(name)), keys: [None; SLOTS] };
        for (name, value) in keys.split(',').filter_map(|k| k.split_once('=')) {
            if let Some(slot) = follows[n].keys.iter().take(SLOTS).position(|k| *k == name) {
                c.keys[slot] = u64::from_str_radix(value, 16).ok();
            }
        }
        all.push(c);
    }
    let known: BTreeSet<u16> = all.iter().map(|c| c.table).collect();
    let whole = follows.iter().enumerate().filter(|(n, t)| names.contains("*") || names.contains(t.name) && !known.contains(&(*n as u16)));
    all.extend(whole.map(|(n, _)| Change::whole(n as u16)));
    note(all.iter());
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::prelude::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn the_fingerprint_of_the_script() {
        let is = BASE64_STANDARD.encode(Sha256::digest(SCRIPT));
        assert_eq!(PRINT.trim(), is, "write this into runtime/src/live.print");
        assert_eq!(RELOAD_PRINT.trim(), BASE64_STANDARD.encode(Sha256::digest(RELOAD)), "write this into runtime/src/reload.print");
        // Inside of a page, this would end it.
        assert!(!SCRIPT.to_ascii_lowercase().contains("</script") && !SCRIPT.contains("<!--") && !SCRIPT.contains('\r'));
    }

    #[test]
    fn who_waits_hears_of_its_own_tables_only() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        rt.block_on(async {
            const COLS: &[&str] = &["note", "text"];
            start(&[Follow { name: "note", cols: COLS, keys: &[] }, Follow { name: "share", cols: COLS, keys: &["id", "note"] }], 4);
            let whole = |table| [Change::whole(table)];
            let changed = |all: &[u16]| changed(&all.iter().map(|n| Change::whole(*n)).collect::<Vec<_>>());
            let tell = |all: &[u16]| tell(&all.iter().map(|n| Change::whole(*n)).collect(), "me");
            let reads = |table, cols, key| [Read { table, cols, key }];
            let all_of = |table| { let mut s = Seen::default(); s.add(&reads(table, ALL, None), &[]); s };
            let who = IpAddr::from([127, 0, 0, 1]);
            let mut line = Line::new(who, all_of(1), 0xab).unwrap();
            let mut next = async || poll_fn(|c| line.poll(c)).await;
            assert_eq!(next().await.unwrap(), format!("id: {:x}\ndata: ab\n\n", *ME));
            changed(&[0]);
            assert_eq!(next().await.unwrap(), ":\n\n");
            changed(&[1]);
            assert_eq!(next().await.unwrap(), "data: \n\n");
            // From this server itself, from another one, and too many to name.
            heard("me\nshare", "me");
            assert_eq!(next().await.unwrap(), ":\n\n");
            for said in ["other\nshare\nnew", "other\n*"] {
                heard(said, "me");
                assert_eq!(next().await.unwrap(), "data: \n\n");
            }
            // What changed while the page was made counts too.
            let mut before = all_of(1);
            changed(&[1]);
            before.add(&reads(1, ALL, None), &[]);
            assert!(before.len() == 1 && !before.same());
            let mut late = Line::new(who, before, 0).unwrap();
            let mut said = async || poll_fn(|c| late.poll(c)).await;
            assert_eq!((said().await.unwrap(), said().await.unwrap()), (format!("id: {:x}\ndata: 0\n\n", *ME).into(), "data: \n\n".into()));
            // Changes elsewhere do not keep it from saying that it is still there, and
            // after a while it ends.
            let (from, mut beats) = (Instant::now(), 0);
            let others = async {
                loop {
                    sleep(Duration::from_secs(7)).await;
                    changed(&[0]);
                    NEWS.send_modify(|n| *n = n.map(|n| n + 1));
                }
            };
            let hears = async {
                while let Some(b) = said().await {
                    assert_eq!(b, ":\n\n");
                    beats += 1;
                }
            };
            tokio::select! { _ = others => {}, _ = hears => {} }
            assert!((29..=30).contains(&beats) && from.elapsed() <= LIFE + BEAT, "{beats} {:?}", from.elapsed());
            assert_eq!(tell(&[0, 1]), "me\nnote\nshare\n\tnote\t*\t\n\tshare\t*\t");
            // What could not be said is said later, with what came meanwhile, and then no more.
            changed(&[1]);
            let broken = Telling::all();
            assert!(broken.0.contains(&whole(1)[0]) && Telling::all().0.is_empty());
            changed(&[0]);
            drop(broken);
            let all = Telling::all();
            assert_eq!(all.0, BTreeSet::from([Change::whole(0), Change::whole(1)]));
            all.told();
            assert!(Telling::all().0.is_empty());
            // Only some columns, and only rows with one value. This is a share of note 7.
            let sees = |cols, key, value: i64| { let mut s = Seen::default(); s.add(&reads(1, cols, key), &[&value]); s };
            let (rows, text) = (1 << ROWS, 1 << 1);
            let all = || [sees(text, None, 0), sees(rows, None, 0), sees(text | rows, Some((1, 1)), 7), sees(text | rows, Some((1, 1)), 8), sees(text, Some((0, 1)), 3)];
            let new = |cols, note, id| Change::of(&Write { table: 1, cols, keys: Keys(if id { GIVEN } else { 0 }, note, 0, 0) }, &[&7i64], Some(3));
            for (change, hear) in [
                (new(rows, 1, true), [false, true, true, false, false]),
                (new(rows, 0, true), [false, true, true, true, false]),
                (new(text, 1, false), [true, false, true, false, true]),
                (new(1, 1, false), [false; 5]),
                (Change::whole(1), [true; 5]),
            ] {
                let said = super::tell(&BTreeSet::from([change.clone()]), "other");
                for from_there in [false, true] {
                    let before = all();
                    if from_there { heard(&said, "me") } else { super::changed(std::slice::from_ref(&change)) }
                    assert_eq!(before.map(|s| !s.same()), hear, "{said}");
                }
            }
            // One with more columns, and with a key that is not known here.
            let before = all();
            heard("other\nshare\n\tshare\tnew\tid=5\n\tshare\ttext\tid=5,color=1", "me");
            assert_eq!(before.map(|s| !s.same()), [true, false, true, true, false]);
            // Too many of them are the whole table, and so are too many looks.
            let mut many = vec![];
            for n in 0..1000i64 {
                more(&mut many, [Change { keys: [number(&n), None, None, None], ..new(text, 0, false) }].into_iter());
            }
            assert_eq!(many, [Change::whole(1)]);
            let mut looks = Seen::default();
            (0..1000i64).for_each(|n| looks.add(&reads(1, text, Some((0, 1))), &[&n]));
            assert!(looks.len() == LOOKS + 1 && looks.same());
            super::changed(&[new(rows, 0, false)]);
            assert!(!looks.same());
            assert!(is_me(&format!("{:x}", *ME)) && !is_me("1") && !is_me(""));
            stop();
            assert_eq!(next().await, None);
        });
    }
}
