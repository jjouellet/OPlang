//! Values: text, HTML, URLs, secrets, time, and the input fields that make them.
use crate::{Buf, Ctx, List, Reply, Stop};
use bumpalo::Bump;
use std::cmp::Ordering;
use std::fmt::Write;

/// Markup built by the compiler. There is no function from text to `Html`.
#[derive(Clone, Copy)]
pub struct Html<'a>(pub &'a str);

/// A link target that passed `parse_url`.
#[derive(Clone, Copy)]
pub struct Url<'a>(pub(crate) &'a str);

/// Raw password input. Deliberately has no Debug, Display, Put or ToJson.
#[derive(Clone, Copy)]
pub struct Secret<'a>(pub(crate) &'a str);

/// A password hash. Can only go to and from the database.
#[derive(Clone, Copy)]
pub struct Password<'a>(pub(crate) &'a str);

/// Microseconds since 1970-01-01 UTC.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time(pub i64);

pub fn now() -> Time {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Time(d.map(|d| d.as_micros() as i64).unwrap_or(0))
}

impl Time {
    pub fn plus_seconds(self, n: i64) -> Time {
        Time(self.0 + n * 1_000_000)
    }
    pub fn plus_days(self, n: i64) -> Time {
        self.plus_seconds(n * 86_400)
    }
    pub fn date(self) -> Date {
        Date(self.0.div_euclid(86_400_000_000))
    }
    pub fn hour(self) -> i64 {
        self.0.div_euclid(3_600_000_000).rem_euclid(24)
    }
    pub fn minute(self) -> i64 {
        self.0.div_euclid(60_000_000).rem_euclid(60)
    }
    pub fn seconds_until(self, t: Time) -> i64 {
        (t.0 - self.0) / 1_000_000
    }
    pub fn iso<'a>(self, cx: &Ctx<'a>) -> &'a str {
        let s = self.0.rem_euclid(86_400_000_000) / 1_000_000;
        let mut o = cx.buf();
        self.date().text(&mut o);
        let _ = write!(o, "T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60);
        o.into_bump_str()
    }
}

/// A calendar day, as days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(pub i64);

impl Date {
    pub fn civil(self) -> (i64, i64, i64) {
        civil(self.0)
    }
    /// Monday is 1, Sunday is 7.
    pub fn weekday(self) -> i64 {
        (self.0 + 3).rem_euclid(7) + 1
    }
    pub fn plus_days(self, n: i64) -> Date {
        Date(self.0 + n)
    }
    /// The same day of another month, or its last day if it is shorter.
    pub fn plus_months(self, n: i64) -> Date {
        let (y, m, d) = self.civil();
        let months = y * 12 + m - 1 + n;
        let (y, m) = (months.div_euclid(12), months.rem_euclid(12) + 1);
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        Date((days(y, m, 1) + d - 1).min(days(ny, nm, 1) - 1))
    }
    pub fn days_until(self, d: Date) -> i64 {
        d.0 - self.0
    }
    /// Midnight UTC at the start of the day.
    pub fn start(self) -> Time {
        Time(self.0 * 86_400_000_000)
    }
}

/// Exactly `2026-01-31`, and only days that exist.
pub fn parse_date(s: &str) -> Option<Date> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() != 10 || !b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() }) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| b[r].iter().fold(0, |n, c| n * 10 + i64::from(c - b'0'));
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let ok = y >= 1 && (1..=12).contains(&m) && d >= 1;
    ok.then(|| Date(days(y, m, d))).filter(|x| x.civil() == (y, m, d))
}

/// The opposite of `civil`.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

// ---- output -----------------------------------------------------------------

pub fn esc(o: &mut Buf, s: &str) {
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        let r = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        o.push_str(&s[from..i]);
        o.push_str(r);
        from = i + 1;
    }
    o.push_str(&s[from..]);
}

fn percent(o: &mut Buf, s: &str) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            let _ = write!(o, "%{b:02X}");
        }
    }
}

