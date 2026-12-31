//! JSON: written from any value, and read straight into the types of a program.
use crate::input::{at, bad, in_email, in_time_of_day, too_many, Bad};
use crate::key::{in_id, Key};
use crate::{parse, Buf, Choice, Ctx, Date, DbRow, Decimal, Kind, Language, List, Put, Reply, Stop, Time, TimeOfDay, Url, Zone};
use bumpalo::Bump;
use bytes::{BufMut, BytesMut};
use std::error::Error;
use std::fmt::Write;
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};

// ---- writing ----------------------------------------------------------------

pub trait ToJson {
    /// `exact` keeps fractions of a second. Others get whole ones.
    fn json(&self, o: &mut Buf, exact: bool);
}
pub fn json<'a, T: ToJson>(cx: &Ctx<'a>, v: T) -> Reply<'a> {
    let mut o = cx.buf();
    v.json(&mut o, false);
    Reply { status: 200, kind: Kind::Json, text: o.into_bump_str() }
}

/// The same inside of an attribute.
pub fn put_json<T: ToJson>(cx: &Ctx, to: &mut Buf, v: T) {
    let mut o = cx.buf();
    v.json(&mut o, false);
    crate::esc(to, &o);
}

/// Only for a script in a cage, which shows it.
impl ToJson for crate::Html<'_> {
    fn json(&self, o: &mut Buf, sorted: bool) {
        self.0.json(o, sorted);
    }
}
impl ToJson for &str {
    fn json(&self, o: &mut Buf, _: bool) {
        o.push('"');
        let mut from = 0;
        for (i, b) in self.bytes().enumerate() {
            // Also escapes markup, so JSON is inert if a browser sniffs it.
            let (text, len) = match b {
                b'"' => ("\\\"", 1),
                b'\\' => ("\\\\", 1),
                b'\n' => ("\\n", 1),
                b'\r' => ("\\r", 1),
                b'\t' => ("\\t", 1),
                b'<' => ("\\u003c", 1),
                b'>' => ("\\u003e", 1),
                b'&' => ("\\u0026", 1),
                0xe2 if self[i..].starts_with('\u{2028}') => ("\\u2028", 3),
                0xe2 if self[i..].starts_with('\u{2029}') => ("\\u2029", 3),
                0..=0x1f => ("", 1),
                _ => continue,
            };
            o.push_str(&self[from..i]);
            o.push_str(text);
            if text.is_empty() {
                let _ = write!(o, "\\u{b:04x}");
            }
            from = i + len;
        }
        o.push_str(&self[from..]);
        o.push('"');
    }
}
impl ToJson for i64 {
    fn json(&self, o: &mut Buf, _: bool) {
        self.text(o)
    }
}
impl ToJson for f64 {
    fn json(&self, o: &mut Buf, _: bool) {
        if self.is_finite() {
            self.text(o)
        } else {
            o.push_str("null")
        }
    }
}
impl ToJson for bool {
    fn json(&self, o: &mut Buf, _: bool) {
        o.push_str(if *self { "true" } else { "false" })
    }
}
impl ToJson for Time {
    fn json(&self, o: &mut Buf, exact: bool) {
        let _ = match self.0 % 1_000_000 {
            part if exact && part != 0 => write!(o, "{}", Decimal::<6>(self.0.into())),
            _ => write!(o, "{}", self.0.div_euclid(1_000_000)),
        };
    }
}
/// For values whose text has nothing to escape.
pub(crate) fn quoted(v: &impl Put, o: &mut Buf) {
    o.push('"');
    v.text(o);
    o.push('"');
}
impl ToJson for Date {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl ToJson for TimeOfDay {
    fn json(&self, o: &mut Buf, exact: bool) {
        match self.0 % 1_000_000 {
            part if exact && part != 0 => _ = write!(o, "\"{:02}:{:02}:{:02}.{part:06}\"", self.hour(), self.minute(), self.0 / 1_000_000 % 60),
            _ => quoted(self, o),
        }
    }
}
impl ToJson for Zone {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl ToJson for Language {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl<T: Choice> ToJson for T {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl ToJson for Url<'_> {
    fn json(&self, o: &mut Buf, exact: bool) {
        self.0.json(o, exact)
    }
}
impl<T: ToJson> ToJson for Option<T> {
    fn json(&self, o: &mut Buf, exact: bool) {
        match self {
            Some(v) => v.json(o, exact),
            None => o.push_str("null"),
        }
    }
}
impl<T: ToJson> ToJson for &[T] {
    fn json(&self, o: &mut Buf, exact: bool) {
        o.push('[');
        for (i, v) in self.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            v.json(o, exact);
        }
        o.push(']');
    }
}

// ---- reading ----------------------------------------------------------------

/// Goes through JSON text once. The program says what it expects next, so
/// nothing is built that is not wanted.
pub struct Json<'a> {
    pub arena: &'a Bump,
    src: &'a str,
    /// Always between two characters.
    pos: usize,
    /// Inside how many values that nobody asked for.
    depth: usize,
    /// It comes from a visitor, so lists stop at their limit, and times are
    /// whole seconds.
    outside: bool,
}

/// How deep a value that nobody asked for may go.
const MAX_DEPTH: usize = 64;

type Read<T> = Result<T, Bad>;

impl<'a> Json<'a> {
    pub(crate) fn read<T>(arena: &'a Bump, src: &'a str, outside: bool, read: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        let mut j = Json { arena, src, pos: 0, depth: 0, outside };
        let v = read(&mut j)?;
        if j.peek().is_some() { j.broken() } else { Ok(v) }
    }

