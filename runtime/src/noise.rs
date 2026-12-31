//! Only for tests: input that is damaged by chance, the same way each time, and a look at how
//! the work grows with the input.
use std::time::{Duration, Instant};

/// Numbers that look like chance, and are the same in every run.
pub(crate) struct Chance(u64);
impl Chance {
    pub fn new(seed: u64) -> Chance {
        Chance(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }
    /// A number below `n`, or 0.
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n.max(1)
    }
    fn part(&mut self, len: usize) -> std::ops::Range<usize> {
        let from = self.below(len + 1);
        // Mostly a short one.
        let most = if self.below(4) == 0 { len } else { 4 };
        from..(from + self.below(most + 1)).min(len)
    }
    /// The same with one to four things wrong. `pieces` are what means something there.
    pub fn damage(&mut self, good: &[u8], pieces: &[&[u8]]) -> Vec<u8> {
        let mut out = good.to_vec();
        for _ in 0..=self.below(4) {
            let part = self.part(out.len());
            match self.below(6) {
                0 => out.truncate(part.start),
                1 => _ = out.drain(part),
                2 => {
                    let again = out[part].to_vec();
                    let at = self.below(out.len() + 1);
                    out.splice(at..at, again);
                }
                3 if !out.is_empty() => {
                    let at = self.below(out.len());
                    out[at] ^= 1 << self.below(8);
                }
                4 if !out.is_empty() => {
                    let at = self.below(out.len());
                    out[at] = [0, 1, 0x7f, 0x80, 0xfb, 0xfc, 0xfe, 0xff][self.below(8)];
                }
                _ => {
                    let piece = pieces[self.below(pieces.len())].repeat(1 + self.below(3));
                    out.splice(part, piece);
                }
            }
        }
        out
    }
    /// Damages text, and gives text.
    pub fn damage_text(&mut self, good: &str, pieces: &[&str]) -> String {
        let pieces: Vec<_> = pieces.iter().map(|p| p.as_bytes()).collect();
        String::from_utf8_lossy(&self.damage(good.as_bytes(), &pieces)).into_owned()
    }
}

/// Fails when eight times as much input takes far more than eight times as long. Work that
/// grows with the square of it would take 64 times as long. What else this computer does only
/// makes something slower, so the fastest of many tries counts, and one good look is enough.
pub(crate) fn grows_evenly<T>(what: &str, size: usize, input: impl Fn(usize) -> T, work: impl Fn(&T)) {
    let (small, large) = (input(size), input(8 * size));
    let (mut short, mut long) = (Duration::MAX, Duration::MAX);
    let took = |t: &T| {
        let start = Instant::now();
        work(t);
        start.elapsed()
    };
    for _ in 0..30 {
        for _ in 0..3 {
            short = short.min(took(&small));
        }
        long = long.min(took(&large));
        if long < short * 24 {
            return;
        }
    }
    panic!("{what}: {size} takes {short:?}, and eight times as much takes {long:?}");
}

#[test]
fn it_notices_work_that_grows_too_fast() {
    let run = |work: fn(&Vec<u32>)| std::panic::catch_unwind(|| grows_evenly("a test of the test", 1000, |n| (0..n as u32).collect(), work)).is_ok();
    assert!(run(|all| assert!(std::hint::black_box(all.iter().map(|n| u64::from(*n)).sum::<u64>()) > 0)));
    assert!(!run(|all| all.iter().for_each(|n| _ = std::hint::black_box(all.iter().position(|x| x == n)))));
}
