//! Reads dates, times and exact numbers from text. The compiler uses this file
//! too, for values that are written in code, so both agree on what is valid.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Whether nobody can see a character, or it puts those around it in another
/// order. With one of them, a program can look different from what it does.
/// These are the ones that Unicode calls "default ignorable", and two more that
/// show as nothing. Languages and emoji are written with a few of them, which
/// `unseen_in` of the compiler knows about.
pub fn unseen(c: char) -> bool {
    match c {
        '\n' | '\r' | '\t' => false,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' => true,
        '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' => true,
        '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}' => true,
        c => c.is_control(),
    }
}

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
    let all = s.to_ascii_lowercase().replace('_', "-");
    let (first, rest) = all.split_once('-').unwrap_or((&all, ""));
    let says = |p: &str| rest.split('-').any(|r| r == p);
    // Hong Kong and Macau have words of their own for what Taiwan writes in the
    // same characters. The others are names that these languages used to have.
    let mut s = match first {
        "zh" if (says("hk") || says("mo")) && !says("hans") => "zh-hk".into(),
        _ if says("hant") => if says("hk") || says("mo") { "zh-hk" } else { "zh-tw" }.into(),
        "iw" => "he".into(),
        "in" => "id".into(),
        "tl" => "fil".into(),
        "mo" => "ro".into(),
        "no" => "nb".into(),
        _ => all,
    };
    loop {
        if let Some(n) = ALL.get(&s) {
            return Some(*n);
        }
        s.truncate(s.rfind('-')?);
    }
}

/// What the database needs to look up a name in one of our two lists: what the
/// function for that is called, and the names, as the keys of a JSON object. A
/// rule with all of them in it would be read again for every change to a table,
/// and that takes longer than the change. The function is called after what is
/// in the list, so a program from before an update keeps the one it knows.
pub fn known(zones: bool) -> (String, String) {
    let all: Vec<&str> = if zones { self::zones().map(|z| z.0).collect() } else { languages().collect() };
    let keys = format!("{{\"{}\":1}}", all.join("\":1,\""));
    let hash = keys.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    (format!("op_{}_{hash:016x}", if zones { "zones" } else { "languages" }), keys)
}

/// An address the way it is kept: without spaces around it, in small letters.
pub fn small(s: &str) -> impl Iterator<Item = char> + '_ {
    s.trim().chars().flat_map(char::to_lowercase)
}
/// Whether that can only be a color, like `#2563eb`, `red` or `rgb(0 0 0 / 50%)`. With
/// `url(...)`, it would load something.
pub fn paint(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b"#(),.%/ -".contains(&b)) && !s.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"url("))
}
/// Whether that is an email address that mail can be sent to. Only the letters
/// that every mail server takes: others are often not delivered, and some of
/// them cannot be seen, or look like another letter.
pub fn email(s: &str) -> bool {
    s.len() <= LONGEST_ADDRESS
        && s.bytes().all(|b| b.is_ascii_graphic() && !b"<>\",;:\\()[]".contains(&b))
        && s.split_once('@').is_some_and(|(a, b)| {
            !a.is_empty() && !b.contains('@') && b.contains('.') && !b.starts_with('.') && !b.ends_with('.')
        })
}

/// Most characters in one.
pub const LONGEST_ADDRESS: usize = 254;
/// The same as a pattern for the database, apart from how long it is. Each `'` is
/// there twice, and there is no `"` or `\` in it, so that it can go into a JSON path.
pub const ADDRESS: &str = "^[A-Za-z0-9!#$%&''*+./=?^_`{|}~-]+@[A-Za-z0-9!#$%&''*+/=?^_`{|}~-][A-Za-z0-9!#$%&''*+./=?^_`{|}~-]*[.][A-Za-z0-9!#$%&''*+./=?^_`{|}~-]*[A-Za-z0-9!#$%&''*+/=?^_`{|}~-]$";
/// The same for an address that a program of ours keeps, which is in small letters.
/// Nobody could sign in with another one.
pub fn small_address() -> String {
    ADDRESS.replace("A-Z", "")
}
/// What the functions are called that look into lists: how long the texts in one
/// are, whether all of them are mail addresses, and how large exact numbers are.
/// One that does something else gets another number, so a program from before an
/// update keeps the one it knows.
pub const LENGTHS: &str = "op_lengths_1";
pub const ADDRESSES: &str = "op_addresses_1";
pub const AMOUNTS: &str = "op_amounts_1";

