//! What the ids of a table can be, and tables of other programs: values for
//! columns whose type somebody else picked, and what can be in there.
use crate::input::{bad, positive};
use crate::json::{quoted, Saved};
use crate::{in_int, parse, Bad, Buf, Col, Ctx, DbRow, Json, List, Order, Put, Stop, ToJson};
use bumpalo::Bump;
use bytes::{BufMut, BytesMut};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::error::Error;
use std::fmt;
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, Kind, ToSql, Type};

/// 128 bits, written like `0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4e3f`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid(pub(crate) [u8; 16]);

/// Where the lines are in that.
const LINES: [usize; 4] = [8, 13, 18, 23];

pub(crate) fn parse_uuid(s: &str) -> Option<Uuid> {
    let (mut out, mut n) = ([0; 16], 0);
    if s.len() != 36 {
        return None;
    }
    for (i, b) in s.bytes().enumerate() {
        if LINES.contains(&i) {
            if b != b'-' {
                return None;
            }
            continue;
        }
        out[n / 2] = out[n / 2] << 4 | char::from(b).to_digit(16)? as u8;
        n += 1;
    }
    Some(Uuid(out))
}
impl Put for Uuid {
    fn text(&self, o: &mut Buf) {
        for (i, b) in self.0.iter().enumerate() {
            if [4, 6, 8, 10].contains(&i) {
                o.push('-');
            }
            for digit in [b >> 4, b & 15] {
                o.push(char::from(b"0123456789abcdef"[usize::from(digit)]));
            }
        }
    }
}
impl ToJson for Uuid {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl Order for Uuid {
    fn order(&self, o: &Self) -> Ordering {
        self.cmp(o)
    }
}
impl ToSql for Uuid {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        out.put_slice(&self.0);
        Ok(IsNull::No)
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::UUID
    }
    to_sql_checked!();
}
impl<'r> FromSql<'r> for Uuid {
    fn from_sql(_: &Type, raw: &'r [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Uuid(raw.try_into()?))
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::UUID
    }
}

/// Who is signed in, whatever the ids of that table are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Number(i64),
    Uuid(Uuid),
    /// The hash of a text, so that this always has the same size.
    Text([u8; 32]),
}

/// What an id can be: a number, a UUID or a text.
pub trait Key<'a>: Col<'a> + PartialEq {
    fn parse(s: &'a str) -> Result<Self, Bad>;
    /// Others can write a number in JSON without quotes.
    fn number(_: i64) -> Result<Self, Bad> {
        Err(bad("must be an id"))
    }
    fn who(self) -> Who;
}
impl<'a> Key<'a> for i64 {
    fn parse(s: &'a str) -> Result<Self, Bad> {
        in_int(s).and_then(positive)
    }
    fn number(n: i64) -> Result<Self, Bad> {
        positive(n)
    }
    fn who(self) -> Who {
        Who::Number(self)
    }
}
impl<'a> Key<'a> for Uuid {
    fn parse(s: &'a str) -> Result<Self, Bad> {
        parse_uuid(s.trim()).ok_or_else(|| bad("must be an id"))
    }
    fn who(self) -> Who {
        Who::Uuid(self)
    }
}
/// Most characters in an id that is a text. `LONGEST_ID` in the compiler is the same.
const LONGEST_ID: usize = 255;
impl<'a> Key<'a> for &'a str {
    fn parse(s: &'a str) -> Result<Self, Bad> {
        let fine = !s.is_empty() && s.trim() == s && !s.contains(char::is_control) && s.chars().take(LONGEST_ID + 1).count() <= LONGEST_ID;
        if fine { Ok(s) } else { Err(bad("must be an id")) }
    }
    fn who(self) -> Who {
        Who::Text(Sha256::digest(self).into())
    }
}
pub fn in_id<'a, K: Key<'a>>(s: &'a str) -> Result<K, Bad> {
    K::parse(s)
}

/// A row of the table with the people who can sign in.
pub trait Someone {
    fn who(&self) -> Who;
}
pub fn who<'a>(id: impl Key<'a>) -> Who {
    id.who()
}

// ---- tables of other programs -------------------------------------------------

