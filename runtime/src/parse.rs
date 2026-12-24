//! Reads dates, times and exact numbers from text. The compiler uses this file
//! too, for values that are written in code, so both agree on what is valid.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Time zones, one on each line. First the ones to choose from. After an empty
/// line come others that work, with the name to use instead if theirs is old.
pub const ZONES: &str = include_str!("zones.txt");

/// Every name that works, with the zone it stands for.
pub fn zones() -> impl Iterator<Item = (&'static str, &'static str)> {
    ZONES.lines().filter(|l| !l.is_empty()).map(|l| l.split_once(' ').unwrap_or((l, l)))
}

/// Languages, one on each line, in the order of their names. See languages.mjs.
pub const LANGUAGES: &str = include_str!("languages.txt");

pub fn language_lines() -> impl Iterator<Item = &'static str> {
    LANGUAGES.lines().filter(|l| !l.starts_with('#'))
}
/// Their names, like `nl` and `pt-PT`.
pub fn languages() -> impl Iterator<Item = &'static str> {
    language_lines().filter_map(|l| l.split('\t').next())
}
/// Which one of them a name stands for. If it says more than we know, that is
/// left out: `nl-NL` is `nl`.
pub fn language(s: &str) -> Option<u16> {
    static ALL: LazyLock<HashMap<String, u16>> = LazyLock::new(|| languages().map(str::to_ascii_lowercase).zip(0..).collect());
    let s = s.trim();
    if s.len() > 40 {
        return None;
    }
    let mut s = s.to_ascii_lowercase().replace('_', "-");
    if s.split('-').any(|p| p == "hant") {
        s = "zh-tw".into();
    } else if s.split('-').next() == Some("no") {
        s = "nb".into();
    }
    loop {
        if let Some(n) = ALL.get(&s) {
            return Some(*n);
        }
        s.truncate(s.rfind('-')?);
    }
}

/// Most memory that one pattern may take once it is ready to use.
#[allow(dead_code, reason = "not every program has patterns")]
pub const PATTERN_SIZE: usize = 4 << 20;
/// A pattern that has to fit the whole text, not just a part.
#[allow(dead_code, reason = "not every program has patterns")]
pub fn whole(p: &str) -> String {
    format!(r"\A(?:{p})\z")
}

/// Days since 1970-01-01. Takes exactly `2026-01-31`, and only days that exist.
pub fn date(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() != 10 || !b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| b[r].iter().fold(0, |n, c| n * 10 + i64::from(c - b'0'));
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let ok = y >= 1 && (1..=12).contains(&m) && d >= 1;
    ok.then(|| days(y, m, d)).filter(|x| civil(*x) == (y, m, d))
}

/// The opposite of `civil`.
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
pub fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// Seconds since midnight. Takes `14:30` and `14:30:59`.
pub fn time_of_day(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if !matches!(b.len(), 5 | 8) || !b.iter().enumerate().all(|(i, c)| if i % 3 == 2 { *c == b':' } else { c.is_ascii_digit() }) {
        return None;
    }
    let n = |i: usize| b.get(i..i + 2).map_or(0, |d| i64::from(d[0] - b'0') * 10 + i64::from(d[1] - b'0'));
    let (h, m, s) = (n(0), n(3), n(6));
    (h < 24 && m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)
}

/// An exact number, counted in its smallest unit: `19.99` with 2 decimals is
/// 1999. Fails with what is wrong.
pub fn decimal(s: &str, places: u32) -> Result<i128, String> {
    let s = s.trim();
    let (digits, sign) = s.strip_prefix('-').map_or((s, 1), |d| (d, -1));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let number = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if !number(whole) || !number(part) || part.is_empty() || digits.is_empty() {
        return Err("must be a number, like 19.99".into());
    }
    let (part, rest) = part.split_at(part.len().min(places as usize));
    if rest.bytes().any(|b| b != b'0') {
        return Err(match places {
            0 => "must be a whole number".into(),
            n => format!("can have at most {n} decimals"),
        });
    }
    let missing = std::iter::repeat_n(b'0', places as usize - part.len());
    let mut n = 0i128;
    for b in whole.bytes().chain(part.bytes()).chain(missing) {
        // The database holds 38 digits.
        if n >= 10i128.pow(37) {
            return Err("is too large".into());
        }
        n = n * 10 + i128::from(b - b'0');
    }
    Ok(sign * n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_numbers() {
        for (s, places, n) in [("19.99", 2, 1999), ("-0.5", 2, -50), ("7", 2, 700), (".5", 1, 5), (" 1.500 ", 1, 15), ("007", 0, 7), ("5.0", 0, 5), ("-0", 3, 0)] {
            assert_eq!(decimal(s, places), Ok(n), "{s}");
        }
        for s in ["", "-", ".", "5.", "+5", "1,5", "1e3", "0x1", "NaN", "--1", "1.2.3", "1 2", "\u{0663}"] {
            assert_eq!(decimal(s, 2), Err("must be a number, like 19.99".into()), "{s}");
        }
        assert_eq!(decimal("1.005", 2), Err("can have at most 2 decimals".into()));
        assert_eq!(decimal("1.5", 0), Err("must be a whole number".into()));
        assert_eq!(decimal(&"9".repeat(36), 2), Ok(10i128.pow(38) - 100));
        assert_eq!(decimal(&"9".repeat(37), 2), Err("is too large".into()));
        assert_eq!(decimal(&"9".repeat(100_000), 2), Err("is too large".into()));
    }

    #[test]
    fn times_of_day() {
        assert_eq!((time_of_day("00:00"), time_of_day(" 14:30 "), time_of_day("23:59:59")), (Some(0), Some(52_200), Some(86_399)));
        for s in ["", "24:00", "12:60", "12:00:60", "9:00", "12.30", "12:30:", "12:30:1", "12:3a", "é2:30", "+1:30", "12:30:00.5"] {
            assert_eq!(time_of_day(s), None, "{s}");
        }
    }
}
