//! Pages with parts that change by themselves. A browser keeps a connection open at the
//! address of the page, so its access rule has let it in. All that ever comes over it is
//! that something changed. Then the browser asks for the page again, like anyone else.
//! The answers that `kept.rs` keeps go by the same counts.
use crate::limits::{Place, Places};
use crate::tls::Database;
use bytes::Bytes;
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

/// The tables that can change, and how often each has.
static TABLES: OnceLock<(&'static [&'static str], Box<[AtomicU64]>)> = OnceLock::new();
/// Goes up when any of them has. `None` once the server stops.
static NEWS: LazyLock<watch::Sender<Option<u64>>> = LazyLock::new(|| watch::channel(Some(0)).0);
static STOPPED: AtomicBool = AtomicBool::new(false);
/// Those that other servers with the same database still have to hear about.
static UNTOLD: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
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
struct Telling(BTreeSet<u16>);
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

pub(crate) fn start(tables: &'static [&'static str], lines: usize) {
    MOST_LINES.store(lines, SeqCst);
    let _ = TABLES.set((tables, tables.iter().map(|_| AtomicU64::new(0)).collect()));
}
/// Lets go of all who wait. They come back to the next start of this program.
pub(crate) fn stop() {
    STOPPED.store(true, SeqCst);
    NEWS.send_replace(None);
}
/// How often a table has changed. Whoever reads it asks this first, so that they hear of
/// what changes while they do.
pub(crate) fn count(n: u16) -> u64 {
    TABLES.get().and_then(|t| t.1.get(usize::from(n))).map_or(0, |v| v.load(SeqCst))
}
fn note(all: impl Iterator<Item = u16>) {
    let Some((_, counts)) = TABLES.get() else { return };
    all.filter_map(|n| counts.get(usize::from(n))).for_each(|v| _ = v.fetch_add(1, SeqCst));
    HERE.notify_one();
}
/// Once it is saved that something in these tables is different.
pub(crate) fn changed(all: &[u16]) {
    if all.is_empty() || TABLES.get().is_none() {
        return;
    }
    note(all.iter().copied());
    UNTOLD.lock().unwrap_or_else(PoisonError::into_inner).extend(all);
    THERE.notify_one();
}

/// A connection on which a browser hears that its page has changed.
pub(crate) struct Line {
    next: Pin<Box<dyn Future<Output = (Option<Bytes>, Seen)>>>,
    _place: Place,
    _open: Open,
}
struct Seen {
    tables: Vec<(u16, u64)>,
    news: watch::Receiver<Option<u64>>,
    /// When it says something at the latest, and when it ends.
    beat: Instant,
    end: Instant,
}
impl Line {
    /// Says which start of the program this is, and then nothing until that ends.
    pub(crate) fn version(who: IpAddr) -> Option<Line> {
        Line::new(who, &[], *WRITING.get()?)
    }
    /// For what the page has read, with the `count` of each before that. `print` stands for what is in it now. `None` if
    /// there is no place left.
    pub(crate) fn new(who: IpAddr, tables: &[(u16, u64)], print: u64) -> Option<Line> {
        let _place = Place::take(&LINES, who, 1, MOST_LINES.load(SeqCst))?;
        let mut all = tables.to_vec();
        // The first time counts.
        all.sort_unstable();
        all.dedup_by_key(|t| t.0);
        let now = Instant::now();
        let seen = Seen { tables: all, news: NEWS.subscribe(), beat: now + BEAT, end: now + LIFE };
        let first = Bytes::from(format!("data: {print:x}\n\n"));
        Some(Line { next: Box::pin(async move { (Some(first), seen) }), _place, _open: Open::new() })
    }
    pub(crate) fn poll(&mut self, c: &mut Context<'_>) -> Poll<Option<Bytes>> {
        let (said, seen) = ready!(self.next.as_mut().poll(c));
        self.next = Box::pin(wait(seen));
        Poll::Ready(said)
    }
}
async fn wait(mut seen: Seen) -> (Option<Bytes>, Seen) {
    loop {
        // Looks before it waits, so nothing falls in between.
        if STOPPED.load(SeqCst) || Instant::now() >= seen.end {
            return (None, seen);
        }
        seen.news.borrow_and_update();
        let mut new = false;
        for (n, had) in &mut seen.tables {
            let now = count(*n);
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
        note(0..TABLES.get().map_or(0, |t| t.0.len() as u16));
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
/// By their names, because the other server can have another version of the program.
fn tell(all: &BTreeSet<u16>, me: &str) -> String {
    let names = TABLES.get().map_or(&[][..], |t| t.0);
    let names: Vec<_> = all.iter().filter_map(|n| names.get(usize::from(*n)).copied()).collect();
    let all = format!("{me}\n{}", names.join("\n"));
    if all.len() > MOST { format!("{me}\n*") } else { all }
}
fn heard(said: &str, me: &str) {
    let mut lines = said.split('\n');
    if lines.next() == Some(me) {
        return;
    }
    let names: BTreeSet<&str> = lines.collect();
    let all = TABLES.get().map_or(&[][..], |t| t.0);
    note(all.iter().enumerate().filter(|(_, t)| names.contains("*") || names.contains(*t)).map(|(n, _)| n as u16));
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
            start(&["note", "share"], 4);
            let who = IpAddr::from([127, 0, 0, 1]);
            let mut line = Line::new(who, &[(1, count(1)), (1, count(1))], 0xab).unwrap();
            let mut next = async || poll_fn(|c| line.poll(c)).await;
            assert_eq!(next().await.unwrap(), "data: ab\n\n");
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
            let before = count(1);
            changed(&[1]);
            let mut late = Line::new(who, &[(1, before), (1, count(1))], 0).unwrap();
            let mut said = async || poll_fn(|c| late.poll(c)).await;
            assert_eq!((said().await.unwrap(), said().await.unwrap()), ("data: 0\n\n".into(), "data: \n\n".into()));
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
            assert_eq!(tell(&BTreeSet::from([0, 1]), "me"), "me\nnote\nshare");
            // What could not be said is said later, with what came meanwhile, and then no more.
            changed(&[1]);
            let broken = Telling::all();
            assert!(broken.0.contains(&1) && Telling::all().0.is_empty());
            changed(&[0]);
            drop(broken);
            let all = Telling::all();
            assert_eq!(all.0, BTreeSet::from([0, 1]));
            all.told();
            assert!(Telling::all().0.is_empty());
            stop();
            assert_eq!(next().await, None);
        });
    }
}