    /// The next byte that is not space.
    fn peek(&mut self) -> Option<u8> {
        let b = self.src.as_bytes();
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = b.get(self.pos) {
            self.pos += 1;
        }
        b.get(self.pos).copied()
    }
    fn eat(&mut self, word: &str) -> bool {
        self.peek();
        let yes = self.src[self.pos..].starts_with(word);
        if yes {
            self.pos += word.len();
        }
        yes
    }
    fn broken<T>(&self) -> Read<T> {
        let n = self.src[..self.pos].chars().count() + 1;
        Err(Bad { place: None, what: format!("This is not valid JSON, from character {n}") })
    }
    /// The next value is of another kind, if there is one at all.
    fn wrong<T>(&mut self, what: &str) -> Read<T> {
        self.skip()?;
        Err(bad(what))
    }

    pub fn text(&mut self) -> Read<&'a str> {
        if self.eat("\"") { self.string() } else { self.wrong("must be text") }
    }
    /// The rest of a string, after its opening quote.
    fn string(&mut self) -> Read<&'a str> {
        let mut out: Option<Buf<'a>> = None;
        loop {
            let rest = &self.src[self.pos..];
            // These are never inside a longer character.
            let Some(n) = rest.bytes().position(|b| matches!(b, b'"' | b'\\' | 0..=0x1f)) else {
                self.pos = self.src.len();
                return self.broken();
            };
            self.pos += n;
            match rest.as_bytes()[n] {
                b'"' => {
                    self.pos += 1;
                    return Ok(match out {
                        None => &rest[..n],
                        Some(mut o) => {
                            o.push_str(&rest[..n]);
                            o.into_bump_str()
                        }
                    });
                }
                b'\\' => {
                    let o = out.get_or_insert_with(|| Buf::new_in(self.arena));
                    o.push_str(&rest[..n]);
                    let c = self.escape()?;
                    out.as_mut().unwrap().push(c);
                }
                _ => return self.broken(),
            }
        }
    }
    fn escape(&mut self) -> Read<char> {
        let c = match self.src.as_bytes().get(self.pos + 1) {
            Some(b'n') => '\n',
            Some(b't') => '\t',
            Some(b'r') => '\r',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b @ (b'"' | b'\\' | b'/')) => *b as char,
            Some(b'u') => {
                let hex = |at: usize| {
                    let d = self.src.get(at..at + 4).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
                    d.and_then(|d| u32::from_str_radix(d, 16).ok())
                };
                let (first, next) = (hex(self.pos + 2), self.pos + 6);
                // Characters beyond the first 65,536 are written as two halves.
                let half = first.filter(|c| (0xd800..0xdc00).contains(c) && self.src[next..].starts_with("\\u"));
                let other = half.and_then(|_| hex(next + 2)).filter(|c| (0xdc00..0xe000).contains(c));
                let (code, len) = match (half, other) {
                    (Some(a), Some(b)) => (Some(0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00)), 12),
                    _ => (first, 6),
                };
                let Some(c) = code.and_then(char::from_u32) else { return self.broken() };
                self.pos += len;
                return Ok(c);
            }
            _ => return self.broken(),
        };
        self.pos += 2;
        Ok(c)
    }

    /// A number the way it is written, so that none of its digits get lost.
    pub fn number(&mut self) -> Read<&'a str> {
        if !matches!(self.peek(), Some(b'-' | b'0'..=b'9')) {
            return self.wrong("must be a number");
        }
        let b = self.src.as_bytes();
        let digits = |from: usize| from + b[from..].iter().take_while(|b| b.is_ascii_digit()).count();
        let whole = self.pos + usize::from(b[self.pos] == b'-');
        let mut end = digits(whole);
        // No zeros in front.
        let mut ok = end > whole && (b[whole] != b'0' || end == whole + 1);
        if b.get(end) == Some(&b'.') {
            let from = end + 1;
            end = digits(from);
            ok &= end > from;
        }
        if let Some(b'e' | b'E') = b.get(end) {
            let from = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
            end = digits(from);
            ok &= end > from;
        }
        if !ok {
            return self.broken();
        }
        let text = &self.src[self.pos..end];
        self.pos = end;
        Ok(text)
    }
    /// `5.0` is a whole number too, because JSON has only one kind of number.
    pub fn int(&mut self) -> Read<i64> {
        let n = parse::decimal(self.number()?, 0).ok().and_then(|n| n.try_into().ok());
        n.ok_or_else(|| bad("must be a whole number"))
    }
    /// Others often give an id back as text, because many programs round numbers
    /// that are large.
    pub fn id<K: Key<'a>>(&mut self) -> Read<K> {
        if self.peek() == Some(b'"') { in_id(self.text()?) } else { self.int().and_then(K::number) }
    }
    /// Seconds since 1970.
    pub fn time(&mut self) -> Read<Time> {
        let n = if self.outside { i128::from(self.int()?) * 1_000_000 } else { parse::decimal(self.number()?, 6).map_err(bad)? };
        let years = parse::days(1, 1, 1) * 86_400_000_000..parse::days(10_000, 1, 1) * 86_400_000_000;
        let n = i64::try_from(n).ok().filter(|n| years.contains(n));
        n.map(Time).ok_or_else(|| bad("must be a time, in seconds since 1970"))
    }
    pub fn time_of_day(&mut self) -> Read<TimeOfDay> {
        let s = self.text()?;
        let (clock, part) = s.split_at(s.find('.').filter(|_| !self.outside).unwrap_or(s.len()));
        let part = if part.is_empty() { 0 } else { parse::decimal(part, 6).map_err(bad)? as i64 };
        in_time_of_day(clock).map(|t| TimeOfDay(t.0 + part))
    }
    pub fn email(&mut self) -> Read<&'a str> {
        let s = self.text()?;
        if self.outside { in_email(self.arena, s) } else { Ok(s) }
    }
    /// For exact numbers, which not every program can send as a number.
    pub fn number_or_text(&mut self) -> Read<&'a str> {
        if self.eat("\"") { self.string() } else { self.number() }
    }
    pub fn bool(&mut self) -> Read<bool> {
        if self.eat("true") {
            Ok(true)
        } else if self.eat("false") {
            Ok(false)
        } else {
            self.wrong("must be true or false")
        }
    }
    pub fn list<T>(&mut self, max: i64, read: impl Fn(&mut Self) -> Read<T>) -> Read<&'a [T]> {
        if !self.eat("[") {
            return self.wrong("must be a list");
        }
        let mut out = List::new_in(self.arena);
        if self.eat("]") {
            return Ok(out.into_bump_slice());
        }
        loop {
            if self.outside && out.len() as i64 >= max {
                return Err(too_many(max));
            }
            out.push(read(self).map_err(|b| b.nth(out.len()))?);
            if self.eat("]") {
                return Ok(out.into_bump_slice());
            }
            if !self.eat(",") {
                return self.broken();
            }
        }
    }
    /// Calls `member` with each name. It has to read the value or skip it.
    pub fn object(&mut self, mut member: impl FnMut(&mut Self, &str) -> Read<()>) -> Read<()> {
        if !self.eat("{") {
            return self.wrong("must be an object");
        }
        if self.eat("}") {
            return Ok(());
        }
        loop {
            if !self.eat("\"") {
                return self.broken();
            }
            let name = self.string()?;
            if !self.eat(":") {
                return self.broken();
            }
            member(self, name)?;
            if self.eat("}") {
                return Ok(());
            }
            if !self.eat(",") {
                return self.broken();
            }
        }
    }
    /// Reads one member of an object into its place. `null` means the same as
    /// leaving it out.
    pub fn member<T>(&mut self, place: &mut Option<Option<T>>, name: &str, read: impl FnOnce(&mut Self) -> Read<T>) -> Read<()> {
        let v = if self.eat("null") { None } else { Some(at(name, read(self))?) };
        // Two programs could disagree about which one counts.
        if place.replace(v).is_some() { at(name, Err(bad("is given twice"))) } else { Ok(()) }
    }
    /// Goes past a value of any kind.
    pub fn skip(&mut self) -> Read<()> {
        if self.depth == MAX_DEPTH {
            return Err(Bad { place: None, what: "This JSON is nested too deeply".into() });
        }
        self.depth += 1;
        match self.peek() {
            Some(b'{') => self.object(|j, _| j.skip())?,
            Some(b'[') => _ = self.list(i64::MAX, Self::skip)?,
            Some(b'"') => _ = self.text()?,
            Some(b'-' | b'0'..=b'9') => _ = self.number()?,
            _ if ["true", "false", "null"].iter().any(|w| self.eat(w)) => {}
            _ => return self.broken(),
        }
        self.depth -= 1;
        Ok(())
    }
}

