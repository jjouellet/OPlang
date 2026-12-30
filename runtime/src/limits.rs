//! How much visitors may use, so that neither one of them nor all of them
//! together can take everything.
use bytes::Bytes;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

// ---- memory -----------------------------------------------------------------

/// Bytes of memory this server may use. Everything that grows with what visitors
/// ask for gets a fixed share of it.
pub static MEMORY: AtomicUsize = AtomicUsize::new(1 << 30);
pub fn share(part: usize) -> usize {
    MEMORY.load(Relaxed) / part
}

/// The memory there is: what the container or service may use, or all of it.
pub fn memory() -> usize {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    // The first line is `MemTotal: 32768000 kB`.
    let all = read("/proc/meminfo").split_whitespace().nth(1).and_then(|n| n.parse::<usize>().ok());
    let group = read("/proc/self/cgroup");
    let group = group.lines().find_map(|l| l.strip_prefix("0::")).unwrap_or("/");
    // Every level above can have a limit too. The last one is for old systems.
    let files = Path::new(group).ancestors().map(|g| format!("/sys/fs/cgroup{}/memory.max", g.display()));
    let limits = files.chain(["/sys/fs/cgroup/memory/memory.limit_in_bytes".into()]).filter_map(|f| read(&f).trim().parse().ok());
    limits.chain([all.map_or(1 << 30, |kb| kb << 10)]).min().unwrap_or(1 << 30)
}

/// Bytes that large requests hold while they wait: for the rest of an upload,
/// for the database, or for a slow visitor to take the answer. At most a quarter
/// of the memory. An eighth more is only for requests that must not be stopped,
/// see `Ctx::sure`.
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Anything up to this size is not counted, and always fits.
pub const SMALL: usize = 64 << 10;

/// Whether to be less patient, because half of that is taken.
pub fn tight() -> bool {
    HELD.load(Relaxed) > share(8)
}

/// In steps, so that something that grows bit by bit is counted rarely.
fn counted(n: usize) -> usize {
    if n <= SMALL { 0 } else { n.next_multiple_of(SMALL) }
}

/// One request's part of `HELD`.
#[derive(Default)]
pub struct Held(usize);
impl Held {
    /// Counts `n` bytes, instead of the number before. False if they do not fit.
    pub fn set(&mut self, n: usize, sure: bool) -> bool {
        let (had, n) = (self.0, counted(n));
        if n == had {
            return true;
        }
        self.0 = n;
        // In one step, or others would see less for a moment, and take too much.
        let all = HELD.fetch_add(n.wrapping_sub(had), Relaxed) - had + n;
        all <= share(4) + if sure { share(8) } else { 0 }
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        if self.0 > 0 {
            HELD.fetch_sub(self.0, Relaxed);
        }
    }
}

/// How long something large waits for others to finish. Over a normal line, a
/// file takes some seconds, and everyone who waits has sent a part already.
const WAIT: Duration = Duration::from_secs(30);

