//! What visitors send, turned into the types of the program. What does not fit
//! is refused with a message that says where it is.
use crate::{parse, parse_date, parse_language, parse_time_of_day, parse_zone, Buf, Choice, Ctx, Date, Decimal, Language, List, Secret, Stop, TimeOfDay, Zone};
use bumpalo::Bump;
use std::fmt;

/// What is wrong with a value, and where it is, like `items[2].amount`.
#[derive(Debug)]
pub struct Bad {
    /// `None` if the input as a whole makes no sense.
    pub(crate) place: Option<String>,
    pub(crate) what: String,
}
pub(crate) fn bad(what: impl Into<String>) -> Bad {
    Bad { place: Some(String::new()), what: what.into() }
}
impl Bad {
    fn inside(mut self, name: &str) -> Bad {
        if let Some(p) = &mut self.place {
            let dot = if p.is_empty() || p.starts_with('[') { "" } else { "." };
            p.insert_str(0, &format!("{name}{dot}"));
        }
        self
    }
    /// For the item with this number in a list, counted from 0.
    pub(crate) fn nth(self, n: usize) -> Bad {
        self.inside(&format!("[{n}]"))
    }
}
impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.place.as_deref() {
            None => write!(f, "{}.", self.what),
            Some("") => write!(f, "The input {}.", self.what),
            Some(place) => write!(f, "{place} {}.", self.what),
        }
    }
}
impl From<Bad> for Stop {
    fn from(b: Bad) -> Stop {
        Stop::Invalid(b.to_string())
    }
}
/// Adds the name of the field that a problem is in.
pub fn at<T>(name: &str, r: Result<T, Bad>) -> Result<T, Bad> {
    r.map_err(|b| b.inside(name))
}

// ---- forms and addresses ----------------------------------------------------

/// Percent-decodes into the arena. `None` if the result is not UTF-8.
pub(crate) fn decode<'a>(arena: &'a Bump, s: &'a str, plus: bool) -> Option<&'a str> {
    if !s.bytes().any(|b| b == b'%' || (plus && b == b'+')) {
        return Some(s);
    }
    let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
    let src = s.as_bytes();
    let mut out = List::with_capacity_in(src.len(), arena);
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

impl<'a> Ctx<'a> {
    fn pairs(&self, s: &'a str) -> Result<Fields<'a>, Stop> {
        let bad = || Stop::Invalid("The input is not valid text.".into());
        let mut out = self.list();
        for p in s.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let k = decode(self.arena, k, true).ok_or_else(bad)?;
            out.push((k, decode(self.arena, v, true).ok_or_else(bad)?));
        }
        Ok(out.into_bump_slice())
    }
    pub(crate) fn body_as(&self, kind: &str) -> Result<&'a str, Stop> {
        let ct = self.req.header("content-type").unwrap_or("");
        if !ct.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(kind) {
            return Err(Stop::Invalid(format!("Expected {kind}.")));
        }
        std::str::from_utf8(&self.req.body)
            .map_err(|_| Stop::Invalid("The input is not valid text.".into()))
    }
    pub fn query(&self) -> Result<Fields<'a>, Stop> {
        self.pairs(self.req.parts.uri.query().unwrap_or(""))
    }
    pub fn form(&self) -> Result<Fields<'a>, Stop> {
        self.pairs(self.body_as("application/x-www-form-urlencoded")?)
    }
}

/// What a form can send: text or a file.
pub trait Given: Copy {
    fn filled(&self) -> bool;
}
impl Given for &str {
    fn filled(&self) -> bool {
        !self.trim().is_empty()
    }
}
/// The one value with this name. Of two, programs could disagree about which
/// one counts.
fn field<V: Given>(f: &[(&str, V)], name: &str) -> Result<Option<V>, Bad> {
    let mut all = f.iter().filter(|(k, _)| *k == name).map(|(_, v)| *v);
    let first = all.next();
    if all.next().is_some() { Err(bad("is given twice")) } else { Ok(first) }
}
/// The value of a field that has to be there.
pub fn need<V: Given, T>(f: &[(&str, V)], name: &str, read: impl FnOnce(V) -> Result<T, Bad>) -> Result<T, Bad> {
    at(name, field(f, name).and_then(|v| v.ok_or_else(|| bad("is required"))).and_then(read))
}
/// `None` if the field is missing or empty.
pub fn maybe<V: Given, T>(f: &[(&str, V)], name: &str, read: impl FnOnce(V) -> Result<T, Bad>) -> Result<Option<T>, Bad> {
    at(name, field(f, name).and_then(|v| v.filter(V::filled).map(read).transpose()))
}
/// Whether a checkbox is ticked. One that is not is left out.
pub fn ticked(f: Fields, name: &str) -> Result<bool, Bad> {
    at(name, field(f, name).and_then(|v| v.map_or(Ok(false), in_bool)))
}
/// Every value with this name, except the empty ones. Stops at the first one
/// too many, before it does work for thousands.
pub fn several<'a, V: Given, T>(arena: &'a Bump, f: &[(&str, V)], name: &str, max: i64, read: impl Fn(V) -> Result<T, Bad>) -> Result<&'a [T], Bad> {
    let mut out = List::new_in(arena);
    for (_, v) in f.iter().filter(|(k, v)| *k == name && v.filled()) {
        if out.len() as i64 >= max {
            return Err(too_many(max).inside(name));
        }
        out.push(read(*v).map_err(|b| b.nth(out.len()).inside(name))?);
    }
    Ok(out.into_bump_slice())
}