/// A text for a column that can be of another type there, like `varchar`, `citext`,
/// `uuid` or an enum. The database says which one it is, so that it compares and
/// finds it the way it does for that program.
#[derive(Clone, Copy, Debug)]
pub struct Loose<'a>(pub(crate) &'a str);
/// Such a column cannot have this text.
#[derive(Debug)]
pub(crate) struct Unlike;
impl fmt::Display for Unlike {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a text does not fit the type of its column")
    }
}
impl Error for Unlike {}
impl ToSql for Loose<'_> {
    fn to_sql(&self, t: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        match t.kind() {
            Kind::Domain(of) => return self.to_sql(of, out),
            _ if *t == Type::UUID => out.put_slice(&parse_uuid(self.0).ok_or(Unlike)?.0),
            _ => out.put_slice(self.0.as_bytes()),
        }
        Ok(IsNull::No)
    }
    fn accepts(t: &Type) -> bool {
        match t.kind() {
            Kind::Enum(_) => true,
            Kind::Domain(of) => Self::accepts(of),
            _ => [Type::TEXT, Type::VARCHAR, Type::BPCHAR, Type::NAME, Type::UNKNOWN, Type::UUID].contains(t) || t.name() == "citext",
        }
    }
    to_sql_checked!();
}
pub trait Loosen<'a>: Copy {
    type Out: ToSql + Sync + 'a;
    fn loosen(self, arena: &'a Bump) -> Self::Out;
}
impl<'a> Loosen<'a> for &'a str {
    type Out = Loose<'a>;
    fn loosen(self, _: &'a Bump) -> Loose<'a> {
        Loose(self)
    }
}
impl<'a, T: Loosen<'a>> Loosen<'a> for Option<T> {
    type Out = Option<T::Out>;
    fn loosen(self, arena: &'a Bump) -> Self::Out {
        self.map(|v| v.loosen(arena))
    }
}
impl<'a, T: Loosen<'a>> Loosen<'a> for &'a [T] {
    type Out = &'a [T::Out];
    fn loosen(self, arena: &'a Bump) -> Self::Out {
        arena.alloc_slice_fill_iter(self.iter().map(|v| v.loosen(arena)))
    }
}
pub fn loose<'a, T: Loosen<'a>>(cx: &Ctx<'a>, v: T) -> T::Out {
    v.loosen(cx.arena)
}

/// Nothing of what is there goes into the message, because that goes into the log.
pub(crate) fn unknown(at: &str) -> Stop {
    // A total can also be more than its type holds, and then no row is wrong.
    let large = if at == "a total" { "is too large for its type, or " } else { "" };
    Stop::Internal(format!("{at} {large}has something in some row that this program has no value for. `migrate` says how many of those there are"))
}
/// Reads from a table that somebody else takes care of. No rule of ours says what
/// can be in there.
pub fn strange<'a, T: Col<'a>>(arena: &'a Bump, r: &DbRow, i: usize, at: &str) -> Result<T, Stop> {
    r.try_get::<_, T::Raw<'_>>(i).ok().and_then(|raw| T::read(arena, raw)).ok_or_else(|| unknown(at))
}
/// One address, one that can be missing, or a list of them.
pub trait Addresses {
    fn fine(&self) -> bool;
}
impl Addresses for &str {
    fn fine(&self) -> bool {
        parse::email(self)
    }
}
impl<T: Addresses> Addresses for Option<T> {
    fn fine(&self) -> bool {
        self.as_ref().is_none_or(T::fine)
    }
}
impl<T: Addresses> Addresses for &[T] {
    fn fine(&self) -> bool {
        self.iter().all(T::fine)
    }
}
/// The same for mail addresses. They stay as they are, also with capitals in them,
/// or the program could not find that row again.
pub fn strange_email<'a, T: Col<'a> + Addresses>(arena: &'a Bump, r: &DbRow, i: usize, at: &str) -> Result<T, Stop> {
    strange(arena, r, i, at).and_then(|v: T| if v.fine() { Ok(v) } else { Err(unknown(at)) })
}
/// The same for JSON.
pub fn strange_json<'a, T>(arena: &'a Bump, r: &DbRow, i: usize, at: &str, read: impl FnOnce(&mut Json<'a>) -> Result<T, Bad>) -> Result<Option<T>, Stop> {
    let Some(Saved(text)) = r.try_get(i).map_err(|_| unknown(at))? else { return Ok(None) };
    Json::read(arena, arena.alloc_str(text), false, read).map(Some).map_err(|_| unknown(at))
}
/// What cannot be missing.
pub fn there<T>(v: Option<T>, at: &str) -> Result<T, Stop> {
    v.ok_or_else(|| unknown(at))
}