/// Memory for one large thing of a visitor, such as an upload that grows. The
/// visitor gets a share of what there is for such things.
pub(crate) struct Room {
    held: Held,
    place: Place,
    /// Bytes for all things of this kind. A single one may be larger than that.
    all: usize,
}
impl Room {
    pub(crate) fn new(line: &'static Places, who: IpAddr, all: usize) -> Room {
        Room { held: Held::default(), place: Place { line, who, n: 0 }, all }
    }
    /// Makes sure that there is room for `n` bytes. False if they do not fit now.
    pub(crate) fn grow(&mut self, n: usize) -> bool {
        let (had, n) = (self.held.0, counted(n));
        if n <= had {
            return true;
        }
        let fits = self.held.set(n, false) && self.place.grow(n.min(self.all), self.all);
        if !fits {
            self.held.set(had, false);
        }
        fits
    }
    /// The same, but waits for others to finish. After that there is room
    /// for `whole`, so that it does not have to wait again.
    pub(crate) async fn wait(&mut self, n: usize, whole: usize) -> bool {
        if self.grow(n) {
            return true;
        }
        let Some(waiting) = self.place.queue(counted(whole).min(self.all)) else { return false };
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            match waiting.turn(self.all) {
                Turn::Leave => return false,
                Turn::Go if self.grow(whole) => return true,
                _ => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
        false
    }
}

/// Large answers that visitors still have to take.
static LEAVING: Places = LazyLock::new(Default::default);
/// A large answer on its way out.
struct Outgoing<T> {
    data: T,
    _room: Room,
}
impl<T: AsRef<[u8]>> AsRef<[u8]> for Outgoing<T> {
    fn as_ref(&self) -> &[u8] {
        self.data.as_ref()
    }
}
/// Copies an answer out of the request's arena. `None` if there is no room.
pub fn outgoing(text: &str, sure: bool, who: impl FnOnce() -> IpAddr) -> Option<Bytes> {
    if text.len() <= SMALL {
        return Some(Bytes::copy_from_slice(text.as_bytes()));
    }
    let _room = leaving(text.len(), sure, who)?;
    Some(Bytes::from_owner(Outgoing { data: Box::<[u8]>::from(text.as_bytes()), _room }))
}
/// The same for an answer that others get too. It counts for each of them, because it
/// can stay in memory for the slowest one after nobody else needs it.
pub fn outgoing_kept(text: &Bytes, who: impl FnOnce() -> IpAddr) -> Option<Bytes> {
    if text.len() <= SMALL {
        return Some(text.clone());
    }
    let _room = leaving(text.len(), false, who)?;
    Some(Bytes::from_owner(Outgoing { data: text.clone(), _room }))
}
fn leaving(size: usize, sure: bool, who: impl FnOnce() -> IpAddr) -> Option<Room> {
    let mut room = Room::new(&LEAVING, who(), share(4));
    let n = counted(size);
    let fits = room.held.set(n, sure) && room.place.grow(n.min(room.all), room.all);
    fits.then_some(room)
}

// ---- visitors ---------------------------------------------------------------

/// How many proxies every request passes on its way here.
pub static PROXIES: AtomicUsize = AtomicUsize::new(0);

/// Whether this may be a proxy that we were not told about. Nobody visits from
/// the internet with such an address.
pub fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

/// Whom to count an address for. With IPv6, everyone has 2^64 of them.
pub fn owner(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) if !local(ip) => Ipv6Addr::from_bits(a.to_bits() >> 64 << 64).into(),
        ip => ip,
    }
}

/// An address as a proxy writes it. Some add the port.
pub fn address(s: &str) -> Option<IpAddr> {
    let s = s.trim();
    s.parse().ok().or_else(|| s.parse().ok().map(|a: SocketAddr| a.ip()))
}

/// Counts the places that each visitor has.
#[derive(Default)]
pub struct Shares {
    all: usize,
    each: HashMap<IpAddr, usize>,
    /// What waits for more places. Whoever has the most is first.
    waits: Vec<Wait>,
    next: u64,
}
struct Wait {
    id: u64,
    who: IpAddr,
    has: usize,
    more: usize,
}
/// What keeps someone from taking a place.
#[derive(PartialEq)]
enum Limit {
    None,
    /// They have a quarter of all places.
    Own,
    /// All places are taken.
    All,
}
#[derive(Debug, PartialEq)]
enum Turn {
    Go,
    Stay,
    Leave,
}
/// How many can wait. One visitor gets a quarter of that too.
const QUEUE: usize = 100;
impl Shares {
    /// Takes `n` of the places, unless they are gone or `who` then has more than
    /// a quarter. Only the first thing of someone may be larger than that.
    pub fn enter(&mut self, who: IpAddr, n: usize, places: usize) -> bool {
        self.grow(who, 0, n, places)
    }
    /// Takes `n` more for something that `has` some already.
    fn grow(&mut self, who: IpAddr, has: usize, n: usize, places: usize) -> bool {
        let fits = self.limit(who, has, n, places) == Limit::None;
        if fits {
            self.all += n;
            *self.each.entry(who).or_default() += n;
        }
        fits
    }
    fn limit(&self, who: IpAddr, has: usize, n: usize, places: usize) -> Limit {
        let crowd = PROXIES.load(Relaxed) == 0 && local(who);
        let most = if crowd { places } else { places.div_ceil(4) };
        let mine = self.each.get(&who).copied().unwrap_or(0);
        match () {
            _ if mine > has && mine + n > most => Limit::Own,
            _ if self.all + n > places => Limit::All,
            _ => Limit::None,
        }
    }
    pub fn leave(&mut self, who: IpAddr, n: usize) {
        self.all -= n;
        match self.each.get_mut(&who) {
            Some(mine) if *mine > n => *mine -= n,
            _ => _ = self.each.remove(&who),
        }
    }
    /// Gets in line for `more` places. `None` if that is too long already.
    fn queue(&mut self, who: IpAddr, has: usize, more: usize) -> Option<u64> {
        let mine = self.waits.iter().filter(|w| w.who == who).count();
        if self.waits.len() >= QUEUE || mine >= QUEUE / 4 {
            return None;
        }
        self.next += 1;
        let at = self.waits.partition_point(|w| w.has >= has);
        self.waits.insert(at, Wait { id: self.next, who, has, more });
        Some(self.next)
    }
    /// Those in line get all that they still need at once, so that they do not
    /// have to wait again. When none of them can go on, not even after everything
    /// else is done, they would wait for each other forever. So then whoever has
    /// the least has to leave.
    fn turn(&self, id: u64, places: usize) -> Turn {
        let Some(at) = self.waits.iter().position(|w| w.id == id) else { return Turn::Leave };
        let (ahead, me, behind) = (&self.waits[..at], &self.waits[at], &self.waits[at + 1..]);
        let limit = |w: &Wait| self.limit(w.who, w.has, w.more, places);
        let last = me.has > 0 && behind.iter().all(|w| w.has == 0);
        let kept: usize = self.waits.iter().map(|w| w.has).sum();
        match limit(me) {
            Limit::Own => Turn::Leave,
            Limit::None if ahead.iter().all(|w| limit(w) != Limit::None) => Turn::Go,
            _ if last && self.waits.iter().all(|w| kept + w.more > places) => Turn::Leave,
            _ => Turn::Stay,
        }
    }
}