/// A member that has to be there.
pub fn given<T>(name: &str, v: Option<Option<T>>) -> Read<T> {
    v.flatten().ok_or_else(|| bad("is required")).or_else(|b| at(name, Err(b)))
}

impl<'a> Ctx<'a> {
    pub fn json_body<T>(&self, read: impl FnOnce(&mut Json<'a>) -> Read<T>) -> Result<T, Stop> {
        Ok(Json::read(self.arena, self.body_as("application/json")?, true, read)?)
    }
}

// ---- database ---------------------------------------------------------------

/// JSON text on its way to or from a `jsonb` column.
#[derive(Debug)]
pub struct Saved<'a>(pub(crate) &'a str);

pub fn save<'a, T: ToJson>(cx: &Ctx<'a>, v: T) -> Saved<'a> {
    let mut o = cx.buf();
    v.json(&mut o, true);
    Saved(o.into_bump_str())
}
pub fn save_opt<'a, T: ToJson>(cx: &Ctx<'a>, v: Option<T>) -> Option<Saved<'a>> {
    v.map(|v| save(cx, v))
}
/// The database checks that what it stores fits the type, see `schema`.
pub fn col_json<'a, T>(arena: &'a Bump, r: &DbRow, i: usize, read: impl FnOnce(&mut Json<'a>) -> Read<T>) -> Option<T> {
    let Saved(s) = r.get::<_, Option<Saved>>(i)?;
    Some(Json::read(arena, arena.alloc_str(s), false, read).unwrap_or_else(|b| panic!("saved JSON does not fit its type: {b}")))
}