/// Writes a value as plain text, as escaped HTML, or as one URL component.
pub trait Put {
    fn text(&self, o: &mut Buf);
    fn html(&self, o: &mut Buf) {
        self.text(o)
    }
    fn url(&self, o: &mut Buf) {
        self.text(o)
    }
}
impl Put for &str {
    fn text(&self, o: &mut Buf) {
        o.push_str(self)
    }
    fn html(&self, o: &mut Buf) {
        esc(o, self)
    }
    fn url(&self, o: &mut Buf) {
        percent(o, self)
    }
}
impl Put for i64 {
    fn text(&self, o: &mut Buf) {
        o.push_str(itoa::Buffer::new().format(*self))
    }
}
impl Put for f64 {
    fn text(&self, o: &mut Buf) {
        let _ = write!(o, "{self}");
    }
}
impl Put for Date {
    fn text(&self, o: &mut Buf) {
        let (y, m, d) = self.civil();
        let _ = write!(o, "{y:04}-{m:02}-{d:02}");
    }
}
/// An address written into an attribute. Not usable as page text.
pub fn put_url(o: &mut Buf, u: Url) {
    esc(o, u.0)
}

pub trait ToJson {
    fn json(&self, o: &mut Buf);
}
impl ToJson for &str {
    fn json(&self, o: &mut Buf) {
        o.push('"');
        for c in self.chars() {
            match c {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                // Also escape markup so JSON is inert if a browser sniffs it.
                '<' | '>' | '&' | '\u{2028}' | '\u{2029}' | '\0'..='\x1f' => {
                    let _ = write!(o, "\\u{:04x}", c as u32);
                }
                _ => o.push(c),
            }
        }
        o.push('"');
    }
}
impl ToJson for i64 {
    fn json(&self, o: &mut Buf) {
        self.text(o)
    }
}
impl ToJson for f64 {
    fn json(&self, o: &mut Buf) {
        if self.is_finite() {
            self.text(o)
        } else {
            o.push_str("null")
        }
    }
}
impl ToJson for bool {
    fn json(&self, o: &mut Buf) {
        o.push_str(if *self { "true" } else { "false" })
    }
}
impl ToJson for Time {
    fn json(&self, o: &mut Buf) {
        let _ = write!(o, "{}", self.0 / 1_000_000);
    }
}
impl ToJson for Date {
    fn json(&self, o: &mut Buf) {
        o.push('"');
        self.text(o);
        o.push('"');
    }
}
impl ToJson for Url<'_> {
    fn json(&self, o: &mut Buf) {
        self.0.json(o)
    }
}
impl<T: ToJson> ToJson for Option<T> {
    fn json(&self, o: &mut Buf) {
        match self {
            Some(v) => v.json(o),
            None => o.push_str("null"),
        }
    }
}
impl<T: ToJson> ToJson for &[T] {
    fn json(&self, o: &mut Buf) {
        o.push('[');
        for (i, v) in self.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            v.json(o);
        }
        o.push(']');
    }
}

pub fn json<'a, T: ToJson>(cx: &Ctx<'a>, v: T) -> Reply<'a> {
    let mut o = cx.buf();
    v.json(&mut o);
    Reply::Json(o.into_bump_str())
}

pub fn page<'a>(cx: &Ctx<'a>, style: &str, title: &str, body: Html) -> Reply<'a> {
    let mut o = Buf::with_capacity_in(body.0.len() + 512, cx.arena);
    o.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>");
    esc(&mut o, title);
    o.push_str("</title>");
    o.push_str(style);
    o.push_str("</head><body>");
    o.push_str(body.0);
    o.push_str("</body></html>");
    Reply::Page(o.into_bump_str())
}

// ---- text helpers -----------------------------------------------------------

pub fn parse_url(s: &str) -> Option<Url<'_>> {
    let s = s.trim();
    if s.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let local = s.starts_with('/') && !s.starts_with("//");
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    let web = lower.starts_with("https://") || lower.starts_with("http://");
    (local || web).then_some(Url(s))
}

pub fn lower<'a>(cx: &Ctx<'a>, s: &str) -> &'a str {
    let mut o = cx.buf();
    s.chars().flat_map(char::to_lowercase).for_each(|c| o.push(c));
    o.into_bump_str()
}
pub fn upper<'a>(cx: &Ctx<'a>, s: &str) -> &'a str {
    let mut o = cx.buf();
    s.chars().flat_map(char::to_uppercase).for_each(|c| o.push(c));
    o.into_bump_str()
}
pub fn replace<'a>(cx: &Ctx<'a>, s: &str, from: &str, to: &str) -> &'a str {
    if from.is_empty() {
        return cx.arena.alloc_str(s);
    }
    let mut o = cx.buf();
    let mut last = 0;
    for (i, m) in s.match_indices(from) {
        o.push_str(&s[last..i]);
        o.push_str(to);
        last = i + m.len();
    }
    o.push_str(&s[last..]);
    o.into_bump_str()
}
/// First `n` characters.
pub fn first_chars(s: &str, n: i64) -> &str {
    match s.char_indices().nth(n.max(0) as usize) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}
