//! Patterns in text. The library never goes back in the text to try again, so
//! the time for a search only grows with the pattern times the text.
use crate::{limits::share, parse, Ctx};
use regex::Regex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
pub use std::sync::LazyLock;

pub struct Pattern {
    regex: Regex,
    /// Most steps for each letter of a text.
    steps: usize,
}
/// Most steps for one search, which cannot be stopped halfway. Measured at up
/// to 10 nanoseconds each, so this is about two seconds.
const MOST_STEPS: usize = 200_000_000;

/// Most memory for what a pattern remembers of the texts it has seen, which makes
/// the next search faster. Every thread remembers for itself, and separately for
/// the way back.
static REMEMBERS: AtomicUsize = AtomicUsize::new(2 << 20);
/// Divides a fixed part of the memory over all patterns on all threads.
pub(crate) fn divide(patterns: usize, threads: usize) {
    REMEMBERS.store(portion(share(8), patterns * threads), Relaxed);
}
/// With less than this, many ordinary patterns are searched for in another way,
/// which can take 40 times as long.
fn portion(all: usize, uses: usize) -> usize {
    (all / (uses * 2).max(1)).clamp(128 << 10, 2 << 20)
}

/// A pattern that the compiler has checked in the same way, and counted the
/// steps of. `whole` means that it has to fit the whole text.
pub fn pattern(p: &str, whole: bool, steps: usize) -> Pattern {
    let p = if whole { parse::whole(p) } else { p.into() };
    let regex = regex::RegexBuilder::new(&p).size_limit(parse::PATTERN_SIZE).dfa_size_limit(REMEMBERS.load(Relaxed)).build().expect("the compiler has checked this pattern");
    Pattern { regex, steps }
}
impl Pattern {
    /// Before each search through this many letters.
    fn start(&self, cx: &Ctx, letters: usize) {
        let steps = letters.saturating_mul(self.steps);
        assert!(steps <= MOST_STEPS, "a text of {letters} bytes is too long for a pattern of {} steps", self.steps);
        cx.search(steps);
    }
    /// Every search can look through all of the rest, only to end where it began.
    fn each<'s>(&self, cx: &Ctx, s: &'s str, mut f: impl FnMut(regex::Match<'s>)) {
        self.start(cx, s.len());
        for m in self.regex.find_iter(s) {
            let end = m.end();
            f(m);
            self.start(cx, s.len() - end);
        }
    }
}