/// Postgres puts a version number before the text.
impl ToSql for Saved<'_> {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        out.put_u8(1);
        out.put_slice(self.0.as_bytes());
        Ok(IsNull::No)
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::JSONB
    }
    to_sql_checked!();
}
impl<'r> FromSql<'r> for Saved<'r> {
    fn from_sql(_: &Type, raw: &'r [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        match raw.split_first() {
            Some((1, text)) => Ok(Saved(std::str::from_utf8(text)?)),
            _ => Err("unknown version of jsonb".into()),
        }
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::JSONB
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Reads anything and writes it again, in the simplest form.
    fn anything(j: &mut Json) -> Read<String> {
        Ok(match j.peek() {
            Some(b'{') => {
                let mut all = vec![];
                j.object(|j, name| {
                    all.push(format!("{}:{}", Value::from(name), anything(j)?));
                    Ok(())
                })?;
                format!("{{{}}}", all.join(","))
            }
            Some(b'[') => {
                let mut all = vec![];
                let items = std::cell::RefCell::new(&mut all);
                j.list(i64::MAX, |j| anything(j).map(|s| items.borrow_mut().push(s)))?;
                format!("[{}]", all.join(","))
            }
            Some(b'"') => Value::from(j.text()?).to_string(),
            Some(b't' | b'f') => j.bool()?.to_string(),
            Some(b'n') if j.eat("null") => "null".into(),
            _ => j.number()?.parse::<f64>().unwrap().to_string(),
        })
    }
    /// The same through another library, which has been tested for years.
    fn other(v: &Value) -> String {
        match v {
            Value::Array(l) => format!("[{}]", l.iter().map(other).collect::<Vec<_>>().join(",")),
            Value::Object(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{}:{}", Value::from(&**k), other(v))).collect::<Vec<_>>().join(",")),
            Value::Number(n) => n.as_f64().unwrap().to_string(),
            v => v.to_string(),
        }
    }
    fn agree(s: &str) -> bool {
        let arena = Bump::new();
        let ours = Json::read(&arena, s, true, anything).ok();
        let skipped = Json::read(&arena, s, true, Json::skip).is_ok();
        let theirs = match serde_json::from_str::<Value>(s) {
            // It reads every number at once, and ours keeps the digits for whoever wants it.
            Err(e) if e.to_string().contains("out of range") => return ours.is_some(),
            theirs => theirs.ok(),
        };
        assert_eq!(ours.is_some(), theirs.is_some(), "{s:?}");
        assert_eq!(ours.is_some(), skipped, "{s:?}");
        // Names in another order or twice are fine for `anything`, but not for `Value`.
        if let (Some(a), Some(b)) = (&ours, &theirs) {
            if !s.contains('{') {
                assert_eq!(*a, other(b), "{s:?}");
            }
        }
        ours.is_some()
    }

    #[test]
    fn same_as_serde_json() {
        let good = [
            "null", " [ ] ", "{}", "[1,-0,0.5,-1.25e+3,1E2,12345678901234567890]", r#""a\"\\\/\b\f\n\r\t\u00e9\ud83d\ude00é😀""#,
            r#"{"a":{"b":[true,false,null]},"c":"\u0000"}"#, "\n\t\r {\"a\" : [ 1 , 2 ] } ", "\"\u{7f}\u{2028}\"",
        ];
        for s in good {
            assert!(agree(s), "{s}");
        }
        let bad = [
            "", " ", "nul", "tru", "True", "[1,]", "[,1]", "[1 2]", "[", "]", "{", "}", "{,}", r#"{"a"}"#, r#"{"a":}"#, r#"{"a":1,}"#, r#"{a:1}"#, r#"{1:1}"#,
            "01", "-", "-01", "1.", ".5", "+1", "1e", "1e+", "0x1", "NaN", "Infinity", "1 1", "\"", "\"\\\"", "\"\\x\"", "\"\\u12\"", "\"\\u12g4\"", "\"\\u+123\"",
            r#""\ud83d""#, r#""\ud83dx""#, r#""\ud83d\n""#, r#""\ud83d\ud83d""#, r#""\ude00""#, "\"\n\"", "\"\t\"", "\"\0\"", "'a'", "[1]]", "// x\n1", "\u{feff}1", "\u{a0}1", "\"\\é\"", "é",
        ];
        for s in bad {
            assert!(!agree(s), "{s}");
        }
        // Damages good text in every place, in several ways.
        let src = r#"{"a é": [1.5e3, -20, "x\n\u00e9\ud83d\ude00", {"b": null}], "c": true, "": [[], {}]}"#;
        let cuts: Vec<usize> = src.char_indices().map(|c| c.0).chain([src.len()]).collect();
        for w in cuts.windows(2) {
            agree(&src[..w[0]]);
            agree(&format!("{}{}", &src[..w[0]], &src[w[1]..]));
            for extra in ["\"", "\\", ",", ":", "[", "}", "0", "-", ".", "e", "\u{1f}", "é", " ", "null", "\\ud83d"] {
                agree(&format!("{}{extra}{}", &src[..w[0]], &src[w[0]..]));
                agree(&format!("{}{extra}{}", &src[..w[0]], &src[w[1]..]));
            }
        }
    }

    #[test]
    fn damaged_json() {
        let good = r#"{"name": "caf\u00e9 \ud83d\ude00", "n": -12.50e1, "tags": ["a", "b\n"], "more": {"on": true, "off": null, "deep": [[{"x": [0]}]]}, "at": 1767225600, "price": "12.50"}"#;
        let pieces = ["\"", "\\", "\\u", "\\ud83d", "\\udc00", ",", ":", "[", "]", "{", "}", "0", "-", ".", "e", "null", "true", "\u{1f}", "\u{e9}", "9999999999999999999999", "\"name\":", " "];
        let mut chance = crate::noise::Chance::new(5);
        let mut fine = 0;
        for _ in 0..30_000 {
            let s = chance.damage_text(good, &pieces);
            fine += usize::from(agree(&s));
            // The same as a program reads it, with types that may not fit.
            let arena = Bump::new();
            let (mut name, mut n, mut at, mut tags, mut price) = (None, None, None, None, None);
            let read = Json::read(&arena, &s, true, |j| j.object(|j, k| match k {
                "name" => j.member(&mut name, k, Json::text),
                "n" => j.member(&mut n, k, |j| j.number_or_text().map(String::from)),
                "at" => j.member(&mut at, k, Json::time),
                "tags" => j.member(&mut tags, k, |j| j.list(3, Json::email).map(<[_]>::len)),
                "price" => j.member(&mut price, k, Json::int),
                _ => j.skip(),
            }));
            if read.is_ok() {
                assert!(agree(&s) && tags.flatten().is_none_or(|n| n <= 3), "{s}");
            }
        }
        assert!((500..25_000).contains(&fine), "{fine}");
    }

    #[test]
    fn long_json() {
        let read = |s: &String| _ = Json::read(&Bump::new(), s, true, Json::skip);
        for (what, before, one, after) in [
            ("items", "[", "1,", "1]"), ("lists", "[", "[],", "0]"), ("names", "{", "\"a\":1,", "\"b\":1}"), ("signs", "\"", "\\n", "\""), ("letters", "\"", "\u{e9}", "\""), ("halves", "\"", "\\ud83d\\ude00", "\""),
            ("digits", "", "9", ""), ("spaces", "", " ", "1"), ("openings", "", "[", ""), ("a text without an end", "\"", "\\\\", ""), ("texts", "[", "\"\\t\",", "x"),
        ] {
            crate::noise::grows_evenly(what, 4_000, |n| format!("{before}{}{after}", one.repeat(n)), read);
        }
        let arena = Bump::new();
        crate::noise::grows_evenly("writing", 4_000, |n| "<\"\u{2028}\u{1}".repeat(n), |s| s.as_str().json(&mut Buf::new_in(&arena), false));
    }

    #[test]
    fn texts() {
        let arena = Bump::new();
        let written = |s: &str| {
            let mut o = Buf::new_in(&arena);
            s.json(&mut o, false);
            o.into_bump_str()
        };
        assert_eq!(written("a \"b\"\\\n\r\t<é>&\u{2028}\u{1}😀"), r#""a \"b\"\\\n\r\t\u003cé\u003e\u0026\u2028\u0001😀""#);
        // Every character, alone and next to others.
        for c in '\0'..='\u{3000}' {
            for s in [c.into(), format!("{c}é"), format!("a{c}"), format!("é{c}{c}\"{c}b")] {
                let all = written(&s);
                assert_eq!(serde_json::from_str::<String>(all).unwrap(), s);
                assert!(!all.contains(|c| matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}' | '\0'..='\x1f')), "{all}");
            }
        }
    }

    /// A column keeps every fraction of a second. Others neither get nor send them.
    #[test]
    fn times() {
        let arena = Bump::new();
        let written = |v: &dyn Fn(&mut Buf, bool), exact| {
            let mut o = Buf::new_in(&arena);
            v(&mut o, exact);
            o.into_bump_str()
        };
        for (n, exact, whole) in [
            (0, "0", "0"),
            (1_500_000, "1.500000", "1"),
            (-500_000, "-0.500000", "-1"),
            (-1_000_000, "-1", "-1"),
            (1_767_225_600_000_001, "1767225600.000001", "1767225600"),
            (-62_135_596_800_000_000, "-62135596800", "-62135596800"),
            (253_402_300_799_999_999, "253402300799.999999", "253402300799"),
        ] {
            let write = |o: &mut Buf, exact| Time(n).json(o, exact);
            assert_eq!((written(&write, true), written(&write, false)), (exact, whole));
            assert_eq!(Json::read(&arena, exact, false, Json::time).map_err(|b| b.to_string()), Ok(Time(n)));
            assert_eq!(Json::read(&arena, exact, true, Json::time).is_ok(), exact == whole, "{exact}");
        }
        for (n, exact, whole) in [
            (0, "\"00:00\"", "\"00:00\""),
            (52_200_000_001, "\"14:30:00.000001\"", "\"14:30\""),
            (86_399_999_999, "\"23:59:59.999999\"", "\"23:59:59\""),
            (52_201_000_000, "\"14:30:01\"", "\"14:30:01\""),
        ] {
            let write = |o: &mut Buf, exact| TimeOfDay(n).json(o, exact);
            assert_eq!((written(&write, true), written(&write, false)), (exact, whole));
            assert_eq!(Json::read(&arena, exact, false, Json::time_of_day).map_err(|b| b.to_string()), Ok(TimeOfDay(n)));
            assert_eq!(Json::read(&arena, exact, true, Json::time_of_day).is_ok(), exact == whole, "{exact}");
        }
        for s in ["253402300800", "-62135596800.000001", "1.0000005", "1e400", "\"1\"", "null"] {
            assert!(Json::read(&arena, s, false, Json::time).is_err(), "{s}");
        }
        for s in ["\"24:00\"", "\"14:30:00.0000001\"", "\"14:30:00.-1\"", "\".5\"", "\"14:30:00.5.5\"", "52200"] {
            assert!(Json::read(&arena, s, false, Json::time_of_day).is_err(), "{s}");
        }
    }

    #[test]
    fn depth_and_size() {
        let arena = Bump::new();
        let skip = |s: &str| Json::read(&arena, s, true, Json::skip).map_err(|b| b.to_string());
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert_eq!(skip(&deep(MAX_DEPTH)), Ok(()));
        assert_eq!(skip(&deep(MAX_DEPTH + 1)), Err("This JSON is nested too deeply.".into()));
        assert_eq!(skip(&"[".repeat(1_000_000)), Err("This JSON is nested too deeply.".into()));
        assert_eq!(skip(&"{\"a\":".repeat(1_000_000)), Err("This JSON is nested too deeply.".into()));
        // A long list in depth would start over at every level.
        assert_eq!(skip(&format!("[{}1]", "[[1]],".repeat(100_000))), Ok(()));
        let list = |outside| Json::read(&arena, "[1,2,3,4]", outside, |j| j.list(3, |j| j.number())).map(|l| l.len()).map_err(|b| b.to_string());
        assert_eq!((list(true), list(false)), (Err("The input can have at most 3 values.".into()), Ok(4)));
    }

    #[test]
    fn says_where() {
        let arena = Bump::new();
        let read = |s: &str| {
            let r = Json::read(&arena, s, true, |j| {
                let mut lines = None;
                j.object(|j, name| match name {
                    "lines" => j.member(&mut lines, "lines", |j| j.list(9, |j| {
                        let mut n = None;
                        j.object(|j, name| match name {
                            "n" => j.member(&mut n, "n", |j| crate::in_int(j.number()?)),
                            _ => j.skip(),
                        })?;
                        given("n", n)
                    })),
                    _ => j.skip(),
                })?;
                given("lines", lines).map(|l| l.iter().sum::<i64>())
            });
            r.map_err(|b| b.to_string())
        };
        assert_eq!(read(r#"{"x":[{}],"lines":[{"n":1},{"n":2,"m":[]}]}"#), Ok(3));
        for (s, message) in [
            ("[]", "The input must be an object."),
            ("{}", "lines is required."),
            (r#"{"lines":null}"#, "lines is required."),
            (r#"{"lines":{}}"#, "lines must be a list."),
            (r#"{"lines":[],"lines":[]}"#, "lines is given twice."),
            (r#"{"lines":[{"n":1},{}]}"#, "lines[1].n is required."),
            (r#"{"lines":[{"n":1},[]]}"#, "lines[1] must be an object."),
            (r#"{"lines":[{"n":"1"}]}"#, "lines[0].n must be a number."),
            (r#"{"lines":[{"n":1.5}]}"#, "lines[0].n must be a whole number."),
            (r#"{"lines":[{"n":}]}"#, "This is not valid JSON, from character 16."),
            (r#"{"é":1,"lines":[{"n":1}] 5}"#, "This is not valid JSON, from character 26."),
        ] {
            assert_eq!(read(s), Err(message.into()), "{s}");
        }
    }
}