pub fn split<'a>(cx: &Ctx<'a>, s: &'a str, by: &str) -> &'a [&'a str] {
    let mut l = cx.list();
    if by.is_empty() {
        l.push(s);
    } else {
        s.split(by).for_each(|p| l.push(p));
    }
    l.into_bump_slice()
}
pub fn join<'a>(cx: &Ctx<'a>, l: &[&str], by: &str) -> &'a str {
    let mut o = cx.buf();
    for (i, s) in l.iter().enumerate() {
        if i > 0 {
            o.push_str(by);
        }
        o.push_str(s);
    }
    o.into_bump_str()
}
pub fn get<T: Copy>(l: &[T], i: i64) -> Option<T> {
    l.get(usize::try_from(i).ok()?).copied()
}
pub fn take<T>(l: &[T], n: i64) -> &[T] {
    &l[..l.len().min(n.max(0) as usize)]
}

pub fn concat<'a, T: Copy>(cx: &Ctx<'a>, a: &[T], b: &[T]) -> &'a [T] {
    let mut l = List::with_capacity_in(a.len() + b.len(), cx.arena);
    l.extend_from_slice_copy(a);
    l.extend_from_slice_copy(b);
    l.into_bump_slice()
}

/// How values sort. Like in the database, `none` comes last.
pub trait Order {
    fn order(&self, other: &Self) -> Ordering;
}
macro_rules! ord {
    ($($t:ty),*) => { $(impl Order for $t { fn order(&self, o: &Self) -> Ordering { self.cmp(o) } })* };
}
ord!(i64, bool, &str, Time, Date);
impl Order for f64 {
    fn order(&self, o: &Self) -> Ordering {
        self.total_cmp(o)
    }
}
impl<T: Order> Order for Option<T> {
    fn order(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Some(a), Some(b)) => a.order(b),
            _ => self.is_none().cmp(&o.is_none()),
        }
    }
}
/// Sorts by the keys and keeps the values. Equal keys keep their order.
pub fn ordered<'a, K, T: Copy>(cx: &Ctx<'a>, mut l: List<'a, (K, T)>, by: impl Fn(&K, &K) -> Ordering) -> &'a [T] {
    l.sort_by(|a, b| by(&a.0, &b.0));
    let mut out = List::with_capacity_in(l.len(), cx.arena);
    out.extend(l.iter().map(|x| x.1));
    out.into_bump_slice()
}
pub fn lowest<T: Order + Copy>(l: &[T]) -> Option<T> {
    l.iter().copied().min_by(|a, b| a.order(b))
}
pub fn highest<T: Order + Copy>(l: &[T]) -> Option<T> {
    l.iter().copied().max_by(|a, b| a.order(b))
}

// ---- input ------------------------------------------------------------------

/// Percent-decodes into the arena. `None` if the result is not UTF-8.
pub(crate) fn decode<'a>(arena: &'a Bump, s: &'a str, plus: bool) -> Option<&'a str> {
    if !s.bytes().any(|b| b == b'%' || (plus && b == b'+')) {
        return Some(s);
    }
    let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
    let src = s.as_bytes();
    let mut out = crate::List::with_capacity_in(src.len(), arena);
    let mut i = 0;
    while i < src.len() {
        match src[i] {
            b'+' if plus => out.push(b' '),
            b'%' => {
                out.push((hex(src.get(i + 1))? * 16 + hex(src.get(i + 2))?) as u8);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    std::str::from_utf8(out.into_bump_slice()).ok()
}

pub type Fields<'a> = &'a [(&'a str, &'a str)];

fn pairs<'a>(cx: &Ctx<'a>, s: &'a str) -> Result<Fields<'a>, Stop> {
    let bad = || Stop::Invalid("The input is not valid text.".into());
    let mut out = cx.list();
    for p in s.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        let k = decode(cx.arena, k, true).ok_or_else(bad)?;
        out.push((k, decode(cx.arena, v, true).ok_or_else(bad)?));
    }
    Ok(out.into_bump_slice())
}

impl<'a> Ctx<'a> {
    fn body_as(&self, kind: &str) -> Result<&'a str, Stop> {
        let ct = self.req.header("content-type").unwrap_or("");
        if !ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(kind) {
            return Err(Stop::Invalid(format!("Expected {kind}.")));
        }
        std::str::from_utf8(&self.req.body)
            .map_err(|_| Stop::Invalid("The input is not valid text.".into()))
    }
    pub fn query(&self) -> Result<Fields<'a>, Stop> {
        pairs(self, self.req.parts.uri.query().unwrap_or(""))
    }
    pub fn form(&self) -> Result<Fields<'a>, Stop> {
        pairs(self, self.body_as("application/x-www-form-urlencoded")?)
    }
    /// A flat JSON object, read through the same field checks as a form.
    pub fn json_body(&self) -> Result<Fields<'a>, Stop> {
        use serde_json::Value as V;
        let bad = |m: &str| Stop::Invalid(m.into());
        let text = self.body_as("application/json")?;
        let V::Object(map) = serde_json::from_str(text).map_err(|_| bad("Invalid JSON."))? else {
            return Err(bad("Expected a JSON object."));
        };
        let mut out = self.list();
        for (k, v) in map {
            let v = match v {
                V::Null => continue,
                V::String(s) => s,
                V::Bool(b) => b.to_string(),
                V::Number(n) => n.to_string(),
                _ => return Err(bad("Nested JSON is not supported.")),
            };
            out.push((&*self.arena.alloc_str(&k), &*self.arena.alloc_str(&v)));
        }
        Ok(out.into_bump_slice())
    }
}

