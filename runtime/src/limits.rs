//! How much visitors may use, so that neither one of them nor all of them
//! together can take everything.
use bytes::Bytes;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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
/// of the memory.
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Anything up to this size is not counted, and always fits.
pub const SMALL: usize = 64 << 10;

/// Whether to be less patient, because half of that is taken.
pub fn tight() -> bool {
    HELD.load(Relaxed) > share(8)
}

/// One request's part of `HELD`.
#[derive(Default)]
pub struct Held(usize);
impl Held {
    /// Counts `n` bytes, instead of the number before. False if they do not fit.
    pub fn set(&mut self, n: usize) -> bool {
        // In steps, so that something that grows bit by bit is counted rarely.
        let n = if n <= SMALL { 0 } else { n.next_multiple_of(SMALL) };
        if n == self.0 {
            return true;
        }
        HELD.fetch_sub(self.0, Relaxed);
        self.0 = n;
        HELD.fetch_add(n, Relaxed) + n <= share(4)
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        if self.0 > 0 {
            HELD.fetch_sub(self.0, Relaxed);
        }
    }
}

/// A large answer on its way out.
struct Outgoing {
    data: Box<[u8]>,
    _held: Held,
}
impl AsRef<[u8]> for Outgoing {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}
/// Copies an answer out of the request's arena. `None` if there is no room.
pub fn outgoing(text: &str) -> Option<Bytes> {
    outgoing_bytes(text.as_bytes())
}
pub fn outgoing_bytes(data: &[u8]) -> Option<Bytes> {
    if data.len() <= SMALL {
        return Some(Bytes::copy_from_slice(data));
    }
    let mut held = Held::default();
    held.set(data.len()).then(|| Bytes::from_owner(Outgoing { data: data.into(), _held: held }))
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
}
impl Shares {
    /// Takes `n` of the places, unless they are gone or `who` then has more than
    /// a quarter. Only the first thing of someone may be larger than that.
    pub fn enter(&mut self, who: IpAddr, n: usize, places: usize) -> bool {
        let crowd = PROXIES.load(Relaxed) == 0 && local(who);
        let most = if crowd { places } else { places.div_ceil(4) };
        let mine = self.each.get(&who).copied().unwrap_or(0);
        let fits = self.all + n <= places && (mine == 0 || mine + n <= most);
        if fits {
            self.all += n;
            self.each.insert(who, mine + n);
        }
        fits
    }
    pub fn leave(&mut self, who: IpAddr, n: usize) {
        self.all -= n;
        match self.each.get_mut(&who) {
            Some(mine) if *mine > n => *mine -= n,
            _ => _ = self.each.remove(&who),
        }
    }
}

// ---- database connections ---------------------------------------------------

/// Divides `room` connections: readers and writers for each thread, and spare
/// readers for all of them together.
pub fn divide(room: usize, threads: usize) -> (usize, usize, usize) {
    let each = (room / threads).clamp(2, 4);
    (each - each / 2, each / 2, room.saturating_sub(threads * each).min(16))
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
        let one = outgoing(&large).unwrap();
        assert!(!tight());
        let two = outgoing(&large).unwrap();
        assert!(tight() && outgoing(&large).is_none());
        // Small answers still work, and what is let go makes room.
        assert!(outgoing(&small).is_some());
        drop(one);
        let mut held = Held::default();
        assert!(held.set(SMALL + 1) && held.set(500 << 10) && !held.set(700 << 10));
        drop((two, held));
        assert_eq!(HELD.load(Relaxed), 0);
        assert!(memory() > 16 << 20);
    }

    #[test]
    fn connections_fit() {
        assert_eq!((divide(72, 2), divide(72, 16), divide(72, 36)), ((2, 2, 16), (2, 2, 8), (1, 1, 0)));
        for room in 2..200 {
            for threads in 1..=room / 2 {
                let (readers, writers, extra) = divide(room, threads);
                assert!(readers > 0 && writers > 0 && threads * (readers + writers) + extra <= room, "{room} {threads}");
            }
        }
    }
}
