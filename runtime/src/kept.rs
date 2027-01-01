//! Answers that are the same for everyone, kept until something changes in the columns and
//! rows that they were made from. The compiler says for which routes that can be: those that anyone
//! may open, and that only look into tables of ours. Whoever is signed in, and whatever
//! looks at the request itself, never gets here.
//!
//! An answer goes with the `count` of everything that it has read, taken before the query.
//! It is given again only while all of them are the same. What this server does not hear
//! of, like a change that someone makes by hand, shows up when the answer is too old.
use crate::live::{self, Read, Seen};
use crate::reply::{Kind, Reply};
use crate::Ctx;
use base64::prelude::*;
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::timeout;

/// How long an answer is kept at most, if the server was not told.
pub(crate) const SECONDS: usize = 10;
/// How long to wait for someone else who is making the same answer. After that, this
/// request makes its own.
const WAIT: Duration = Duration::from_secs(2);
/// No longer key than this, or a few slow requests with long addresses would fill the room.
const LONGEST: usize = 2_000;
/// So many get another turn at once, while others wait for the store.
const TURNS: usize = 64;
/// About what one of them takes besides its text and its key.
const EACH: usize = 400;

/// Bytes for all of them together, and how old one gets.
static ROOM: OnceLock<(usize, Duration)> = OnceLock::new();
static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

/// Without this, nothing is kept: a test sees everything as it is.
pub(crate) fn start(bytes: usize, age: Duration) {
    if !age.is_zero() {
        let _ = ROOM.set((bytes, age));
    }
}
/// The largest one that is kept.
fn largest(bytes: usize) -> usize {
    bytes / 8
}

pub(crate) struct Kept {
    pub kind: Kind,
    pub text: Bytes,
    /// Whether parts of it change by themselves.
    pub live: bool,
    /// Stands for the text. A browser that has it says so.
    pub tag: String,
    read: Seen,
    since: Instant,
    /// Whether anyone got it a second time. Those stay when there is no room.
    used: AtomicBool,
}
impl Kept {
    fn fits(&self, age: Duration) -> bool {
        self.since.elapsed() < age && self.read.same()
    }
}

/// The same text has the same one on every server and after every update.
fn tag(text: &[u8]) -> String {
    let print = Sha256::digest(text);
    format!("\"{}\"", BASE64_URL_SAFE_NO_PAD.encode(&print[..16]))
}