// ---- single values ----------------------------------------------------------

pub fn in_text(s: &str) -> Result<&str, Bad> {
    // Postgres text cannot hold NUL, so refuse it here with a clear message.
    if s.contains('\0') { Err(bad("contains an invalid character")) } else { Ok(s) }
}
pub fn in_secret(s: &str) -> Result<Secret<'_>, Bad> {
    in_text(s).map(Secret)
}
pub fn in_int(s: &str) -> Result<i64, Bad> {
    s.trim().parse().map_err(|_| bad("must be a whole number"))
}
pub(crate) fn positive(id: i64) -> Result<i64, Bad> {
    if id > 0 { Ok(id) } else { Err(bad("must be an id")) }
}
pub fn in_float(s: &str) -> Result<f64, Bad> {
    let n: Option<f64> = s.trim().parse().ok();
    n.filter(|n| n.is_finite()).ok_or_else(|| bad("must be a number"))
}
pub fn in_decimal<const N: u32>(s: &str) -> Result<Decimal<N>, Bad> {
    parse::decimal(s, N).map(Decimal).map_err(bad)
}
pub fn in_bool(s: &str) -> Result<bool, Bad> {
    parse::yes_or_no(s).ok_or_else(|| bad("must be true or false"))
}
pub fn in_email<'a>(arena: &'a Bump, s: &str) -> Result<&'a str, Bad> {
    let mut o = Buf::with_capacity_in(s.len(), arena);
    parse::small(s).for_each(|c| o.push(c));
    let mut s: &str = o.into_bump_str();
    if !s.is_ascii() {
        s = crate::address::known(s).map_or("", |s| arena.alloc_str(&s));
    }
    if parse::email(s) { Ok(s) } else { Err(bad("must be a valid email address")) }
}
pub fn in_date(s: &str) -> Result<Date, Bad> {
    parse_date(s).ok_or_else(|| bad("must be a date, like 2026-01-31"))
}
pub fn in_time_of_day(s: &str) -> Result<TimeOfDay, Bad> {
    parse_time_of_day(s).ok_or_else(|| bad("must be a time, like 14:30"))
}
pub fn in_zone(s: &str) -> Result<Zone, Bad> {
    parse_zone(s).ok_or_else(|| bad("must be a time zone, like Europe/Paris"))
}
pub fn in_language(s: &str) -> Result<Language, Bad> {
    parse_language(s).ok_or_else(|| bad("must be a language, like en"))
}
pub fn in_choice<T: Choice>(s: &str) -> Result<T, Bad> {
    T::parse(s).ok_or_else(|| bad("is not one of the choices"))
}

// ---- limits -----------------------------------------------------------------