/// Where a service is, taken from its address.
#[derive(Debug, PartialEq)]
pub struct Where<'a> {
    pub tls: bool,
    pub host: &'a str,
    pub port: u16,
    /// Host and port as written.
    pub authority: &'a str,
    /// What comes before every path, without a `/` at its end.
    pub base: &'a str,
}
/// Reads the address of a service. Fails with what is wrong with it.
pub fn service(s: &str) -> Result<Where<'_>, &'static str> {
    let (tls, rest) = match (s.strip_prefix("https://"), s.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return Err("has to start with https://"),
    };
    let (authority, base) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.~/%:@".contains(&b);
    if !base.bytes().all(plain) || base.contains("//") || base.split('/').any(|p| p == "." || p == "..") {
        return Err("can have a plain path after the name of the server, and nothing after that");
    }
    // The colons of an IPv6 address are between brackets.
    let end = authority.find(']').map_or(0, |n| n + 1);
    let (host, port) = authority.split_at(authority[end..].find(':').map_or(authority.len(), |n| end + n));
    let port = match port.strip_prefix(':') {
        Some(p) => p.parse().ok().filter(|p| *p > 0).ok_or("has a port that is not a number")?,
        None => if tls { 443 } else { 80 },
    };
    let ip = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok();
    let named = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    // The system reads such a name as an address that is written as one number:
    // 2130706433 and 0x7f000001 are 127.0.0.1. So it can be any computer on the
    // internet, and is no name inside a network.
    let number = ip.is_none() && (host.bytes().all(|b| b.is_ascii_digit()) || host.get(..2).is_some_and(|h| h.eq_ignore_ascii_case("0x")));
    if !(named && !number || host.starts_with('[') && ip.is_some()) {
        return Err("has no valid name of a server");
    }
    // Names without a dot only mean something inside a network.
    let near = match ip {
        Some(std::net::IpAddr::V4(a)) => a.is_loopback() || a.is_private(),
        Some(std::net::IpAddr::V6(a)) => a.is_loopback() || a.is_unique_local(),
        None => !host.contains('.'),
    };
    if !tls && !near {
        return Err("has to start with https://. Without encryption, others can read and change what is sent, except inside a network of your own");
    }
    Ok(Where { tls, host, port, authority, base: base.trim_end_matches('/') })
}

/// What a form sends for a Bool. A ticked box sends `on`, if it has no value.
pub fn yes_or_no(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" | "" => Some(false),
        _ => None,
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
pub const fn days(y: i64, m: i64, d: i64) -> i64 {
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

    /// The color of a drawing never loads something, however someone writes it.
    #[test]
    fn colors_of_drawings() {
        for good in ["", "none", "currentColor", "#2563eb", "rgb(0 0 0 / 50%)", "hsl(1.5, 2%, 3%)", "light-dark(#fff, #000)", "burlywood"] {
            assert!(paint(good), "{good}");
        }
        for bad in ["url(#a)", "URL(https://example.com/a.svg#b)", "\\75rl(x)", "u/**/rl(x)", "image-set(\"/a\")", "red;", "var(--a:b)", "a\n", "\u{fc}rl(x)"] {
            assert!(!paint(bad), "{bad}");
        }
    }
    #[test]
    fn email_addresses() {
        for good in ["a@b.co", "o'brien@example.com", "first.last+tag@sub.example.com", "x_y-z!#$%&*=?^`{|}~/@example.org"] {
            assert!(email(good), "{good}");
        }
        // Also what no mail server takes, and what looks like another address.
        let bad = ["", "a", "a@b", "@b.co", "a@@b.co", "a@.b.co", "a@b.co.", "a b@c.de", "a@b.co\n", "<a@b.co>", "a,b@c.de", "j\u{f6}rg@example.com", "a@b\u{fc}cher.de"];
        for bad in bad.into_iter().chain(["admin\u{200d}@example.com", "\u{430}dmin@example.com", "a\u{ad}b@example.com", "a@b.co\u{2028}", "a\u{0}@b.co"]) {
            assert!(!email(bad), "{bad:?}");
        }
    }

    #[test]
    fn addresses_of_services() {
        for (s, tls, host, port, authority, base) in [
            ("https://api.example.com", true, "api.example.com", 443, "api.example.com", ""),
            ("https://api.example.com:8443/v1/", true, "api.example.com", 8443, "api.example.com:8443", "/v1"),
            ("https://203.0.113.7/", true, "203.0.113.7", 443, "203.0.113.7", ""),
            ("http://hub/a/b", false, "hub", 80, "hub", "/a/b"),
            ("http://9hub2:81", false, "9hub2", 81, "9hub2:81", ""),
            ("https://0.example.com", true, "0.example.com", 443, "0.example.com", ""),
            ("http://10.1.2.3:81", false, "10.1.2.3", 81, "10.1.2.3:81", ""),
            ("http://[::1]:9/", false, "[::1]", 9, "[::1]:9", ""),
        ] {
            assert_eq!(service(s), Ok(Where { tls, host, port, authority, base }), "{s}");
        }
        for s in [
            "", "ftp://a.example", "//a.example", "HTTPS://a.example", "https://", "https:///x", "https://a b", "https://a@b.example", "https://a:b@c.example",
            "https://a.example:", "https://a.example:0", "https://a.example:x", "https://a.example:99999", "https://a.example?q", "https://a.example/?q", "https://a.example/#x",
            "https://a.example//b", "https://a.example/../x", "https://a.example/a/..", "https://a.example/./x", "https://a.example/\r\nX: 1", "https://a.example\r\n", "https://[::1", "https://::1", "https://[::1]x", "https://[a]",
            "http://a.example", "http://203.0.113.7", "http://[2001:db8::1]", "http://127.0.0.1.example",
            // Numbers that the system would read as an address.
            "http://2130706433:19500", "http://017700000001", "http://0", "https://2130706433", "http://0x7f000001", "http://0X7F000001:81", "https://0x7f.1", "http://127.1",
        ] {
            assert!(service(s).is_err(), "{s}");
        }
    }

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