pub(crate) type Places = LazyLock<Mutex<Shares>>;
/// Places in a line that something of a visitor has. Hanging up also gives them
/// back.
pub(crate) struct Place {
    line: &'static Places,
    who: IpAddr,
    n: usize,
}
impl Place {
    /// `n` of all `places`.
    pub(crate) fn take(line: &'static Places, who: IpAddr, n: usize, places: usize) -> Option<Place> {
        // Only made if there is room, because each one gives its places back.
        lock(line).enter(who, n, places).then(|| Place { line, who, n })
    }
    /// Gets in line, to have `n` of them.
    fn queue(&self, n: usize) -> Option<Waiting> {
        let id = lock(self.line).queue(self.who, self.n, n.saturating_sub(self.n))?;
        Some(Waiting { line: self.line, id })
    }
    /// Has `n` of them from now on, if there is room.
    fn grow(&mut self, n: usize, places: usize) -> bool {
        let fits = n == self.n || lock(self.line).grow(self.who, self.n, n - self.n, places);
        if fits {
            self.n = n;
        }
        fits
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        if self.n > 0 {
            lock(self.line).leave(self.who, self.n);
        }
    }
}
/// Something in line, until it is dropped.
struct Waiting {
    line: &'static Places,
    id: u64,
}
impl Waiting {
    fn turn(&self, places: usize) -> Turn {
        lock(self.line).turn(self.id, places)
    }
}
impl Drop for Waiting {
    fn drop(&mut self) {
        lock(self.line).waits.retain(|w| w.id != self.id);
    }
}
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- database connections ---------------------------------------------------