/// Reads each value of a list, or none of them.
pub(crate) fn each<'a, T: Col<'a>>(arena: &'a Bump, raw: Vec<T::Raw<'_>>) -> Option<&'a [T]> {
    let mut out = List::with_capacity_in(raw.len(), arena);
    for r in raw {
        out.push(T::read(arena, r)?);
    }
    Some(out.into_bump_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    const ONE: &str = "0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4e3f";

    #[test]
    fn uuids() {
        testing(|cx| {
            let text = |u: Uuid| {
                let mut o = cx.buf();
                u.text(&mut o);
                o.into_bump_str()
            };
            assert_eq!(parse_uuid(ONE).map(text), Some(ONE));
            // The same row, however others write it.
            assert_eq!(parse_uuid(&ONE.to_uppercase()), parse_uuid(ONE));
            assert_eq!(in_id::<Uuid>(&format!(" {ONE} ")).ok(), parse_uuid(ONE));
            for wrong in ["", "1", "0192f0c14a7e7d3c9f1e2b6a8c5d4e3f", "{0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4e3f}", "0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4e3", "0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4e3g", "0192f0c1-4a7e-7d3c-9f1e12b6a8c5d4e3f", "0192f0c1-4a7e-7d3c-9f1e-2b6a8c5d4é3"] {
                assert_eq!(parse_uuid(wrong), None, "{wrong}");
            }
            let mut o = cx.buf();
            parse_uuid(ONE).unwrap().json(&mut o, true);
            assert_eq!(o.as_str(), format!("\"{ONE}\""));
        });
    }

    #[test]
    fn ids() {
        assert_eq!((in_id::<i64>("5").ok(), in_id::<i64>("0").ok(), in_id::<i64>("x").ok()), (Some(5), None, None));
        let long = "é".repeat(LONGEST_ID);
        assert_eq!((in_id::<&str>("NL-1").ok(), in_id::<&str>(&long).ok()), (Some("NL-1"), Some(long.as_str())));
        for wrong in ["", " a", "a ", "a\nb", "a\0", &format!("{long}é")] {
            assert!(in_id::<&str>(wrong).is_err(), "{wrong:?}");
        }
        // Two people are never the same one, whatever their ids look like.
        let all = [who(5), who("5"), who("6"), who(parse_uuid(ONE).unwrap()), who(ONE)];
        assert!(all.iter().enumerate().all(|(i, a)| all[..i].iter().all(|b| a != b)));
        testing(|cx| {
            let read = |s: &str| {
                let s: &str = cx.arena.alloc_str(s);
                (Json::read(cx.arena, s, true, |j| j.id::<i64>()).ok(), Json::read(cx.arena, s, true, |j| j.id::<&str>()).ok(), Json::read(cx.arena, s, true, |j| j.id::<Uuid>()).is_ok())
            };
            assert_eq!([read("5"), read("\"5\""), read("\"a\""), read("-5"), read("[]")], [(Some(5), None, false), (Some(5), Some("5"), false), (None, Some("a"), false), (None, None, false), (None, None, false)]);
            assert!(read(&format!("\"{ONE}\"")).2);
        });
    }

    #[test]
    fn a_text_for_columns_of_others() {
        let send = |t: Type, s: &str| {
            let mut out = BytesMut::new();
            assert!(<Loose as ToSql>::accepts(&t), "{t}");
            Loose(s).to_sql(&t, &mut out).map(|_| out.to_vec()).map_err(|e| e.is::<Unlike>())
        };
        let kind = |name: &str, kind| Type::new(name.into(), 99_999, kind, "public".into());
        let status = kind("status", Kind::Enum(vec!["new".into()]));
        for t in [Type::TEXT, Type::VARCHAR, Type::BPCHAR, status.clone(), kind("citext", Kind::Simple), kind("short", Kind::Domain(Type::TEXT))] {
            assert_eq!(send(t, "new"), Ok(b"new".to_vec()));
        }
        assert_eq!(send(Type::UUID, ONE), Ok(parse_uuid(ONE).unwrap().0.to_vec()));
        assert_eq!(send(kind("code", Kind::Domain(Type::UUID)), "new"), Err(true));
        for t in [Type::INT4, Type::BYTEA, Type::JSONB, kind("circle", Kind::Simple)] {
            assert!(!<Loose as ToSql>::accepts(&t), "{t}");
        }
    }
}