fn plural(n: i64) -> &'static str {
    if n == 1 { "" } else { "s" }
}
pub fn check_len(s: &str, min: i64, max: i64) -> Result<(), Bad> {
    let n = s.chars().count() as i64;
    if n < min {
        return Err(bad(format!("must be at least {min} character{}", plural(min))));
    }
    if n > max {
        return Err(bad(format!("must be at most {max} character{}", plural(max))));
    }
    Ok(())
}
pub fn check_secret(s: Secret, min: i64, max: i64) -> Result<(), Bad> {
    check_len(s.0, min, max)
}
pub fn check_range<T: PartialOrd + fmt::Display>(n: T, min: Option<T>, max: Option<T>) -> Result<(), Bad> {
    if let Some(m) = min.filter(|m| n < *m) {
        return Err(bad(format!("must be at least {m}")));
    }
    if let Some(m) = max.filter(|m| n > *m) {
        return Err(bad(format!("must be at most {m}")));
    }
    Ok(())
}
pub fn check_count<T>(l: &[T], min: i64, max: i64) -> Result<(), Bad> {
    let n = l.len() as i64;
    if n < min {
        return Err(bad(format!("needs at least {min} value{}", plural(min))));
    }
    if n > max {
        return Err(too_many(max));
    }
    Ok(())
}
pub(crate) fn too_many(max: i64) -> Bad {
    bad(format!("can have at most {max} value{}", plural(max)))
}
pub fn check_each<T: Copy>(l: &[T], check: impl Fn(T) -> Result<(), Bad>) -> Result<(), Bad> {
    l.iter().enumerate().try_for_each(|(i, v)| check(*v).map_err(|b| b.nth(i)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::{grows_evenly, Chance};
    use crate::testing;

    /// What every type makes of a value. None of them may crash, and what comes out has to be right.
    fn read_all(cx: &Ctx, s: &str) {
        _ = (in_int(s), in_float(s), in_decimal::<2>(s), in_decimal::<0>(s), in_bool(s), in_date(s), in_time_of_day(s), in_zone(s), in_language(s), crate::parse_url(s));
        assert!(in_text(s).is_ok() != s.contains('\0'));
        if let Ok(address) = in_email(cx.arena, s) {
            assert!(parse::email(address) && !address.contains(['\r', '\n', ' ', '<', '>', '\0']), "{address:?}");
        }
        assert!(in_float(s).is_ok_and(f64::is_finite) || in_float(s).is_err());
    }

    #[test]
    fn damaged_forms() {
        let good = "title=A+caf%C3%A9&n=-12&mail=Ann%40Example.com&day=2026-02-28&at=14%3A30&price=12.50&tag=a&tag=b&on=on&url=https%3A%2F%2Fa.b%2F%3Fx%3D1&zone=Europe%2FParis&empty=&&alone";
        let pieces = ["%", "%0", "%00", "%ff", "%zz", "+", "&", "=", "%E2%80%AE", "\u{e9}", "99999999999999999999", "1e999", "-0", "24:00", "@", "xn--", "%F0%9F%98%80", "0000-00-00", "tag=c"];
        let mut chance = Chance::new(4);
        let mut read = 0;
        for _ in 0..20_000 {
            let body = chance.damage_text(good, &pieces);
            testing(|cx| {
                let body: &str = cx.arena.alloc_str(&body);
                let Ok(fields) = cx.pairs(body) else { return };
                read += 1;
                assert!(fields.len() <= body.matches('&').count() + 1);
                for (name, value) in fields {
                    // Each has it once, or is refused.
                    let once = fields.iter().filter(|f| f.0 == *name).count() == 1;
                    assert_eq!(need(fields, name, |v| Ok(v == *value)).ok(), once.then_some(true));
                    assert_eq!(several(cx.arena, fields, name, 1, in_text).is_err(), fields.iter().filter(|f| f.0 == *name && f.1.filled()).count() > 1 || fields.iter().any(|f| f.0 == *name && f.1.filled() && f.1.contains('\0')));
                    read_all(cx, value);
                }
                // Written again, it says the same.
                let mut again = cx.buf();
                for (name, value) in fields {
                    crate::value::percent(&mut again, name);
                    again.push('=');
                    crate::value::percent(&mut again, value);
                    again.push('&');
                }
                assert_eq!(cx.pairs(again.into_bump_str()).ok(), Some(fields), "{body:?}");
            });
        }
        assert!(read > 5_000, "{read}");
    }

    #[test]
    fn long_forms() {
        for (what, one) in [("fields", "a=1&"), ("empty ones", "&"), ("signs", "%C3%A9"), ("spaces", "+"), ("names", "%61%62"), ("equals", "=")] {
            grows_evenly(what, 4_000, |n| one.repeat(n), |s| testing(|cx| {
                let fields = cx.pairs(cx.arena.alloc_str(s)).unwrap();
                _ = (need(fields, "a", in_text), several(cx.arena, fields, "a", 5, in_text));
                fields.iter().take(1).for_each(|f| read_all(cx, f.0));
            }));
        }
        for (what, one) in [("digits", "9"), ("zeros", "0"), ("dots", "."), ("letters", "\u{e9}"), ("places", "a@"), ("parts", "a."), ("dashes", "-")] {
            grows_evenly(what, 4_000, |n| one.repeat(n), |s| testing(|cx| read_all(cx, s)));
        }
        for (what, one) in [("stars", "*"), ("two stars", "**a"), ("links", "[a]("), ("brackets", "["), ("code", "`a"), ("backslashes", "\\"), ("lines", "- a\n"), ("quotes", "> *\n"), ("fences", "```\n")] {
            grows_evenly(what, 2_000, |n| one.repeat(n), |s| testing(|cx| _ = crate::markup(cx, s)));
        }
    }
}