pub fn field<'a>(f: Fields<'a>, name: &str) -> Option<&'a str> {
    f.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}
pub fn need<'a>(v: Option<&'a str>, name: &str) -> Result<&'a str, Stop> {
    v.ok_or_else(|| Stop::Invalid(format!("{name} is required.")))
}
pub fn filled(v: Option<&str>) -> Option<&str> {
    v.filter(|s| !s.trim().is_empty())
}
pub fn check_len(s: &str, name: &str, min: i64, max: i64) -> Result<(), Stop> {
    // Postgres text cannot hold NUL, so refuse it here with a clear message.
    if s.contains('\0') {
        return Err(Stop::Invalid(format!("{name} contains an invalid character.")));
    }
    let n = s.chars().count() as i64;
    if n < min {
        return Err(Stop::Invalid(format!("{name} must be at least {min} characters.")));
    }
    if n > max {
        return Err(Stop::Invalid(format!("{name} must be at most {max} characters.")));
    }
    Ok(())
}
pub fn in_text<'a>(s: &'a str, name: &str, min: i64, max: i64) -> Result<&'a str, Stop> {
    check_len(s, name, min, max)?;
    Ok(s)
}
pub fn in_secret<'a>(s: &'a str, name: &str, min: i64, max: i64) -> Result<Secret<'a>, Stop> {
    check_len(s, name, min, max)?;
    Ok(Secret(s))
}
pub fn check_range(n: i64, name: &str, min: i64, max: i64) -> Result<i64, Stop> {
    if n < min || n > max {
        return Err(Stop::Invalid(format!("{name} must be between {min} and {max}.")));
    }
    Ok(n)
}
pub fn in_int(s: &str, name: &str, min: i64, max: i64) -> Result<i64, Stop> {
    let n = s.trim().parse().map_err(|_| Stop::Invalid(format!("{name} must be a whole number.")))?;
    check_range(n, name, min, max)
}
pub fn in_float(s: &str, name: &str) -> Result<f64, Stop> {
    let n: Option<f64> = s.trim().parse().ok();
    n.filter(|n| n.is_finite()).ok_or_else(|| Stop::Invalid(format!("{name} must be a number.")))
}
pub fn in_bool(v: Option<&str>) -> bool {
    matches!(v, Some("on" | "true" | "1"))
}
pub fn in_email<'a>(cx: &Ctx<'a>, s: &str, name: &str) -> Result<&'a str, Stop> {
    let s = lower(cx, s.trim());
    let ok = s.len() <= 254
        && !s.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"',;:\\()[]".contains(c))
        && s.split_once('@').is_some_and(|(a, b)| {
            !a.is_empty() && !b.contains('@') && b.contains('.') && !b.starts_with('.') && !b.ends_with('.')
        });
    if ok {
        Ok(s)
    } else {
        Err(Stop::Invalid(format!("{name} must be a valid email address.")))
    }
}
pub fn in_date(s: &str, name: &str) -> Result<Date, Stop> {
    parse_date(s).ok_or_else(|| Stop::Invalid(format!("{name} must be a date, like 2026-01-31.")))
}
pub fn in_enum<T>(v: Option<T>, name: &str) -> Result<T, Stop> {
    v.ok_or_else(|| Stop::Invalid(format!("{name} is not one of the choices.")))
}