enum Slot {
    /// Someone is making it. This ends when they are done, however that went.
    Making(watch::Receiver<()>),
    Kept(Arc<Kept>),
    /// This one cannot be kept, so until then nobody has to wait for anyone.
    Not(Instant),
    Empty,
}
impl Slot {
    fn size(&self, key: &[u8]) -> usize {
        EACH + 2 * key.len() + if let Slot::Kept(k) = self { k.text.len() + 40 * k.read.len() } else { 0 }
    }
}
#[derive(Default)]
struct Store {
    all: HashMap<Arc<[u8]>, Slot>,
    /// The same keys, each once, the one that came first in front.
    line: VecDeque<Arc<[u8]>>,
    bytes: usize,
}
impl Store {
    fn put(&mut self, key: &Arc<[u8]>, new: Slot, room: usize) {
        self.bytes += new.size(key);
        match self.all.insert(key.clone(), new) {
            Some(old) => self.bytes -= old.size(key),
            None => self.line.push_back(key.clone()),
        }
        // Whoever asks for thousands of addresses only pushes out what nobody asked for
        // twice. Those that someone did get another turn.
        let mut turns = TURNS;
        for _ in 0..self.line.len() {
            if self.bytes <= room {
                break;
            }
            let Some(first) = self.line.pop_front() else { break };
            let stays = match self.all.get(&first) {
                Some(Slot::Making(_)) => true,
                Some(Slot::Kept(k)) if turns > 0 && k.used.swap(false, Relaxed) => {
                    turns -= 1;
                    true
                }
                _ => false,
            };
            if stays {
                self.line.push_back(first);
            } else if let Some(old) = self.all.remove(&first) {
                self.bytes -= old.size(&first);
            }
        }
    }
}
fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An answer that this request makes for others too.
pub(crate) struct Making {
    key: Arc<[u8]>,
    read: RefCell<Seen>,
    since: Instant,
    room: usize,
    age: Duration,
    /// Whether the store knows what came of it.
    told: bool,
    /// Those who wait hear when this is gone.
    _done: watch::Sender<()>,
}
impl Making {
    /// Before a query, or nobody would hear of what changes in between.
    pub fn reads(&self, reads: &[Read], p: &[crate::Param<'_>]) {
        self.read.borrow_mut().add(reads, p);
    }
    /// Keeps this answer, and gives it to send. `None` if it is not one to keep.
    pub fn keep(mut self, reply: &Reply, live: bool) -> Option<Arc<Kept>> {
        let fits = matches!(reply, Reply { status: 200, kind: Kind::Page | Kind::Json | Kind::Text | Kind::Xml, .. });
        if !fits || reply.text.len() > largest(self.room) {
            self.refuse();
            return None;
        }
        let text = Bytes::copy_from_slice(reply.text.as_bytes());
        let kept = Kept { kind: reply.kind, tag: tag(&text), text, live, read: self.read.take(), since: self.since, used: AtomicBool::new(false) };
        self.told = true;
        let kept = Arc::new(kept);
        store().put(&self.key, Slot::Kept(kept.clone()), self.room);
        Some(kept)
    }
    /// It turned out to be only for this visitor, or too large, or there is no such page.
    /// So for a while, those who ask for it do not wait for each other.
    pub fn refuse(mut self) {
        self.told = true;
        store().put(&self.key, Slot::Not(Instant::now() + self.age), self.room);
    }
}
impl Drop for Making {
    fn drop(&mut self) {
        // By now, someone else can be making it anew.
        if self.told {
            return;
        }
        let mut store = store();
        if matches!(store.all.get(&self.key), Some(Slot::Making(_))) {
            store.put(&self.key, Slot::Empty, self.room);
        }
    }
}

enum Next {
    Have(Arc<Kept>),
    Wait(watch::Receiver<()>),
    Make(Making),
    /// Like any other request.
    Alone,
}
fn look(key: &Arc<[u8]>, (room, age): (usize, Duration), waited: bool) -> Next {
    let mut store = store();
    match store.all.get(key) {
        Some(Slot::Kept(k)) if k.fits(age) => {
            k.used.store(true, Relaxed);
            return Next::Have(k.clone());
        }
        Some(Slot::Not(until)) if Instant::now() < *until => return Next::Alone,
        Some(Slot::Making(done)) if !waited => return Next::Wait(done.clone()),
        Some(Slot::Making(_)) => return Next::Alone,
        _ => {}
    }
    let (done, waits) = watch::channel(());
    store.put(key, Slot::Making(waits), room);
    Next::Make(Making { key: key.clone(), read: RefCell::default(), since: Instant::now(), room, age, told: false, _done: done })
}

/// Everything that the answer can depend on: the route, its path, and the fields that it
/// takes, each with its length, so that no two different ones look the same. A field that
/// it does not know changes nothing, and people come with many of those (`?utm_source=`).
fn key(route: usize, path: &[&str], fields: &[&str], given: &[(&str, &str)]) -> Arc<[u8]> {
    let mut key = route.to_le_bytes().to_vec();
    let mut add = |s: &str| {
        key.extend(s.len().to_le_bytes());
        key.extend(s.as_bytes());
    };
    path.iter().for_each(|p| add(p));
    // A path never has a NUL in it, so what follows is no part of one.
    add("\0");
    for (name, value) in given.iter().filter(|g| fields.contains(&g.0)) {
        add(name);
        add(value);
    }
    key.into()
}

impl<'a> Ctx<'a> {
    /// The answer that someone else got for the same, if it still is the same. Otherwise
    /// this request makes one, which others then get. `fields` is what the route takes.
    pub async fn kept(&self, route: usize, fields: &[&str]) -> Option<Reply<'a>> {
        // Who waits for changes needs what is in the page now, and a connection.
        if self.mine.get() || self.read.borrow().is_some() {
            return None;
        }
        // Our script asks right after it heard of a change. Behind several servers, this can
        // be one that has not heard of it yet, and nothing would make the page ask again.
        if self.req.header("op-live").is_some_and(|from| !live::is_me(from)) {
            return None;
        }
        let room = *ROOM.get()?;
        // Without word from the other servers, it could be older than what they show.
        if !live::hears() {
            return None;
        }
        let key = key(route, self.path().ok()?, fields, self.query().ok()?);
        if key.len() > LONGEST {
            return None;
        }
        let mut next = look(&key, room, false);
        if let Next::Wait(mut done) = next {
            // It only ever ends, and then this gives an error.
            let _ = timeout(WAIT, done.changed()).await;
            next = look(&key, room, true);
        }
        match next {
            Next::Have(kept) => {
                self.live.set(kept.live);
                let reply = Reply { status: 200, kind: kept.kind, text: "" };
                *self.kept.borrow_mut() = Some(kept);
                Some(reply)
            }
            Next::Make(making) => {
                *self.making.borrow_mut() = Some(making);
                None
            }
            _ => None,
        }
    }
    /// What this request answers depends on who sends it, or how.
    pub(crate) fn only_mine(&self) {
        self.mine.set(true);
        if let Some(making) = self.making.take() {
            making.refuse();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: (usize, Duration) = (100_000, Duration::from_secs(60));
    fn page(text: &str) -> Reply<'_> {
        Reply { status: 200, kind: Kind::Page, text }
    }
    fn make(k: &Arc<[u8]>) -> Making {
        match look(k, ROOM, false) {
            Next::Make(m) => m,
            _ => panic!("someone has made this one already"),
        }
    }
    fn have(k: &Arc<[u8]>) -> Option<Bytes> {
        match look(k, ROOM, false) {
            Next::Have(k) => Some(k.text.clone()),
            _ => None,
        }
    }

    #[test]
    fn different_requests_have_different_keys() {
        let fields = ["q", "page"];
        let all = [
            key(1, &["a", "b"], &fields, &[]),
            key(2, &["a", "b"], &fields, &[]),
            key(1, &["ab"], &fields, &[]),
            key(1, &["a", "b"], &fields, &[("q", "")]),
            key(1, &["a", "b"], &fields, &[("q", "x")]),
            key(1, &["a", "b"], &fields, &[("page", "x")]),
            key(1, &["a", "b"], &fields, &[("q", "x"), ("page", "1")]),
            key(1, &["a", "b"], &fields, &[("q", "x\u{4}page1")]),
            key(1, &["a", "b", "q", "x"], &fields, &[]),
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(all[..i].iter().all(|b| a != b), "{i}");
        }
        assert_eq!(all[4], key(1, &["a", "b"], &fields, &[("utm", "1"), ("q", "x"), ("Q", "y")]));
    }

    /// However many there are that people came for, a new one does not look at all of them
    /// while everyone waits.
    #[test]
    fn a_full_store_makes_room_quickly() {
        let mut s = Store::default();
        let kept = |used| {
            let (kind, text) = (Kind::Page, Bytes::from_static(b"page"));
            Slot::Kept(Arc::new(Kept { kind, text, live: false, tag: String::new(), read: Seen::default(), since: Instant::now(), used: AtomicBool::new(used) }))
        };
        for n in 0..5000 {
            s.put(&key(n, &[], &[], &[]), kept(true), usize::MAX);
        }
        let room = s.bytes;
        s.put(&key(5000, &[], &[], &[]), kept(false), room);
        let used = s.all.values().filter(|k| matches!(k, Slot::Kept(k) if k.used.load(Relaxed))).count();
        assert!(s.bytes <= room && s.all.len() == 5000 && s.line.len() == 5000, "{} {}", s.all.len(), s.line.len());
        assert_eq!(used, 5000 - TURNS - 1);
    }

    /// One after the other, because they all have the same store.
    #[test]
    fn what_is_kept_and_for_how_long() {
        let name = |n: usize| key(n, &[], &[], &[]);
        let one = name(1);
        let making = make(&one);
        assert!(matches!(look(&one, ROOM, false), Next::Wait(_)) && matches!(look(&one, ROOM, true), Next::Alone));
        let first = making.keep(&page("first"), false).unwrap();
        assert!(first.text == "first" && first.tag == tag(b"first") && first.tag != tag(b"second") && first.tag.len() == 24);
        assert_eq!(have(&one).unwrap(), "first");
        // It gets too old.
        assert!(matches!(look(&one, (ROOM.0, Duration::ZERO), false), Next::Make(_)));
        // Whoever gives up lets the next one do it.
        drop(make(&one));
        drop(make(&one));
        // For one that is too large, or is none to keep, or only for one visitor, nobody waits.
        let large = "x".repeat(ROOM.0 / 8 + 1);
        let none = [Reply { status: 404, ..page("gone") }, Reply { status: 201, ..page("new") }, crate::redirect("/"), page(&large)];
        for (n, reply) in none.iter().enumerate() {
            let k = name(10 + n);
            assert!(make(&k).keep(reply, false).is_none());
            assert!(matches!(look(&k, ROOM, false), Next::Alone), "{n}");
        }
        make(&name(2)).refuse();
        assert!(matches!(look(&name(2), ROOM, false), Next::Alone));

        // Thousands of others do not push out what people come for, and there is an end to
        // what they take.
        let two = name(3);
        make(&two).keep(&page("asked for"), false);
        let busy = make(&name(4));
        for n in 100..5000 {
            assert_eq!(have(&two).unwrap(), "asked for", "{n}");
            make(&name(n)).keep(&page("a page that nobody opens twice"), false);
            let s = store();
            assert!(s.bytes <= ROOM.0 && s.line.len() == s.all.len(), "{} {} {}", s.bytes, s.line.len(), s.all.len());
        }
        assert!(matches!(look(&name(4), ROOM, false), Next::Wait(_)));
        drop(busy);
        assert!(have(&name(4999)).is_some() && have(&name(100)).is_none());
        let s = store();
        assert_eq!(s.bytes, s.all.iter().map(|(k, s)| s.size(k)).sum::<usize>());
    }
}