/// Divides `room` connections: readers and writers for each thread, and for all
/// of them together spare readers, and connections for requests that wait for
/// something else in the middle of saving. That is a service, if the program
/// `calls` one, or a turn to hash a password, if it `hashes`. Such a turn comes
/// soon, so for that alone no thread gets less.
pub fn divide(room: usize, threads: usize, calls: bool, hashes: bool) -> (usize, usize, usize, usize) {
    let each = match (room / threads).clamp(2, 4) {
        // There is one writer in both cases.
        3 if calls => 2,
        n => n,
    };
    let spare = room.saturating_sub(threads * each);
    let waiting = if calls || hashes { spare.div_ceil(2).min(32) } else { 0 };
    (each - each / 2, each / 2, (spare - waiting).min(16), waiting)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn nobody_gets_every_place() {
        let mut s = Shares::default();
        let (ann, bob, proxy) = (ip("203.0.113.1"), ip("203.0.113.2"), ip("10.0.0.1"));
        let mut take = |who| (0..99).filter(|_| s.enter(who, 1, 40)).count();
        assert_eq!((take(ann), take(bob)), (10, 10));
        // This could be many people behind one proxy.
        assert_eq!((take(proxy), take(proxy)), (20, 0));
        s.leave(ann, 1);
        assert!(!s.enter(bob, 1, 40) && s.enter(ann, 1, 40) && !s.enter(ann, 1, 40));
        for (who, n) in [(ann, 10), (bob, 10), (proxy, 20)] {
            (0..n).for_each(|_| s.leave(who, 1));
        }
        assert!(s.all == 0 && s.each.is_empty());
        // Large things take more. Only the first one may be more than a quarter.
        assert!(s.enter(ann, 25, 40) && !s.enter(ann, 1, 40) && !s.enter(bob, 16, 40) && s.enter(bob, 4, 40) && s.enter(bob, 6, 40) && !s.enter(bob, 1, 40));
        s.leave(bob, 4);
        s.leave(ann, 25);
        assert!(s.all == 6 && s.each.len() == 1);
        s.leave(bob, 6);
        assert!(s.all == 0 && s.each.is_empty());
        // Something that grows may do that too, as long as it is all that someone has.
        assert!(s.grow(ann, 0, 9, 40) && s.grow(ann, 9, 9, 40) && !s.enter(ann, 1, 40) && s.enter(bob, 1, 40) && s.enter(bob, 9, 40) && !s.grow(bob, 9, 1, 40) && s.grow(ann, 18, 12, 40) && !s.grow(ann, 30, 1, 40));
    }

    #[test]
    fn whoever_has_the_most_goes_first() {
        // Each has some places and needs more of all 64. Others have some, and wait for nothing.
        let turns = |line: &[(&str, usize, usize)], others: &[(&str, usize)]| {
            let mut s = Shares::default();
            for (who, n) in line.iter().map(|w| (w.0, w.1)).chain(others.iter().copied()) {
                s.all += n;
                *s.each.entry(ip(who)).or_default() += n;
            }
            let ids: Vec<_> = line.iter().map(|&(who, has, more)| s.queue(ip(who), has, more).unwrap()).collect();
            ids.into_iter().map(|id| s.turn(id, 64)).collect::<Vec<_>>()
        };
        use Turn::*;
        let (ann, bob, eve, new) = (("203.0.113.1", 30, 20), ("203.0.113.2", 20, 30), ("203.0.113.3", 10, 40), ("203.0.113.5", 0, 1));
        // They have too much of it to go on, and nothing else will be done.
        assert_eq!(turns(&[bob, ann, eve], &[]), [Stay, Stay, Leave]);
        assert_eq!(turns(&[bob, ann], &[]), [Leave, Stay]);
        assert_eq!(turns(&[ann], &[]), [Go]);
        // Something else will be, and that is enough for one of them.
        assert_eq!(turns(&[ann, eve], &[("203.0.113.4", 24)]), [Stay, Stay]);
        assert_eq!(turns(&[ann, eve], &[]), [Go, Stay]);
        assert_eq!(turns(&[("203.0.113.6", 10, 54), ("203.0.113.7", 14, 1)], &[("203.0.113.4", 40)]), [Stay, Stay]);
        // Whoever needs a lot does not hold up the others.
        assert_eq!(turns(&[ann, ("203.0.113.6", 14, 1)], &[("203.0.113.4", 15)]), [Stay, Go]);
        assert_eq!(turns(&[ann, new, bob], &[]), [Stay, Go, Stay]);
        // With as much, the older one is first.
        assert_eq!(turns(&[new, ("203.0.113.6", 0, 1)], &[]), [Go, Stay]);
        assert_eq!(turns(&[("203.0.113.5", 32, 1), ("203.0.113.6", 32, 1)], &[]), [Stay, Leave]);
        // Nobody waits for more than a quarter, except with the only thing they have.
        assert_eq!(turns(&[("203.0.113.1", 6, 9), eve], &[("203.0.113.1", 2)]), [Leave, Go]);
        // One visitor cannot fill the line either.
        let mut s = Shares::default();
        let mut get = |who| (0..99).filter(|_| s.queue(ip(who), 0, 1).is_some()).count();
        assert_eq!((get("203.0.113.1"), get("203.0.113.2"), get("10.0.0.1"), get("10.0.0.2")), (25, 25, 25, 25));
        assert_eq!(s.queue(ip("203.0.113.3"), 0, 1), None);
    }

    #[test]
    fn addresses() {
        for (text, who) in [
            ("203.0.113.7", "203.0.113.7"),
            (" 203.0.113.7:4711", "203.0.113.7"),
            ("::ffff:203.0.113.7", "203.0.113.7"),
            ("2001:db8:1:2:3:4:5:6", "2001:db8:1:2::"),
            ("[2001:db8:1:2::9]:80", "2001:db8:1:2::"),
            ("::1", "::1"),
        ] {
            assert_eq!(address(text).map(owner), Some(ip(who)), "{text}");
        }
        for text in ["", "unknown", "_name", "203.0.113", "203.0.113.7 x"] {
            assert_eq!(address(text), None, "{text}");
        }
        assert!(local(ip("127.0.0.1")) && local(ip("172.17.0.1")) && local(ip("fd00::1")));
        assert!(!local(ip("203.0.113.1")) && !local(ip("2001:db8::1")));
    }

    #[test]
    fn memory_is_counted() {
        MEMORY.store(4 << 20, Relaxed);
        let (small, large) = ("x".repeat(SMALL), "x".repeat(400 << 10));
        let (ann, bob) = (|| ip("203.0.113.1"), || ip("203.0.113.2"));
        let one = outgoing(&large, false, ann).unwrap();
        assert!(!tight());
        // Nobody gets a second one while others may want one too.
        assert!(outgoing(&large, false, ann).is_none());
        let two = outgoing(&large, false, bob).unwrap();
        assert!(tight() && outgoing(&large, false, || ip("203.0.113.3")).is_none());
        // Small answers still work, and what is let go makes room.
        assert!(outgoing(&small, false, ann).is_some());
        drop(one);
        let mut held = Held::default();
        assert!(held.set(SMALL + 1, false) && held.set(500 << 10, false) && !held.set(700 << 10, false));
        // Who has to go on gets more, but not everything, and not more than others.
        let eve = || ip("203.0.113.4");
        assert!(held.set(900 << 10, true) && outgoing(&small, true, eve).is_some() && outgoing(&large, true, eve).is_none());
        held.set(500 << 10, false);
        assert!(outgoing(&large, false, eve).is_none() && outgoing(&large, true, bob).is_none() && outgoing(&large, true, eve).is_some());
        drop((two, held));
        assert_eq!((HELD.load(Relaxed), lock(&LEAVING).all), (0, 0));

        // An upload takes what it needs, and nothing for what does not fit.
        static COMING: Places = LazyLock::new(Default::default);
        let of = |who| Room::new(&COMING, who, 512 << 10);
        let (mut one, mut two, mut three) = (of(ann()), of(bob()), of(bob()));
        assert!(one.grow(SMALL) && lock(&COMING).all == 0);
        assert!(one.grow(SMALL + 1) && one.grow(300 << 10) && one.grow(5) && lock(&COMING).all == 320 << 10);
        assert!(two.grow(100 << 10) && !three.grow(100 << 10) && !two.grow(200 << 10) && lock(&COMING).all == 448 << 10);
        assert_eq!(HELD.load(Relaxed), 448 << 10);
        drop(one);
        assert!(two.grow(500 << 10) && !three.grow(SMALL + 1));
        // If it is the only one, it may even take more than there is for all.
        assert!(two.grow(1000 << 10) && !two.grow(1025 << 10) && !three.grow(SMALL + 1));
        drop((two, three));
        assert_eq!((HELD.load(Relaxed), lock(&COMING).all), (0, 0));
        assert!(memory() > 16 << 20);
    }

    #[test]
    fn connections_fit() {
        let plain = |room, threads| divide(room, threads, false, false);
        assert_eq!((plain(72, 2), plain(72, 16), plain(72, 24), plain(72, 36)), ((2, 2, 16, 0), (2, 2, 8, 0), (2, 1, 0, 0), (1, 1, 0, 0)));
        let calls = |room, threads| divide(room, threads, true, true);
        assert_eq!((calls(72, 2), calls(72, 16), calls(72, 24), calls(6, 2)), ((2, 2, 16, 32), (2, 2, 4, 4), (1, 1, 12, 12), (1, 1, 1, 1)));
        let hashes = |room, threads| divide(room, threads, false, true);
        assert_eq!((hashes(72, 4), hashes(72, 16), hashes(72, 24)), ((2, 2, 16, 28), (2, 2, 4, 4), plain(72, 24)));
        for room in 2..200 {
            for threads in 1..=room / 2 {
                for (calls, hashes) in [(false, false), (true, false), (false, true)] {
                    let (readers, writers, extra, waiting) = divide(room, threads, calls, hashes);
                    assert!(readers > 0 && writers > 0 && threads * (readers + writers) + extra + waiting <= room, "{room} {threads}");
                    // With that many threads, a request that waits for a service
                    // never has to keep the only writer of its thread.
                    assert!(!calls || threads > room / 3 || waiting > 0 || writers > 1, "{room} {threads}");
                }
            }
        }
    }
}