pub fn matches(cx: &Ctx, s: &str, p: &Pattern) -> bool {
    p.start(cx, s.len());
    p.regex.is_match(s)
}
/// The first part that fits.
pub fn find<'a>(cx: &Ctx<'a>, s: &'a str, p: &Pattern) -> Option<&'a str> {
    p.start(cx, s.len());
    p.regex.find(s).map(|m| m.as_str())
}
pub fn find_all<'a>(cx: &Ctx<'a>, s: &'a str, p: &Pattern) -> &'a [&'a str] {
    let mut l = cx.list();
    p.each(cx, s, |m| l.push(m.as_str()));
    l.into_bump_slice()
}
pub fn replace_matches<'a>(cx: &Ctx<'a>, s: &str, p: &Pattern, to: &str) -> &'a str {
    let (mut o, mut last) = (cx.buf(), 0);
    p.each(cx, s, |m| {
        o.push_str(&s[last..m.start()]);
        o.push_str(to);
        last = m.end();
    });
    o.push_str(&s[last..]);
    crate::done(o)
}
/// What the parts in parentheses are in the first place that fits. Empty for
/// one that is not used there.
pub fn groups<'a>(cx: &Ctx<'a>, s: &'a str, p: &Pattern) -> Option<&'a [&'a str]> {
    p.start(cx, s.len());
    let found = p.regex.captures(s)?;
    let mut l = cx.list();
    l.extend((1..found.len()).map(|n| found.get(n).map_or("", |m| m.as_str())));
    Some(l.into_bump_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn finds_what_fits() {
        crate::testing(|cx| {
            let of = |p: &str| pattern(p, false, 9);
            let sku = pattern("[A-Z]{2}-[0-9]+", true, 9);
            for (s, fits) in [("AB-12", true), ("AB-12x", false), ("xAB-12", false), ("AB-12\n", false), ("\nAB-12", false), ("", false)] {
                assert_eq!(matches(cx, s, &sku), fits, "{s:?}");
            }
            // The whole text also counts for a choice, and in lines.
            assert!(!matches(cx, "ab", &pattern("a|b", true, 9)) && !matches(cx, "a\nb", &pattern("(?m)^a$", true, 9)));
            assert_eq!(find(cx, "tel 06-123 of 07-4", &of("[0-9]+-[0-9]+")), Some("06-123"));
            assert_eq!(find_all(cx, "één, twee  drie", &of(r"\w+")), ["één", "twee", "drie"]);
            assert_eq!(find_all(cx, "ab", &of("x*")), ["", "", ""]);
            assert_eq!(replace_matches(cx, "a  b\t c", &of(r"\s+"), "$0 "), "a$0 b$0 c");
            assert_eq!(groups(cx, "op 2026-12-23", &of("([0-9]{4})-([0-9]{2})(x)?")), Some(&["2026", "12", ""][..]));
            assert!(groups(cx, "niets", &of("([0-9])")).is_none());
        });
    }

    /// The database has to take exactly the mail addresses that we take.
    #[test]
    fn addresses_in_the_database() {
        let [pattern, small] = [parse::ADDRESS.into(), parse::small_address()].map(|p| Regex::new(&p.replace("''", "'")).unwrap());
        let mut n = 1u64;
        let mut next = |most: u64| {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (n >> 33) % most
        };
        let (mut good, mut bad) = (0, 0);
        for _ in 0..200_000 {
            // Mostly what makes a difference, and sometimes anything.
            let text: String = (0..next(9)).map(|_| match next(12) {
                0 => char::from(next(128) as u8),
                1 => char::from_u32(next(0x300) as u32).unwrap_or('x'),
                k => char::from(b"@.@.ab-'A0"[k as usize - 2]),
            }).collect();
            assert_eq!(pattern.is_match(&text), parse::email(&text), "{text:?}");
            assert_eq!(small.is_match(&text), parse::email(&text) && !text.bytes().any(|b| b.is_ascii_uppercase()), "{text:?}");
            if parse::email(&text) { good += 1 } else { bad += 1 }
        }
        assert!(good > 1000 && bad > 1000, "{good} {bad}");
    }

    #[test]
    fn memory_is_divided() {
        assert_eq!([portion(128 << 20, 3 * 8), portion(16 << 20, 5 * 4), portion(1 << 20, 100 * 8), portion(1 << 20, 0)], [2 << 20, (16 << 20) / 40, 128 << 10, 1 << 20]);
    }

    /// Patterns and texts that take others minutes, or forever.
    #[test]
    fn ends_soon() {
        let long = "a".repeat(1 << 20);
        for (p, s) in [("(a+)+$", format!("{long}!")), ("(a|aa)+b", long.clone()), ("(.*)(.*)(.*)(.*)(.*)x", long.clone()), (r"(\w+\s?)+:", long.clone()), ("(a?){30}(a{30})z", long.clone())] {
            let start = Instant::now();
            crate::testing(|cx| assert!(find(cx, &s, &pattern(p, false, 99)).is_none()));
            assert!(start.elapsed() < Duration::from_secs(5), "{p} took {:?}", start.elapsed());
        }
        // Every search goes to the end, and there is one for every letter.
        let start = Instant::now();
        let stopped = std::panic::catch_unwind(|| crate::testing(|cx| find_all(cx, &long, &pattern("a*z|a", false, 5)).len()));
        assert!(stopped.is_err() && start.elapsed() < Duration::from_secs(9), "took {:?}", start.elapsed());
        // One that would take too long does not start.
        let stopped = std::panic::catch_unwind(|| crate::testing(|cx| matches(cx, &long, &pattern("a", false, 200))));
        assert!(stopped.is_err());
    }
}
