//! MySQL and MariaDB: the way to tables that another program takes care of there.
//! SQL text is only made of constants from the compiler. Values are always sent
//! apart from it.
use crate::db::{DAYS, OUTSIDE};
use crate::json::Saved;
use crate::key::{parse_uuid, unknown, Addresses, Uuid};
use crate::limits::{local, Held, Place, Places, PROXIES};
use crate::parse;
use crate::schema::{looser, names_in, sql_name, Table};
use crate::tls::{certificate_in, too_old, TOO_OLD};
use crate::{one_line, parse_decimal, Bad, Buf, Col, Ctx, Date, Decimal, Json, List, Put, SecretKey, Stop, Time, TimeOfDay};
use aws_lc_rs::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY as SHA1, SHA256};
use aws_lc_rs::rsa::{OaepPublicEncryptingKey, PublicEncryptingKey, OAEP_SHA1_MGF1SHA1};
use base64::prelude::{Engine, BASE64_STANDARD};
use bumpalo::Bump;
use bytes::{Bytes, BytesMut};
use futures_util::FutureExt;
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout, timeout_at};

// ---- what the compiler says --------------------------------------------------

/// A database of another program.
pub struct Away {
    /// What this program calls it, and the setting that has its address.
    pub name: &'static str,
    pub setting: &'static str,
    pub tables: &'static [Table],
    /// What it asks there. Only the database can say whether that is right.
    pub asks: &'static [&'static Ask],
}
/// A query.
pub struct Ask {
    pub id: usize,
    pub parts: &'static [Part],
}
pub enum Part {
    /// SQL as it is.
    Sql(&'static str),
    /// The value with this number.
    Value(usize),
    /// Each value of the list with this number, with commas between them.
    List(usize),
    /// These parts, once for each value of a list. One of them has to be true, or all.
    Each { list: usize, any: bool, parts: &'static [Part] },
    /// The value whose turn it is in there.
    It,
}
/// Most values that one query can have there.
const MOST_VALUES: usize = u16::MAX as usize;
/// A query with its values.
struct Filled<'g> {
    /// How long each list in it is.
    sizes: Vec<u32>,
    values: Vec<Arg<'g>>,
    /// Whether there are only a few queries like it, so that the database can remember it.
    common: bool,
}
impl Ask {
    /// How long each list in it gets, and all of its values in their order. A list
    /// is filled up with its last value, so that not every length is another query.
    /// Only where that would be too many, it stays as it is.
    fn values<'g>(&self, given: &[Arg<'g>]) -> Result<Filled<'g>, Fault> {
        fn add<'g>(parts: &[Part], given: &[Arg<'g>], it: Option<Arg<'g>>, common: bool, to: &mut (Vec<u32>, Vec<Arg<'g>>)) {
            for p in parts {
                if to.1.len() > MOST_VALUES {
                    return;
                }
                match p {
                    Part::Sql(_) => {}
                    Part::Value(n) => to.1.push(given[*n]),
                    Part::It => to.1.extend(it),
                    Part::List(n) | Part::Each { list: n, .. } => {
                        let all = if let Arg::List(all) = given[*n] { all } else { &[] };
                        let size = if all.is_empty() || !common { all.len() } else { all.len().next_power_of_two() };
                        to.0.push(size as u32);
                        let filled = all.iter().chain(std::iter::repeat(all.last().unwrap_or(&Arg::None))).take(size);
                        match p {
                            Part::Each { parts, .. } => filled.for_each(|v| add(parts, given, Some(*v), common, to)),
                            _ if size == 0 => to.1.push(Arg::None),
                            _ => to.1.extend(filled),
                        }
                    }
                }
            }
        }
        for common in [true, false] {
            let mut out = (vec![], Vec::with_capacity(self.parts.len()));
            add(self.parts, given, None, common, &mut out);
            // The database would keep such a day, some as one of only zeros, and no page
            // could read it again.
            if out.1.iter().any(|v| matches!(v, Arg::Day(n) if !DAYS.contains(n)) || matches!(v, Arg::Moment(n) if !DAYS.contains(&n.div_euclid(DAY)))) {
                return Err(Fault::Ours(Stop::Invalid(OUTSIDE.into())));
            }
            if out.1.len() <= MOST_VALUES {
                return Ok(Filled { sizes: out.0, values: out.1, common });
            }
        }
        Err(Fault::Ours(Stop::Invalid("These are too many values to look for at once.".into())))
    }
    /// The text for lists of these sizes.
    fn sql(&self, sizes: &[u32]) -> String {
        fn add(parts: &[Part], sizes: &mut std::slice::Iter<u32>, out: &mut String) {
            for p in parts {
                match p {
                    Part::Sql(s) => out.push_str(s),
                    Part::Value(_) | Part::It => out.push('?'),
                    Part::List(_) => (0..sizes.next().map_or(1, |n| *n).max(1)).for_each(|i| out.push_str(if i == 0 { "?" } else { ",?" })),
                    Part::Each { any, parts, .. } => match sizes.next() {
                        None | Some(0) => out.push_str(if *any { "false" } else { "true" }),
                        Some(n) => for i in 0..*n {
                            out.push_str(if i == 0 { "(" } else if *any { " OR " } else { " AND " });
                            add(parts, sizes, out);
                            out.push_str(if i + 1 == *n { ")" } else { "" });
                        }
                    },
                }
            }
        }
        let mut out = String::new();
        add(self.parts, &mut sizes.iter(), &mut out);
        out
    }
    /// Whether it keeps others from changing these rows.
    fn locks(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, Part::Sql(s) if s.contains(" FOR UPDATE")))
    }
    /// With lists of one value, to show it to the database.
    fn example(&self) -> String {
        fn lists(parts: &[Part]) -> usize {
            parts.iter().map(|p| match p {
                Part::List(_) => 1,
                Part::Each { parts, .. } => 1 + lists(parts),
                _ => 0,
            }).sum()
        }
        self.sql(&vec![1; lists(self.parts)])
    }
}

// ---- values -------------------------------------------------------------------

/// A value on its way there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg<'a> {
    None,
    Int(i64),
    Float(f64),
    Text(&'a str),
    /// An exact number. As a text, the database would calculate with it as if it
    /// was a Float.
    Exact(&'a str),
    Day(i64),
    Clock(i64),
    Moment(i64),
    List(&'a [Arg<'a>]),
}
/// What the driver of our own database can send can go there too.
pub trait Give<'a> {
    fn give(self, arena: &'a Bump) -> Arg<'a>;
}
macro_rules! give {
    ($([$($n:tt)*] $t:ty, $v:ident, $arena:ident => $e:expr;)*) => { $(impl<'a, $($n)*> Give<'a> for $t {
        fn give(self, $arena: &'a Bump) -> Arg<'a> { let $v = self; $e }
    })* };
}
fn in_words(arena: &Bump, v: impl Put) -> &str {
    let mut o = Buf::new_in(arena);
    v.text(&mut o);
    o.into_bump_str()
}
give! {
    [] i64, v, _a => Arg::Int(v);
    [] bool, v, _a => Arg::Int(v.into());
    [] f64, v, _a => Arg::Float(v);
    [] Date, v, _a => Arg::Day(v.0);
    [] TimeOfDay, v, _a => Arg::Clock(v.0);
    [] Time, v, _a => Arg::Moment(v.0);
    [] Uuid, v, a => Arg::Text(in_words(a, v));
    [] Saved<'a>, v, _a => Arg::Text(v.0);
    ['s: 'a] &'s str, v, _a => Arg::Text(v);
    [const N: u32] Decimal<N>, v, a => Arg::Exact(in_words(a, v));
    [T: Give<'a>] Option<T>, v, a => v.map_or(Arg::None, |v| v.give(a));
    ['s, T: Give<'a> + Copy] &'s [T], v, a => Arg::List(a.alloc_slice_fill_iter(v.iter().map(|v| v.give(a))));
}
/// A value for a query there.
pub fn give<'a, T: Col<'a>>(cx: &Ctx<'a>, v: T) -> Arg<'a>
where
    T::Out: Give<'a>,
{
    v.write(cx.arena).give(cx.arena)
}
/// The same for what goes into JSON.
pub fn give_saved<'a>(cx: &Ctx<'a>, v: impl Give<'a>) -> Arg<'a> {
    v.give(cx.arena)
}
/// A mail address in small letters, or a list of them. The database there can have it with
/// capitals, and the row that it comes from as well.
pub fn small<'a>(cx: &Ctx<'a>, v: Arg<'a>) -> Arg<'a> {
    match v {
        Arg::Text(t) => Arg::Text(cx.arena.alloc_str(&t.to_lowercase())),
        Arg::List(all) => Arg::List(cx.arena.alloc_slice_fill_iter(all.iter().map(|v| small(cx, *v)))),
        v => v,
    }
}
/// The row that was just added, as the database has it.
pub fn added<T>(row: Option<T>) -> Result<T, Stop> {
    row.ok_or_else(|| Stop::Internal("database: a new row is not there with what this program gave it, so something in that database changes new rows".into()))
}
/// The id for a new row, where the database there does not make one.
pub fn new_uuid() -> Result<Uuid, Stop> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|e| Stop::Internal(format!("no random numbers: {e}")))?;
    // Which says that it is made by chance.
    (id[6], id[8]) = (id[6] & 0x0f | 0x40, id[8] & 0x3f | 0x80);
    Ok(Uuid(id))
}

/// Takes a message apart. Everything gives `None` when it is too short.
struct Bits<'r>(&'r [u8]);
impl<'r> Bits<'r> {
    fn take(&mut self, n: usize) -> Option<&'r [u8]> {
        let (first, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(first)
    }
    /// A number of so many bytes, the smallest one first.
    fn number(&mut self, n: usize) -> Option<u64> {
        Some(self.take(n)?.iter().rev().fold(0, |all, b| all << 8 | u64::from(*b)))
    }
    /// One that says itself how long it is.
    fn int(&mut self) -> Option<u64> {
        match self.number(1)? {
            0xfc => self.number(2),
            0xfd => self.number(3),
            0xfe => self.number(8),
            n => Some(n).filter(|n| *n < 0xfb),
        }
    }
    fn text(&mut self) -> Option<&'r [u8]> {
        let n = self.int()?;
        self.take(n.try_into().ok()?)
    }
    /// What comes before a zero, or before the end.
    fn line(&mut self) -> &'r [u8] {
        let (line, rest) = self.0.split_at(self.0.iter().position(|b| *b == 0).unwrap_or(self.0.len()));
        self.0 = rest.get(1..).unwrap_or(&[]);
        line
    }
}

/// What a column of an answer is.
struct Kind {
    code: u8,
    unsigned: bool,
}
/// A value that came from there.
#[derive(Debug, PartialEq)]
pub enum Cell<'r> {
    None,
    Int(i64),
    Float(f64),
    Text(&'r [u8]),
    Day(i64),
    Clock(i64),
    Moment(i64),
    /// `0000-00-00`, which is how many programs there write that there is no day.
    Zeros,
    /// Something that no program of ours has a value for, like `2026-02-00`.
    Odd,
}
/// One row of an answer.
pub struct Row<'r>(Vec<Cell<'r>>);

/// The day, and the microseconds after that. The database can have days that do
/// not exist, and one that is only zeros.
fn day<'r>(b: &mut Bits, is: fn(i64, i64) -> Cell<'r>) -> Option<Cell<'r>> {
    let n = b.number(1)? as usize;
    let mut b = Bits(b.take(n)?);
    if n == 0 {
        return Some(Cell::Zeros);
    }
    let (y, m, d) = (b.number(2)? as i64, b.number(1)? as i64, b.number(1)? as i64);
    let after = if n > 4 { clock(&mut b)? } else { 0 };
    let exists = y > 0 && (1..=12).contains(&m) && parse::civil(parse::days(y, m, d)) == (y, m, d);
    Some(match exists {
        true => is(parse::days(y, m, d), after),
        false if (y, m, d, after) == (0, 0, 0, 0) => Cell::Zeros,
        false => Cell::Odd,
    })
}
fn clock(b: &mut Bits) -> Option<i64> {
    let (h, m, s) = (b.number(1)?, b.number(1)?, b.number(1)?);
    let small = if b.0.is_empty() { 0 } else { b.number(4)? };
    Some(((h * 60 + m) * 60 + s) as i64 * 1_000_000 + small as i64)
}
const DAY: i64 = 86_400_000_000;

impl<'r> Row<'r> {
    fn read(kinds: &[Kind], message: &'r [u8]) -> Option<Row<'r>> {
        let mut b = Bits(message.get(1..)?);
        let empty = b.take((kinds.len() + 9) / 8)?;
        let one = |(i, k): (usize, &Kind)| {
            if empty[(i + 2) / 8] >> ((i + 2) % 8) & 1 == 1 {
                return Some(Cell::None);
            }
            let mut whole = |n: usize| {
                let (raw, rest) = (b.number(n)?, 64 - 8 * n as u32);
                Some(if k.unsigned { i64::try_from(raw).map_or(Cell::Odd, Cell::Int) } else { Cell::Int((raw << rest) as i64 >> rest) })
            };
            Some(match k.code {
                1 => whole(1)?,
                2 | 13 => whole(2)?,
                3 | 9 => whole(4)?,
                8 => whole(8)?,
                // Written out, because 0.1 with few digits is another number with many.
                4 => f32::from_bits(b.number(4)? as u32).to_string().parse().map_or(Cell::Odd, Cell::Float),
                5 => Cell::Float(f64::from_bits(b.number(8)?)),
                10 => day(&mut b, |day, _| Cell::Day(day))?,
                7 | 12 => day(&mut b, |day, after| Cell::Moment(day * DAY + after))?,
                11 => {
                    let n = b.number(1)? as usize;
                    let mut b = Bits(b.take(n)?);
                    // This can also be how long something takes: days, or less than nothing.
                    match n {
                        0 => Cell::Clock(0),
                        _ if b.number(5)? != 0 => Cell::Odd,
                        _ => Cell::Clock(clock(&mut b)?),
                    }
                }
                _ => Cell::Text(b.text()?),
            })
        };
        kinds.iter().enumerate().map(one).collect::<Option<_>>().map(Row)
    }
    /// What is in there as a text, to look at the tables themselves.
    fn text(&self, i: usize) -> String {
        match self.0.get(i) {
            Some(Cell::Text(t)) => String::from_utf8_lossy(t).into_owned(),
            Some(Cell::Int(n)) => n.to_string(),
            _ => String::new(),
        }
    }
}

/// Reads a value for the driver of our own database from one of there. `None` for
/// what the program has no value for.
pub trait Take<'r>: Sized {
    fn take(c: &Cell<'r>) -> Option<Self>;
}
macro_rules! take {
    ($([$($n:tt)*] $t:ty, $($p:pat => $e:expr),*;)*) => { $(impl<'r, $($n)*> Take<'r> for $t {
        fn take(c: &Cell<'r>) -> Option<Self> { match c { $($p => $e,)* _ => None } }
    })* };
}
fn words(t: &[u8]) -> Option<&str> {
    // Our own database cannot have a zero in a text, so no value has one.
    std::str::from_utf8(t).ok().filter(|t| !t.contains('\0'))
}
take! {
    // A total of whole numbers comes as an exact one.
    [] i64, Cell::Int(n) => Some(*n), Cell::Text(t) => words(t)?.parse().ok();
    // Anything but 0 is true there. The second is a `bit(1)`.
    [] bool, Cell::Int(n) => Some(*n != 0), Cell::Text([n]) => Some(*n != 0);
    [] f64, Cell::Float(n) => Some(*n);
    [] Date, Cell::Day(n) => Some(Date(*n));
    [] TimeOfDay, Cell::Clock(n) => Some(TimeOfDay(*n));
    [] Time, Cell::Moment(n) => Some(Time(*n));
    [] Uuid, Cell::Text(t) => parse_uuid(words(t)?);
    [] &'r str, Cell::Text(t) => words(t);
    [const N: u32] Decimal<N>, Cell::Text(t) => parse_decimal(words(t)?), Cell::Int(n) => parse_decimal(&n.to_string());
}
impl<'r, T: Take<'r>> Take<'r> for Option<T> {
    fn take(c: &Cell<'r>) -> Option<Self> {
        if matches!(c, Cell::None | Cell::Zeros) { Some(None) } else { T::take(c).map(Some) }
    }
}

/// Reads from such a table. No rule of ours says what can be in there.
pub fn far<'a, T: Col<'a>>(arena: &'a Bump, r: &Row<'_>, i: usize, at: &str) -> Result<T, Stop>
where
    for<'r> T::Raw<'r>: Take<'r>,
{
    r.0.get(i).and_then(|c| T::read(arena, Take::take(c)?)).ok_or_else(|| unknown(at))
}
/// The same for mail addresses.
pub fn far_email<'a, T: Col<'a> + Addresses>(arena: &'a Bump, r: &Row<'_>, i: usize, at: &str) -> Result<T, Stop>
where
    for<'r> T::Raw<'r>: Take<'r>,
{
    far(arena, r, i, at).and_then(|v: T| if v.fine() { Ok(v) } else { Err(unknown(at)) })
}
/// The same for lists and records, which are JSON there.
pub fn far_json<'a, T>(arena: &'a Bump, r: &Row<'_>, i: usize, at: &str, read: impl FnOnce(&mut Json<'a>) -> Result<T, Bad>) -> Result<Option<T>, Stop> {
    match r.0.get(i) {
        Some(Cell::None) => Ok(None),
        Some(Cell::Text(t)) => {
            let text = arena.alloc_str(words(t).ok_or_else(|| unknown(at))?);
            Json::read(arena, text, false, read).map(Some).map_err(|_| unknown(at))
        }
        _ => Err(unknown(at)),
    }
}

// ---- where it is ---------------------------------------------------------------

/// Where the database is, and who we are there.
struct Address {
    host: String,
    port: u16,
    /// A file on this computer to go through instead.
    socket: Option<String>,
    user: String,
    password: String,
    /// Which of the databases there.
    name: String,
    /// How to encrypt the way to it, unless nobody else can read along.
    how: Option<Arc<ClientConfig>>,
    /// Whether it may have the password itself where nothing is encrypted.
    sends: bool,
}
/// Options that others know and we do not need. Only these are named when something
/// is wrong with them: any other could be a piece of a password.
const OTHERS: [&str; 17] = [
    "ssl-cert", "ssl-key", "sslcert", "sslaccept", "usessl", "requiressl", "allowpublickeyretrieval", "servertimezone", "timezone", "connect_timeout", "connecttimeout",
    "autoreconnect", "reconnect", "pool", "connection_limit", "serverversion", "strict",
];
impl Address {
    /// What is wrong with it is said without what is in it.
    fn read(url: &str) -> Result<Address, String> {
        let form = || "has to look like mysql://user:password@host:3306/name, with signs like @, / and % in the password written as %40, %2F and %25".to_string();
        let rest = url.strip_prefix("mysql://").or_else(|| url.strip_prefix("mariadb://")).ok_or_else(form)?;
        let (rest, options) = rest.split_once('?').unwrap_or((rest, ""));
        let (who, rest) = rest.split_once('/').ok_or_else(form)?;
        let (who, at) = who.rsplit_once('@').ok_or_else(form)?;
        let (user, password) = who.split_once(':').unwrap_or((who, ""));
        let arena = Bump::new();
        let plain = |s: &str| crate::input::decode(&arena, s, false).filter(|s| !s.contains('\0')).map(String::from).ok_or_else(form);
        // The colons of an IPv6 address are between brackets.
        let end = at.find(']').map_or(0, |n| n + 1);
        let (host, port) = at.split_at(at[end..].find(':').map_or(at.len(), |n| end + n));
        let port = if port.is_empty() { 3306 } else { port[1..].parse().ok().filter(|p| *p > 0).ok_or_else(form)? };
        let host = plain(host.trim_start_matches('[').trim_end_matches(']'))?;
        let (mut mode, mut socket, mut ca, mut sends) = (None, None, None, false);
        for (key, value) in options.split('&').filter(|o| !o.is_empty()).map(|o| o.split_once('=').unwrap_or((o, ""))) {
            match key.to_ascii_lowercase().as_str() {
                "ssl-mode" | "ssl_mode" | "sslmode" => mode = Some(value.to_ascii_lowercase().replace('_', "-")),
                "ssl-ca" | "ssl_ca" | "sslca" => ca = Some(plain(value)?).filter(|f| !f.is_empty()),
                "send-password" | "send_password" if value == "yes" => sends = true,
                "send-password" | "send_password" => return Err("has a `send-password` that can only be `yes`".into()),
                "socket" | "unix_socket" => socket = Some(plain(value)?),
                "charset" | "encoding" if value.to_ascii_lowercase().starts_with("utf8") => {}
                k if OTHERS.contains(&k) => return Err(format!("has the option `{k}`, which this program does not know. Take it out")),
                _ => return Err("has an option that this program does not know. It knows `ssl-mode`, `ssl-ca`, `send-password` and `socket`".into()),
            }
        }
        let (user, password, name) = (plain(user)?, plain(password)?, plain(rest)?);
        if user.is_empty() || name.is_empty() || name.contains('/') || host.is_empty() && socket.is_none() {
            return Err(form());
        }
        let secret = match mode.as_deref() {
            // Whoever names a certificate wants to have it looked at.
            None | Some("prefer" | "preferred" | "allow") => socket.is_none() && (ca.is_some() || !crate::tls::at_home(&host)),
            Some("disable" | "disabled") => false,
            Some("require" | "required" | "verify-ca" | "verify-full" | "verify-identity") => socket.is_none(),
            Some(_) => return Err("has an `ssl-mode` that can be `disabled` or `required`. With `required`, the database always has to show who it is".into()),
        };
        let how = match ca.filter(|_| secret) {
            Some(file) => Some(crate::tls::only(&file).map_err(|e| format!("has an `ssl-ca` that has to be a file with certificates in the form of PEM: {e}"))?),
            None if secret => Some(crate::tls::services()?),
            None => None,
        };
        Ok(Address { host, port, socket, user, password, name, how, sends })
    }
    /// Whether nobody else can read what goes there. A file is on this same computer.
    fn private(&self) -> bool {
        self.how.is_some() || self.socket.is_some()
    }
}

// ---- the connection --------------------------------------------------------------

/// Why something did not work.
#[derive(Debug)]
enum Fault {
    /// The database says so: its number for that, and its words.
    Said(u16, String),
    /// The connection is of no use any more.
    Lost(String),
    /// Neither is it after this, and the reason is on our side.
    Ours(Stop),
}
impl From<std::io::Error> for Fault {
    fn from(e: std::io::Error) -> Fault {
        Fault::Lost(e.to_string())
    }
}
fn odd() -> Fault {
    Fault::Lost("it said something that nobody understands".into())
}
/// What the database says when something is wrong.
fn said(message: &[u8]) -> Fault {
    let mut b = Bits(message.get(1..).unwrap_or(&[]));
    let code = b.number(2).unwrap_or(0) as u16;
    // Before its words come a `#` and five letters, which say less than the number.
    let words = if b.0.first() == Some(&b'#') { b.0.get(6..).unwrap_or(&[]) } else { b.0 };
    Fault::Said(code, one_line(&String::from_utf8_lossy(words)).chars().take(500).collect())
}
impl Fault {
    /// For the log. What is in some row does not go in there, and with these errors
    /// it is a part of the words.
    fn why(&self) -> String {
        match self {
            Fault::Said(code @ (1062 | 1265 | 1292 | 1300 | 1366 | 1411 | 1525 | 1586 | 1690 | 3854), _) => format!("{code} a value does not fit"),
            Fault::Said(code, words) => format!("{code} {words}"),
            Fault::Lost(why) => why.clone(),
            Fault::Ours(why) => format!("{why:?}"),
        }
    }
    /// What it means for a request, that was reading or saving something.
    fn stop(self, reads: bool) -> Stop {
        let (code, words) = match self {
            Fault::Ours(stop) => return stop,
            Fault::Lost(why) => return Stop::Internal(format!("database: {why}")),
            Fault::Said(code, ref words) => (code, words),
        };
        let not = |what: &str| Stop::Invalid(what.into());
        match code {
            // There is one like it, or two waited for each other.
            1062 | 1586 | 1213 | 1020 => Stop::Conflict,
            // What the row has now is nothing that the new choice may follow.
            1292 if words.contains("'op_step ") => Stop::Conflict,
            // It is full or stops, or something took too long.
            1040 | 1053 | 1203 | 1205 | 1226 | 1317 | 1461 | 1927 | 1969 | 3024 | 4031 => {
                log!("[busy] database: {}", self.why().escape_debug());
                Stop::Busy
            }
            1451 | 1452 => not("This refers to something that does not exist or is still in use."),
            // `linked` in the compiler makes this, for the id of a row in other letters.
            1292 if words.contains("'op_link ") => not("This refers to something that does not exist or is still in use."),
            // A calculation went wrong, and not what a visitor sent.
            1690 if reads => Stop::Internal(format!("database: {}", self.why())),
            1264 | 1690 | 3819 | 4025 => not("A value is too large or not allowed."),
            1153 | 1406 => not("A value is too long."),
            // MariaDB says this as well of a text that is too long, when it ends in the middle of a letter.
            1366 if words.starts_with("Incorrect string value") => not("A value is too long or not allowed."),
            // `kept` in the compiler makes this, for the limits of a new value.
            1292 if words.contains("'op_limit ") => {
                let name = words.split("'op_limit ").nth(1).and_then(|w| w.split(' ').next()).unwrap_or_default();
                Stop::Invalid(format!("The value for {name} is too large or not allowed."))
            }
            1265 | 1267 | 1292 | 1300 | 1366 | 1411 | 1525 | 3140 | 3854 | 3988 => not("A value is not allowed."),
            _ => Stop::Internal(format!("database: {}", self.why())),
        }
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

/// Most bytes in one message. What is longer comes in more of them.
const PART: usize = 0xff_ffff;
/// Memory that a connection keeps between two queries.
const KEPT: usize = 256 << 10;
/// Most data one query may load, as with our own database.
const MAX_ROWS_SIZE: usize = 64 << 20;
/// Fewest and most queries that a connection has the database remember. It has room
/// for so many of all connections together, also of those from other programs.
const REMEMBERED: (usize, usize) = (10, 500);
/// Most columns that a query there can give.
const COLUMNS_THERE: u64 = 4096;
/// How long the database gets for each answer when nobody else looks at the time.
/// By itself it ends a query after 10 seconds.
const ANSWER_TIME: Duration = Duration::from_secs(15);

struct Conn {
    line: Box<dyn Stream>,
    got: BytesMut,
    /// What goes out next. It starts with room for its head.
    out: Vec<u8>,
    /// The number of the next message. Each side counts them.
    turn: u8,
    /// What the database remembers, by the number of the query and how long its lists
    /// are, and most of that.
    asked: HashMap<(usize, Vec<u32>), Known>,
    most: usize,
    /// How many queries it had.
    count: u64,
    since: Instant,
    /// Whether nobody else may use it after this.
    spent: bool,
    /// Whether it gives up by itself when the database says nothing.
    alone: bool,
    /// Whether what comes next is for a request that has to go on.
    sure: bool,
    /// Whether it let us in because it still knows the password from before.
    remembered: bool,
}
/// A query that the database remembers: its number for that, how many values it takes,
/// and which one of this connection it was the last time.
#[derive(Clone, Copy)]
struct Known {
    id: u32,
    takes: usize,
    last: u64,
}
/// What came back.
#[derive(Default)]
struct Answer {
    changed: u64,
    id: u64,
    kinds: Vec<Kind>,
    rows: Vec<Bytes>,
}
impl Answer {
    fn row(&self, i: usize) -> Result<Row<'_>, Stop> {
        Row::read(&self.kinds, &self.rows[i]).ok_or_else(|| odd().stop(true))
    }
}

/// What we can do, in the words of the protocol: the new form of it, sign-in by
/// name of the method, transactions, and to hear how many rows an update found, not
/// how many it made different.
const WE_CAN: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x200 | 0x2000 | 0x8000 | 0x8_0000;
const ENCRYPT: u32 = 0x800;
/// Ways to sign in.
const NATIVE: &str = "mysql_native_password";
const SHA2: &str = "caching_sha2_password";

impl Conn {
    fn new(line: Box<dyn Stream>) -> Conn {
        Conn { line, got: BytesMut::new(), out: vec![], turn: 0, asked: HashMap::new(), most: REMEMBERED.0, count: 0, since: Instant::now(), spent: false, alone: false, sure: false, remembered: false }
    }
    async fn fill(&mut self, n: usize) -> Result<(), Fault> {
        while self.got.len() < n {
            // It says itself how much comes, and that is not believed all at once.
            self.got.reserve((n - self.got.len()).clamp(8 << 10, 1 << 20));
            if self.line.read_buf(&mut self.got).await? == 0 {
                return Err(Fault::Lost("it closed the connection".into()));
            }
        }
        Ok(())
    }
    /// The next message.
    async fn hear(&mut self) -> Result<Bytes, Fault> {
        if !self.alone {
            return self.next().await;
        }
        timeout(ANSWER_TIME, self.next()).await.unwrap_or_else(|_| Err(Fault::Lost(format!("it said nothing for {} seconds", ANSWER_TIME.as_secs()))))
    }
    async fn next(&mut self) -> Result<Bytes, Fault> {
        let (mut before, mut held) = (BytesMut::new(), Held::default());
        loop {
            self.fill(4).await?;
            let head = self.got.split_to(4);
            let len = usize::from(head[0]) | usize::from(head[1]) << 8 | usize::from(head[2]) << 16;
            if head[3] != self.turn {
                return Err(odd());
            }
            // It comes in several messages, and nobody else counts them until it is all there.
            if before.len() + len > MAX_ROWS_SIZE {
                return Err(Fault::Ours(Stop::Internal("a query returned more than 64 MB".into())));
            }
            if len == PART && !held.set(2 * (before.len() + len), self.sure) {
                return Err(Fault::Ours(Stop::Busy));
            }
            self.turn = self.turn.wrapping_add(1);
            self.fill(len).await?;
            let part = self.got.split_to(len);
            if len < PART && before.is_empty() {
                return Ok(part.freeze());
            }
            before.extend_from_slice(&part);
            if len < PART {
                return Ok(before.freeze());
            }
        }
    }
    /// Sends what is in `out`.
    async fn say(&mut self) -> Result<(), Fault> {
        let mut at = 0;
        loop {
            // The room for the first head is there. The others go out on their own.
            let len = (self.out.len() - at - if at == 0 { 4 } else { 0 }).min(PART);
            let head = (len as u32 | u32::from(self.turn) << 24).to_le_bytes();
            self.turn = self.turn.wrapping_add(1);
            if at == 0 {
                self.out[..4].copy_from_slice(&head);
                self.line.write_all(&self.out[..4 + len]).await?;
                at = 4 + len;
            } else {
                self.line.write_all(&head).await?;
                self.line.write_all(&self.out[at..at + len]).await?;
                at += len;
            }
            if len < PART {
                break;
            }
        }
        self.line.flush().await?;
        if self.out.capacity() > KEPT {
            self.out = vec![];
        }
        Ok(())
    }
    /// Starts something new.
    fn start(&mut self, what: u8) {
        self.turn = 0;
        self.reply();
        self.out.push(what);
    }
    /// Starts an answer to what it said.
    fn reply(&mut self) {
        self.out.clear();
        self.out.extend([0; 4]);
    }
    /// Runs something that gives no rows.
    async fn tell(&mut self, sql: &str) -> Result<(), Fault> {
        self.start(3);
        self.out.extend(sql.as_bytes());
        self.say().await?;
        let m = self.hear().await?;
        match m.first() {
            Some(0) => Ok(()),
            Some(0xff) => Err(said(&m)),
            _ => Err(odd()),
        }
    }
    /// Ends the connection as one should. Otherwise the database notes that someone
    /// left without a word.
    async fn leave(mut self) {
        self.start(1);
        let _ = timeout(Duration::from_secs(1), async { _ = (self.say().await, self.line.shutdown().await) }).await;
    }
    /// Whether it is still open. As long as nobody asks anything, the database says
    /// nothing, except that it ends the connection.
    fn open(&mut self) -> bool {
        self.got.is_empty() && self.line.read_u8().now_or_never().is_none()
    }
    /// For a query whose request is gone. The database works on all the same, and
    /// until it is done with that, nobody else gets the place of this connection.
    /// Otherwise there would be more of them than the database has for us.
    async fn left(mut self, place: impl Sized) {
        let some = self.got.len() + 1;
        let _ = timeout(ANSWER_TIME, self.fill(some)).await;
        drop(self);
        drop(place);
    }

    async fn prepare(&mut self, sql: &str) -> Result<Known, Fault> {
        self.start(0x16);
        self.out.extend(sql.as_bytes());
        self.say().await?;
        let m = self.hear().await?;
        let mut b = Bits(&m);
        match b.number(1) {
            Some(0) => {}
            Some(0xff) => return Err(said(&m)),
            _ => return Err(odd()),
        }
        let (Some(id), Some(gives), Some(takes)) = (b.number(4), b.number(2), b.number(2)) else { return Err(odd()) };
        // It says what each of them is, and then that this was all.
        for n in [takes, gives].into_iter().filter(|n| *n > 0) {
            for _ in 0..=n {
                self.hear().await?;
            }
        }
        Ok(Known { id: id as u32, takes: takes as usize, last: 0 })
    }
    /// Has the database forget a query. To this, it says nothing.
    async fn forget(&mut self, known: Known) -> Result<(), Fault> {
        self.start(0x19);
        self.out.extend(known.id.to_le_bytes());
        self.say().await
    }
    /// Runs a query, and has the database remember it for the next time, instead of the
    /// one that nobody has asked for the longest.
    async fn ask(&mut self, q: &Ask, with: &Filled<'_>, sure: bool) -> Result<Answer, Fault> {
        if !with.common {
            // The next one has other lengths, and it takes a lot of memory there.
            let known = self.prepare(&q.sql(&with.sizes)).await?;
            let done = self.run(known, &with.values, sure).await;
            if matches!(done, Ok(_) | Err(Fault::Said(..))) {
                self.forget(known).await?;
            }
            return done;
        }
        let key = (q.id, with.sizes.clone());
        self.count += 1;
        let known = match self.asked.get(&key) {
            Some(known) => *known,
            None => {
                let oldest = self.asked.iter().filter(|_| self.asked.len() >= self.most).min_by_key(|(_, k)| k.last).map(|(key, _)| key.clone());
                if let Some(old) = oldest.and_then(|key| self.asked.remove(&key)) {
                    self.forget(old).await?;
                }
                self.prepare(&q.sql(&key.1)).await?
            }
        };
        self.asked.insert(key, Known { last: self.count, ..known });
        self.run(known, &with.values, sure).await
    }
    /// The same for a query that nobody needs again.
    async fn once(&mut self, sql: &str, values: &[Arg<'_>]) -> Result<Answer, Fault> {
        let known = self.prepare(sql).await?;
        let answer = self.run(known, values, false).await?;
        self.forget(known).await?;
        Ok(answer)
    }
    async fn run(&mut self, known: Known, values: &[Arg<'_>], sure: bool) -> Result<Answer, Fault> {
        if values.len() != known.takes {
            return Err(Fault::Said(0, format!("a query takes {} values and got {}", known.takes, values.len())));
        }
        self.sure = sure;
        self.start(0x17);
        let out = &mut self.out;
        out.extend(known.id.to_le_bytes());
        // All rows at once, and this happens one time.
        out.extend([0, 1, 0, 0, 0]);
        if known.takes > 0 {
            let at = out.len();
            out.resize(at + known.takes.div_ceil(8), 0);
            values.iter().enumerate().filter(|v| *v.1 == Arg::None).for_each(|(i, _)| out[at + i / 8] |= 1 << (i % 8));
            out.push(1);
            values.iter().for_each(|v| out.extend([v.code(), 0]));
            values.iter().for_each(|v| v.write(out));
        }
        self.say().await?;
        let m = self.hear().await?;
        let mut b = Bits(&m);
        let columns = match m.first() {
            Some(0) => {
                b.number(1);
                let (Some(changed), Some(id)) = (b.int(), b.int()) else { return Err(odd()) };
                return Ok(Answer { changed, id, ..Answer::default() });
            }
            Some(0xff) => return Err(said(&m)),
            _ => b.int().filter(|n| *n <= COLUMNS_THERE).ok_or_else(odd)?,
        };
        let mut answer = Answer::default();
        for _ in 0..columns {
            let m = self.hear().await?;
            answer.kinds.push(Kind::of(&m).ok_or_else(odd)?);
        }
        // That these were all columns, and in the end that these were all rows.
        self.hear().await?;
        let (mut size, mut held) = (0, Held::default());
        loop {
            let m = self.hear().await?;
            match m.first() {
                Some(0xfe) if m.len() < 9 => break,
                Some(0xff) => return Err(said(&m)),
                Some(0) => {}
                _ => return Err(odd()),
            }
            size += m.len() + 64 + 24 * answer.kinds.len();
            if size > MAX_ROWS_SIZE {
                return Err(Fault::Ours(Stop::Internal("a query returned more than 64 MB".into())));
            }
            if !held.set(size, sure) {
                return Err(Fault::Ours(Stop::Busy));
            }
            answer.rows.push(m);
        }
        if self.got.capacity() > KEPT && self.got.is_empty() {
            self.got = BytesMut::new();
        }
        Ok(answer)
    }
}
impl Kind {
    fn of(message: &[u8]) -> Option<Kind> {
        let mut b = Bits(message);
        // Where it is from, and what it is called.
        for _ in 0..6 {
            b.text()?;
        }
        // How long the rest is, its letters, and how long a value can be.
        b.take(1 + 2 + 4)?;
        let (code, flags) = (b.number(1)? as u8, b.number(2)?);
        Some(Kind { code, unsigned: flags & 0x20 != 0 })
    }
}
impl Arg<'_> {
    fn code(&self) -> u8 {
        match self {
            Arg::None | Arg::List(_) => 6,
            Arg::Int(_) => 8,
            Arg::Float(_) => 5,
            Arg::Text(_) => 0xfd,
            Arg::Exact(_) => 0xf6,
            Arg::Day(_) => 10,
            Arg::Clock(_) => 11,
            Arg::Moment(_) => 12,
        }
    }
    fn write(&self, out: &mut Vec<u8>) {
        let day = |n: i64| {
            let (y, m, d) = parse::civil(n);
            let y = (y as u16).to_le_bytes();
            [y[0], y[1], m as u8, d as u8]
        };
        let clock = |n: i64, out: &mut Vec<u8>| {
            let s = n / 1_000_000;
            out.extend([(s / 3600) as u8, (s / 60 % 60) as u8, (s % 60) as u8]);
            out.extend(((n % 1_000_000) as u32).to_le_bytes());
        };
        match self {
            Arg::None | Arg::List(_) => {}
            Arg::Int(n) => out.extend(n.to_le_bytes()),
            Arg::Float(n) => out.extend(n.to_le_bytes()),
            Arg::Text(s) | Arg::Exact(s) => {
                match s.len() {
                    n @ 0..=0xfa => out.push(n as u8),
                    n @ ..=0xffff => {
                        out.push(0xfc);
                        out.extend((n as u16).to_le_bytes());
                    }
                    n => {
                        out.push(0xfe);
                        out.extend((n as u64).to_le_bytes());
                    }
                }
                out.extend(s.as_bytes());
            }
            Arg::Day(n) => {
                out.push(4);
                out.extend(day(*n));
            }
            Arg::Clock(n) => {
                out.extend([12, 0, 0, 0, 0, 0]);
                clock(*n, out);
            }
            Arg::Moment(n) => {
                out.push(11);
                out.extend(day(n.div_euclid(DAY)));
                clock(n.rem_euclid(DAY), out);
            }
        }
    }
}

// ---- signing in --------------------------------------------------------------------

/// What shows that we know the password, without what it is. A database chooses a new `salt`
/// for every connection, so this is of no use for another one. Someone who only says that
/// they are the database can still try on it whether a password is the right one. `None` for
/// a method that we do not know.
fn proof(method: &str, password: &str, salt: &[u8]) -> Option<Vec<u8>> {
    let mix = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(a, b)| a ^ b).collect();
    Some(match method {
        NATIVE | SHA2 if password.is_empty() => vec![],
        NATIVE => {
            let one = digest(&SHA1, password.as_bytes());
            let two = digest(&SHA1, one.as_ref());
            mix(one.as_ref(), digest(&SHA1, &[salt, two.as_ref()].concat()).as_ref())
        }
        SHA2 => {
            let one = digest(&SHA256, password.as_bytes());
            let two = digest(&SHA256, one.as_ref());
            mix(one.as_ref(), digest(&SHA256, &[two.as_ref(), salt].concat()).as_ref())
        }
        _ => return None,
    })
}
/// The password itself, in a way that only whoever has the other half of this key
/// can read. That is whoever answers there, and nothing shows that it is the database.
fn sealed(password: &str, salt: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let lines = std::str::from_utf8(key).ok()?.trim_matches('\0').lines().filter(|l| !l.starts_with("-----")).collect::<String>();
    let key = PublicEncryptingKey::from_der(&BASE64_STANDARD.decode(lines).ok()?).ok()?;
    let key = OaepPublicEncryptingKey::new(key).ok()?;
    let mixed: Vec<u8> = password.bytes().chain([0]).zip(salt.iter().cycle()).map(|(a, b)| a ^ b).collect();
    let mut out = vec![0; key.ciphertext_size()];
    key.encrypt(&OAEP_SHA1_MGF1SHA1, &mixed, &mut out, None).ok().map(|sealed| sealed.to_vec())
}

/// Why nobody gets the password itself over a connection that others could read, and what to
/// do about that.
const WHOLE: &str = "it wants the password itself, and nothing on the way to it is encrypted, so whoever answers there could read it";
const INSTEAD: &str = "Add `ssl-mode=required` to the options in the address, and `ssl-ca=` with the name of a file that has its certificate if nobody known has signed that. If nobody else can answer there, `send-password=yes` lets it have the password";

impl Address {
    /// Connects and signs in, or gives up after a while.
    async fn enter(&self, limit: Duration) -> Result<Conn, Fault> {
        timeout(limit, self.knock()).await.unwrap_or_else(|_| Err(Fault::Lost(format!("it did not answer within {} seconds", limit.as_secs()))))
    }
    async fn knock(&self) -> Result<Conn, Fault> {
        let line: Box<dyn Stream> = match &self.socket {
            Some(file) => Box::new(UnixStream::connect(file).await?),
            None => {
                let line = TcpStream::connect((self.host.as_str(), self.port)).await?;
                line.set_nodelay(true)?;
                crate::db::notice_silence_of(&line)?;
                Box::new(line)
            }
        };
        self.sign_in(Conn::new(line)).await
    }
    async fn sign_in(&self, mut conn: Conn) -> Result<Conn, Fault> {
        let hello = conn.hear().await?;
        let mut b = Bits(&hello);
        match b.number(1) {
            Some(10) => {}
            // Like that it has no room for one more.
            Some(0xff) => return Err(said(&hello)),
            _ => return Err(odd()),
        }
        // Its version, and the number of this connection.
        b.line();
        let mut read = || {
            b.take(4)?;
            let first = b.take(8)?;
            b.take(1)?;
            let can = b.number(2)?;
            b.take(1 + 2)?;
            let can = can as u32 | (b.number(2)? as u32) << 16;
            b.take(1 + 10)?;
            let salt = [first, b.take(12)?].concat();
            b.line();
            Some((can, salt, String::from_utf8_lossy(b.line()).into_owned()))
        };
        let (can, mut salt, mut method) = read().ok_or_else(odd)?;
        if can & 0x8200 != 0x8200 || can & 0x8_0000 == 0 {
            return Err(Fault::Lost("it is too old: this needs at least MySQL 5.7 or MariaDB 10".into()));
        }
        let head = |encrypt: u32| {
            let mut head = [0; 32];
            head[..4].copy_from_slice(&(WE_CAN | encrypt).to_le_bytes());
            head[4..8].copy_from_slice(&(1u32 << 30).to_le_bytes());
            // Its letters: utf8mb4.
            head[8] = 45;
            head
        };
        let mut encrypt = 0;
        if let Some(how) = &self.how {
            if can & ENCRYPT == 0 {
                return Err(Fault::Lost("it does not encrypt what goes over the network, so others could read it. Turn that on there. If the way to it is inside of a network of your own, add `?ssl-mode=disabled` to the address".into()));
            }
            encrypt = ENCRYPT;
            conn.reply();
            conn.out.extend(head(encrypt));
            conn.say().await?;
            // From here on, only what is encrypted counts.
            if !conn.got.is_empty() {
                return Err(odd());
            }
            let name = ServerName::try_from(self.host.clone()).map_err(|e| Fault::Lost(e.to_string()))?;
            let secret = tokio_rustls::TlsConnector::from(how.clone()).connect(name, conn.line).await;
            let named = "Use that address, or put the certificate itself into the option `ssl-ca` of the address, as the name of a file.";
            let secret = secret.map_err(|e| Fault::Lost(match certificate_in(&e, named) {
                Some((what, more)) => format!("its certificate does not show who it is: {what}. {more}"),
                None if too_old(&e) => format!("{TOO_OLD}. If the way to it is inside of a network of your own, add `?ssl-mode=disabled` to the address"),
                None => e.to_string(),
            }))?;
            conn = Conn { turn: conn.turn, ..Conn::new(Box::new(secret)) };
        }
        // For a method that we do not know, it may take another one.
        let first = proof(&method, &self.password, &salt).unwrap_or_default();
        conn.reply();
        conn.out.extend(head(encrypt));
        conn.out.extend(self.user.bytes().chain([0, first.len() as u8]));
        conn.out.extend(first);
        for text in [&self.name, &method] {
            conn.out.extend(text.bytes().chain([0]));
        }
        conn.say().await?;
        loop {
            let m = conn.hear().await?;
            let Some((&kind, rest)) = m.split_first() else { return Err(odd()) };
            conn.reply();
            match (kind, rest) {
                (0, _) => break,
                (0xff, _) => return Err(said(&m)),
                (0xfe, _) => {
                    let mut b = Bits(rest);
                    method = String::from_utf8_lossy(b.line()).into_owned();
                    salt = b.line().to_vec();
                    let method = if method.is_empty() { "mysql_old_password" } else { &method };
                    let unknown = || format!("this user signs in with `{}`, which this program does not know. Make one that signs in with `{SHA2}` or `{NATIVE}`", method.escape_debug());
                    conn.out.extend(proof(method, &self.password, &salt).ok_or_else(|| Fault::Lost(unknown()))?);
                }
                // It remembers this password. What comes next is that we are in.
                (1, [3]) => {
                    conn.remembered = true;
                    continue;
                }
                (1, [4]) if self.private() => conn.out.extend(self.password.bytes().chain([0])),
                (1, _) if !self.sends => return Err(Fault::Lost(format!("{WHOLE}. {INSTEAD}"))),
                // It wants all of it, so this asks for the key to encrypt that with.
                (1, [4]) => conn.out.push(2),
                (1, key) if method == SHA2 => conn.out.extend(sealed(&self.password, &salt, key).ok_or_else(odd)?),
                _ => return Err(odd()),
            }
            conn.say().await?;
        }
        Ok(conn)
    }
}

// ---- for all threads ----------------------------------------------------------------

/// One of those databases, ready to connect to.
pub(crate) struct Database {
    name: &'static str,
    to: Address,
    /// What every connection says first, what lets it take as long as it needs, and
    /// what one for jobs says after the first.
    setup: String,
    insist: String,
    #[cfg_attr(not(feature = "jobs"), allow(dead_code))]
    longer: String,
    /// Most connections of this program.
    room: usize,
    /// Most of each thread. Some of them can be of requests that wait for something
    /// else.
    each: usize,
    patient: usize,
    /// Most queries that it remembers for all connections together, and for each one of
    /// ours.
    remembers: usize,
    most: usize,
    /// Whether it passes changes on to a copy in the words of who made them. Then a
    /// `lock` is of no use, see `first`.
    by_words: bool,
}
/// Connections of ours, of all that the database allows. The other program needs most
/// of them, and during an update two versions of this one run side by side. The same
/// goes for the queries that it remembers.
const PART_OF_ALL: usize = 4;
/// Most connections of one thread.
const MOST_EACH: usize = 8;
/// How long it gets to let us in, when the server starts and after that.
const FIRST_TIME: Duration = Duration::from_secs(10);
const CONNECT_TIME: Duration = Duration::from_secs(5);
/// How long to wait for a connection of someone else.
const PATIENCE: Duration = Duration::from_secs(5);
/// After this long without any work, a connection is closed.
const UNUSED: Duration = Duration::from_secs(60);

/// Requests that wait for something else, in the middle of saving there.
static WAITING: Places = LazyLock::new(Default::default);
static MAY_WAIT: AtomicUsize = AtomicUsize::new(0);

/// Gets to one of these databases, and finds out how to talk to it.
async fn first(away: &Away, key: Option<SecretKey<'_>>) -> Result<(Database, Conn), String> {
    let to = address(away, key)?;
    let trouble = |f: &Fault| format!("cannot reach the database `{}`, which has its address in {}: {}{}", away.name, away.setting, f.why(), match f {
        Fault::Said(3159, _) => ". Add `?ssl-mode=required` to its address",
        Fault::Said(1045, _) if to.how.is_none() && to.socket.is_none() => ". If the password is right, it may only let this user in when the connection is encrypted: then add `?ssl-mode=required` to its address",
        _ => "",
    });
    let mut conn = to.enter(FIRST_TIME).await.map_err(|f| trouble(&f))?;
    conn.alone = true;
    // It forgets the password when it starts again, and then this program would not get in any more.
    if conn.remembered && !to.private() && !to.sends {
        log!("[note] The database `{}` let this program in because it remembers the password. When it has started again, {WHOLE}, and it does not get that. {INSTEAD}. The address is in {}.", away.name, away.setting);
    }
    let trouble = |f: &Fault| cannot_look(away, f);
    let sql = "SHOW VARIABLES WHERE Variable_name IN ('max_connections', 'max_user_connections', 'max_prepared_stmt_count', 'max_execution_time', 'max_statement_time', 'transaction_isolation', 'tx_isolation', 'log_bin', 'binlog_format')";
    let all = conn.once(sql, &[]).await.map_err(|f| trouble(&f))?;
    let mut says: HashMap<String, String> = HashMap::new();
    for i in 0..all.rows.len() {
        let row = all.row(i).map_err(|_| trouble(&odd()))?;
        says.insert(row.text(0).to_lowercase(), row.text(1));
    }
    let has = |name: &str| says.contains_key(name);
    let number = |name: &str| says.get(name).and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(usize::MAX);
    // The same as in our own database, as far as it knows that: quotes around names,
    // errors instead of other values, nothing special about a backslash, and UTC. The
    // server can have been told to do the rest in another way too.
    let mut setup = "SET NAMES utf8mb4, SESSION sql_mode = 'ANSI_QUOTES,STRICT_ALL_TABLES,NO_BACKSLASH_ESCAPES,NO_UNSIGNED_SUBTRACTION,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION', \
        SESSION time_zone = '+00:00', SESSION autocommit = 1, SESSION completion_type = 0, SESSION wait_timeout = 100, SESSION lock_wait_timeout = 10, SESSION innodb_lock_wait_timeout = 10".to_string();
    let mut insist = "SET SESSION innodb_lock_wait_timeout = 90".to_string();
    let mut longer = format!("SET SESSION innodb_lock_wait_timeout = 90, SESSION wait_timeout = {}", crate::db::LONG_PAUSE / 1000);
    // Only one of these two has it, and each counts it in another way.
    if has("max_statement_time") {
        setup.push_str(", SESSION max_statement_time = 10");
        insist.push_str(", SESSION max_statement_time = 90");
        longer.push_str(&format!(", SESSION max_statement_time = {}", crate::db::LONG_QUERY / 1000));
    } else if has("max_execution_time") {
        setup.push_str(", SESSION max_execution_time = 10000");
        insist.push_str(", SESSION max_execution_time = 90000");
        longer.push_str(&format!(", SESSION max_execution_time = {}", crate::db::LONG_QUERY));
    }
    // With the old way to pass changes on to a copy, it refuses them otherwise. Then
    // whoever waited for a `lock` goes on with what was there before that.
    let by_words = says.get("log_bin").is_some_and(|v| v == "ON") && says.get("binlog_format").is_some_and(|v| v == "STATEMENT");
    if let Some(name) = ["transaction_isolation", "tx_isolation"].into_iter().find(|n| has(n)).filter(|_| !by_words) {
        setup.push_str(&format!(", SESSION {name} = 'READ-COMMITTED'"));
    }
    conn.tell(&setup).await.map_err(|f| trouble(&f))?;
    let room = (number("max_connections").min(number("max_user_connections")) / PART_OF_ALL).max(1);
    let remembers = number("max_prepared_stmt_count");
    Ok((Database { name: away.name, to, setup, insist, longer, room, each: 1, patient: 1, remembers, most: REMEMBERED.0, by_words }, conn))
}
fn address(away: &Away, key: Option<SecretKey<'_>>) -> Result<Address, String> {
    Address::read(key.map_or("", |k| k.0)).map_err(|e| format!("{} {e}", away.setting))
}
/// Whether all addresses look like one.
pub(crate) fn readable(all: &[Away], keys: Vec<Option<SecretKey<'_>>>) -> Result<(), String> {
    all.iter().zip(keys).try_for_each(|(away, key)| address(away, key).map(drop))
}
/// Gets all of them ready when the server starts. It starts all the same when tables
/// do not match the program: whoever changed them did not ask us, and most pages may
/// still work. Also gives the most threads that there are connections for.
pub(crate) async fn reach(all: &[Away], keys: Vec<Option<SecretKey<'_>>>) -> Result<(Vec<Database>, usize), String> {
    let mut out = vec![];
    for (away, key) in all.iter().zip(keys) {
        let (database, mut conn) = first(away, key).await?;
        let (problems, _) = compare(&mut conn, away, database.by_words).await.map_err(|f| cannot_look(away, &f))?;
        problems.iter().for_each(|p| log!("[note] The program does not match a table in the database `{}`: {p}.", away.name));
        out.push(database);
        conn.leave().await;
    }
    let most = out.iter().map(|d| d.room).min().unwrap_or(usize::MAX);
    Ok((out, most))
}
fn cannot_look(away: &Away, why: &Fault) -> String {
    format!("cannot look at the tables of the database `{}`: {}", away.name, why.why())
}
/// Divides the connections, once it is clear how many threads there are, and how many
/// `jobs` run at the same time.
pub(crate) fn divide(all: &mut [Database], threads: usize, jobs: usize) {
    for d in all.iter_mut() {
        d.each = (d.room.saturating_sub(jobs) / threads).clamp(1, MOST_EACH);
        d.patient = (d.each / 2).max(1);
        d.most = (d.remembers / PART_OF_ALL / (d.each * threads + jobs)).clamp(REMEMBERED.0, REMEMBERED.1);
    }
    MAY_WAIT.store(all.iter().map(|d| d.patient * threads).sum(), Relaxed);
}

/// The connections of one thread to one of these databases. Unlike with our own, each
/// works on one query at a time, because that is all it can do.
pub(crate) struct Pool {
    all: Arc<Vec<Database>>,
    n: usize,
    idle: RefCell<Vec<Conn>>,
    places: Arc<Semaphore>,
    parts: Parts,
    /// For requests that keep one while they wait for something else.
    patience: Arc<Semaphore>,
    /// Whether these are for jobs.
    long: bool,
}
/// The visitors who have connections of a pool, or wait for one. Each query keeps one until it
/// is done, so whoever asks for a few slow ones would have all of them. One visitor gets
/// half, and waits for the next.
type Parts = Rc<RefCell<HashMap<IpAddr, Arc<Semaphore>>>>;
struct Mine {
    who: IpAddr,
    turn: Option<OwnedSemaphorePermit>,
    all: Parts,
}
impl Drop for Mine {
    fn drop(&mut self) {
        drop(self.turn.take());
        let mut all = self.all.borrow_mut();
        // Only the list itself still knows them.
        if all.get(&self.who).is_some_and(|line| Arc::strong_count(line) == 1) {
            all.remove(&self.who);
        }
    }
}
/// The place of a connection. It is there until the connection has nothing to do any more.
struct Seat {
    _place: OwnedSemaphorePermit,
    _mine: Option<Mine>,
}
/// What one request changes there.
pub(crate) struct Tx {
    /// `None` once it is given back, or of no use any more.
    conn: Option<Conn>,
    pool: Rc<Pool>,
    place: Option<Seat>,
    aside: Option<(Place, OwnedSemaphorePermit)>,
    /// Whether it is in the middle of a query, and whether it has changed anything.
    busy: bool,
    wrote: bool,
}

impl Pool {
    /// Those of a thread. For the one with the jobs, `jobs` is how many of them run at
    /// the same time.
    pub(crate) fn all(all: &Arc<Vec<Database>>, jobs: Option<usize>) -> Vec<Rc<Pool>> {
        let one = |(n, d): (usize, &Database)| {
            let (each, patient) = (jobs.unwrap_or(d.each), d.patient);
            Rc::new(Pool { all: all.clone(), n, idle: RefCell::default(), places: Arc::new(Semaphore::new(each)), parts: Parts::default(), patience: Arc::new(Semaphore::new(patient)), long: jobs.is_some() })
        };
        all.iter().enumerate().map(one).collect()
    }
    fn database(&self) -> &Database {
        &self.all[self.n]
    }
    /// A place for one of `who`. Nobody counts them where that is not known, as for jobs.
    async fn place(&self, who: Option<IpAddr>, until: tokio::time::Instant) -> Result<Seat, Fault> {
        async fn turn(line: Arc<Semaphore>, until: tokio::time::Instant) -> Result<OwnedSemaphorePermit, Fault> {
            timeout_at(until, line.acquire_owned()).await.ok().and_then(Result::ok).ok_or(Fault::Ours(Stop::Busy))
        }
        let mut mine = None;
        if let Some(who) = who.filter(|_| !self.long) {
            let line = self.parts.borrow_mut().entry(who).or_insert_with(|| Arc::new(Semaphore::new((self.database().each / 2).max(1)))).clone();
            let mine = mine.insert(Mine { who, turn: None, all: self.parts.clone() });
            mine.turn = Some(turn(line, until).await?);
        }
        Ok(Seat { _place: turn(self.places.clone(), until).await?, _mine: mine })
    }
    /// One that is open already, or a new one, and which of the two it is.
    async fn connection(&self) -> Result<(Conn, bool), Fault> {
        loop {
            let Some(mut c) = self.idle.borrow_mut().pop() else { break };
            if c.open() {
                return Ok((c, false));
            }
        }
        let d = self.database();
        let mut conn = d.to.enter(CONNECT_TIME).await?;
        conn.most = d.most;
        conn.tell(&d.setup).await?;
        if self.long {
            conn.tell(&d.longer).await?;
        }
        Ok((conn, true))
    }
    fn put_back(&self, mut c: Conn) {
        if !c.spent {
            c.since = Instant::now();
            self.idle.borrow_mut().push(c);
        }
    }
    async fn read(&self, who: Option<IpAddr>, q: &Ask, with: &Filled<'_>) -> Result<Answer, Fault> {
        let place = self.place(who, tokio::time::Instant::now() + PATIENCE).await?;
        let mut reading = Reading { conn: None, place: Some(place) };
        loop {
            let (conn, new) = self.connection().await?;
            let done = reading.conn.insert(conn).ask(q, with, false).await;
            let conn = reading.conn.take();
            match done {
                // The database can have closed it at that very moment. Reading again
                // changes nothing.
                Err(Fault::Lost(_)) if !new => {}
                Ok(_) | Err(Fault::Said(..)) => {
                    conn.into_iter().for_each(|c| self.put_back(c));
                    return done;
                }
                _ => return done,
            }
        }
    }
    async fn begin(self: &Rc<Self>, who: Option<IpAddr>, until: tokio::time::Instant) -> Result<Tx, Fault> {
        let place = self.place(who, until).await?;
        loop {
            let (mut conn, new) = self.connection().await?;
            match conn.tell("START TRANSACTION").await {
                Err(Fault::Lost(_)) if !new => {}
                Err(why) => return Err(why),
                Ok(()) => return Ok(Tx { conn: Some(conn), pool: self.clone(), place: Some(place), aside: None, busy: false, wrote: false }),
            }
        }
    }
    /// Closes those that nobody has used for a while.
    pub(crate) fn rest(&self) {
        let mut idle = self.idle.borrow_mut();
        while let Some(i) = idle.iter().position(|c| c.since.elapsed() > UNUSED) {
            tokio::task::spawn_local(idle.swap_remove(i).leave());
        }
    }
}

/// A connection that reads something, with its place.
struct Reading {
    conn: Option<Conn>,
    place: Option<Seat>,
}
impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            tokio::task::spawn_local(conn.left(self.place.take()));
        }
    }
}

impl Tx {
    /// Leaves its place to others while it waits for something else, if it can.
    fn step_aside(&mut self, cx: &Ctx) -> Result<(), Stop> {
        if self.aside.is_none() {
            let place = Place::take(&WAITING, cx.req.visitor(), 1, MAY_WAIT.load(Relaxed)).ok_or(Stop::Busy)?;
            let turn = self.pool.patience.clone().try_acquire_owned().map_err(|_| Stop::Busy)?;
            self.aside = Some((place, turn));
        }
        Ok(())
    }
    /// Gets as long as it needs for everything, and nobody else gets this connection.
    async fn insist(&mut self) -> Result<(), Fault> {
        let Some(conn) = &mut self.conn else { return Ok(()) };
        conn.spent = true;
        self.busy = true;
        conn.tell(&self.pool.database().insist).await?;
        self.busy = false;
        Ok(())
    }
    /// Saves it. When the answer gets lost, nobody can say whether it is saved: there
    /// is nothing to ask the database about that afterwards.
    async fn commit(mut self, limit: Duration) -> Result<(), Fault> {
        let Some(mut conn) = self.conn.take() else { return Err(Fault::Lost("the connection is gone".into())) };
        let done = timeout(limit, conn.tell("COMMIT")).await.unwrap_or_else(|_| Err(Fault::Lost(format!("no answer within {} seconds", limit.as_secs()))));
        if done.is_ok() {
            self.pool.put_back(conn);
        }
        done
    }
}
/// Anything that is not an explicit commit takes everything back.
impl Drop for Tx {
    fn drop(&mut self) {
        let Some(mut conn) = self.conn.take() else { return };
        let (pool, places) = (self.pool.clone(), (self.place.take(), self.aside.take()));
        // In the middle of something, closing the connection does that.
        if self.busy {
            tokio::task::spawn_local(conn.left(places));
            return;
        }
        tokio::task::spawn_local(async move {
            if let Ok(Ok(())) = timeout(CONNECT_TIME, conn.tell("ROLLBACK")).await {
                pool.put_back(conn);
            }
            drop(places);
        });
    }
}

// ---- for a request ---------------------------------------------------------------------

/// What a request asks one of these databases.
pub struct On<'c, 'a> {
    cx: &'c Ctx<'a>,
    n: usize,
}
impl<'a> On<'_, 'a> {
    /// Reads go to any connection. A request that saves has one of its own, from the
    /// first query to the end.
    async fn ask(&self, q: &Ask, given: &[Arg<'_>], writes: bool) -> Result<Answer, Fault> {
        let cx = self.cx;
        let pool = cx.pool.away.get().and_then(|all| all.get(self.n)).ok_or_else(|| Fault::Ours(Stop::Internal("this database is not ready".into())))?;
        let with = q.values(given)?;
        // Behind a proxy that nobody told us about, all of them look like one. And whoever has
        // to go on does not wait for others.
        let who = Some(cx.req.visitor()).filter(|who| !cx.sure() && !(PROXIES.load(Relaxed) == 0 && local(*who)));
        if *cx.method() == hyper::Method::GET {
            return pool.read(who, q, &with).await;
        }
        let open = cx.take_away(self.n);
        let mut tx = match open {
            Some(tx) => tx,
            None => {
                let until = if cx.sure() { cx.until.get() } else { tokio::time::Instant::now() + PATIENCE };
                let mut tx = loop {
                    match pool.begin(who, until).await {
                        // It may only be full, or starting again.
                        Err(_) if cx.sure() => sleep(Duration::from_secs(1)).await,
                        tx => break tx?,
                    }
                };
                if cx.sure() && !cx.at_work() {
                    let _ = tx.step_aside(cx);
                    tx.insist().await?;
                }
                tx
            }
        };
        let Some(conn) = &mut tx.conn else { return Err(Fault::Lost("the connection is gone".into())) };
        (tx.busy, tx.wrote) = (true, tx.wrote | writes);
        let done = conn.ask(q, &with, cx.sure()).await;
        if matches!(done, Ok(_) | Err(Fault::Said(..))) {
            tx.busy = false;
        }
        cx.away.borrow_mut().push((self.n, tx));
        done
    }
    /// `read` makes a value of the program from a row.
    pub async fn all<T: Copy + 'a>(&self, q: &Ask, given: &[Arg<'_>], read: impl Fn(&'a Bump, &Row<'_>) -> Result<T, Stop>) -> Result<&'a [T], Stop> {
        let answer = self.ask(q, given, false).await.map_err(|f| f.stop(true))?;
        let mut out = List::with_capacity_in(answer.rows.len(), self.cx.arena);
        for i in 0..answer.rows.len() {
            out.push(read(self.cx.arena, &answer.row(i)?)?);
        }
        Ok(out.into_bump_slice())
    }
    pub async fn one<T>(&self, q: &Ask, given: &[Arg<'_>], read: impl Fn(&'a Bump, &Row<'_>) -> Result<T, Stop>) -> Result<Option<T>, Stop> {
        let answer = self.ask(q, given, false).await.map_err(|f| f.stop(true))?;
        if answer.rows.is_empty() { Ok(None) } else { read(self.cx.arena, &answer.row(0)?).map(Some) }
    }
    pub async fn count(&self, q: &Ask, given: &[Arg<'_>]) -> Result<i64, Stop> {
        Ok(self.one(q, given, |a, r| far(a, r, 0, "a count")).await?.unwrap_or(0))
    }
    pub async fn exec(&self, q: &Ask, given: &[Arg<'_>]) -> Result<i64, Stop> {
        self.ask(q, given, true).await.map(|a| a.changed as i64).map_err(|f| f.stop(false))
    }
    /// Adds a row, and gives the id that the database made for it. `None` if it did not
    /// add one, also when there is one like it and the program expects that.
    pub async fn insert(&self, q: &Ask, given: &[Arg<'_>], clash: bool) -> Result<Option<i64>, Stop> {
        match self.ask(q, given, true).await {
            Ok(a) => Ok((a.changed > 0).then_some(a.id as i64)),
            Err(Fault::Said(1062 | 1586, _)) if clash => Ok(None),
            Err(why) => Err(why.stop(false)),
        }
    }
}
impl<'a> Ctx<'a> {
    /// To ask the database `n` of those that belong to other programs.
    pub fn on(&self, n: usize) -> On<'_, 'a> {
        On { cx: self, n }
    }
    fn take_away(&self, n: usize) -> Option<Tx> {
        let mut all = self.away.borrow_mut();
        all.iter().position(|a| a.0 == n).map(|i| all.swap_remove(i).1)
    }
    /// See `step_aside` and `insist`, which do this for our own database.
    pub(crate) fn step_aside_there(&self) -> Result<(), Stop> {
        self.away.borrow_mut().iter_mut().try_for_each(|(_, tx)| tx.step_aside(self))
    }
    pub(crate) async fn insist_there(&self) -> Result<(), Stop> {
        for (n, mut tx) in self.away.take() {
            tx.insist().await.map_err(|f| f.stop(false))?;
            self.away.borrow_mut().push((n, tx));
        }
        Ok(())
    }
    /// Saves what this request changed there, one after the other, before `ours` does.
    /// Gives the names of the databases that have it then.
    pub(crate) async fn save_there(&self, ours: Option<&crate::db::Tx>, limit: Duration) -> Result<Vec<&'static str>, Stop> {
        let (mut all, looked): (Vec<_>, Vec<_>) = self.away.take().into_iter().partition(|(_, tx)| tx.wrote);
        self.away.replace(looked);
        if all.is_empty() {
            return Ok(vec![]);
        }
        if let Some(ours) = ours {
            ours.ready(limit).await?;
        }
        // Each saves by itself. So a visitor who hangs up now cannot end this halfway.
        if let Some(sure) = &self.req.sure {
            sure.stay();
        }
        all.sort_by_key(|a| a.0);
        let mut saved = vec![];
        for (_, tx) in all {
            let name = tx.pool.database().name;
            match tx.commit(limit).await {
                Ok(()) => saved.push(name),
                Err(why @ Fault::Said(..)) if saved.is_empty() => return Err(why.stop(false)),
                Err(why) => {
                    let more = if saved.is_empty() { String::new() } else { format!(", and {} has its part already", saved.join(" and ")) };
                    log!("[error] database `{name}`: {} while saving. Nobody knows whether this is saved there{more}", why.why().escape_debug());
                    return Err(Stop::Refused(500, crate::db::UNSURE));
                }
            }
        }
        Ok(saved)
    }
}

// ---- the tables that are there --------------------------------------------------------------

/// A column that the database has.
struct Found {
    name: String,
    /// Its type, like `varchar`, and all of that, like `varchar(40)`.
    ty: String,
    whole: String,
    null: bool,
    /// Whether the database fills it in when an insert leaves it out, and whether it
    /// counts.
    filled: bool,
    counts: bool,
    decimals: String,
    readable: bool,
    fillable: bool,
    /// How texts in there are compared, like `utf8mb4_general_ci`.
    letters: String,
    /// Whether the database works it out from other columns, so nobody can write to it.
    made: bool,
}
impl Found {
    /// What an enum can be, or each thing in a set.
    fn choices(&self) -> Vec<String> {
        let mut all = vec![];
        let mut rest = self.whole.strip_prefix(&format!("{}(", self.ty)).filter(|_| ["enum", "set"].contains(&self.ty.as_str())).unwrap_or("").chars().peekable();
        while rest.next_if_eq(&'\'').is_some() {
            let mut one = String::new();
            // Two quotes are one that is a part of the text.
            while let Some(c) = rest.next().filter(|c| *c != '\'' || rest.next_if_eq(&'\'').is_some()) {
                one.push(c);
            }
            all.push(one);
            rest.next_if_eq(&',');
        }
        all
    }
    /// Whether it can be `0000-00-00`, which is `none` here, although it is never
    /// empty there.
    fn has_days(&self) -> bool {
        ["date", "datetime", "timestamp"].contains(&self.ty.as_str())
    }
    /// How a program can write its type. The most likely one is the first.
    fn suits(&self) -> Vec<String> {
        let all: &[&str] = match self.ty.as_str() {
            "tinyint" if self.whole.starts_with("tinyint(1)") => &["Bool", "Int"],
            "tinyint" => &["Int", "Bool"],
            "smallint" | "mediumint" | "int" | "bigint" | "year" => &["Int"],
            "bit" if self.whole == "bit(1)" => &["Bool"],
            "float" | "double" => &["Float"],
            "decimal" => return vec![format!("Decimal<{}>", self.decimals)],
            "date" => &["Date"],
            "time" => &["TimeOfDay"],
            "datetime" | "timestamp" => &["Time"],
            "uuid" => &["Uuid", "Text"],
            "char" if self.whole == "char(36)" => &["Uuid", "Text"],
            "char" | "varchar" | "enum" | "set" => &["Text"],
            // MariaDB keeps JSON in one of these.
            "tinytext" | "text" | "mediumtext" | "longtext" => &["Text", "JSON"],
            "json" => &["JSON"],
            _ => &[],
        };
        all.iter().map(|t| t.to_string()).collect()
    }
    /// Whether the program can take it for this type, which is written the way that our
    /// own database does.
    fn fits(&self, sql: &str) -> bool {
        let wanted = match sql {
            "bigint" => "Int",
            "boolean" => "Bool",
            "double precision" => "Float",
            "date" => "Date",
            "time without time zone" => "TimeOfDay",
            "timestamp with time zone" => "Time",
            "uuid" => "Uuid",
            "text" => "Text",
            s if s == "jsonb" || s.ends_with("[]") => "JSON",
            s => return self.ty == "decimal" && s.starts_with("numeric(") && s.ends_with(&format!(",{})", self.decimals)),
        };
        self.suits().iter().any(|s| s == wanted)
    }
}
const IS_IT: &str = "table_schema = COALESCE(?, DATABASE()) AND table_name = ?";
const COLUMNS: &str = "SELECT column_name, data_type, column_type, is_nullable = 'YES', column_default IS NOT NULL OR is_nullable = 'YES' OR extra LIKE '%auto_increment%' OR extra LIKE '%GENERATED%', \
     extra LIKE '%auto_increment%', COALESCE(numeric_scale, 0), privileges LIKE '%select%', privileges LIKE '%insert%', COALESCE(collation_name, ''), extra LIKE '%STORED GENERATED%' OR extra LIKE '%VIRTUAL GENERATED%' FROM information_schema.columns WHERE ";
const INDEXES: &str = "SELECT index_name, non_unique = 0, COALESCE(column_name, '') FROM information_schema.statistics WHERE ";

/// What does not go with the program, and what would only be better in another way.
async fn compare(conn: &mut Conn, away: &Away, by_words: bool) -> Result<(Vec<String>, Vec<String>), Fault> {
    let (mut problems, mut notes) = (vec![], vec![]);
    let mut seen: Vec<(&Table, Vec<Found>)> = vec![];
    let mut names: Vec<(&str, Vec<String>)> = vec![];
    for t in away.tables {
        let (at, name) = t.name.split_once('.').map_or((Arg::None, t.name), |(at, name)| (Arg::Text(at), name));
        let of = [at, Arg::Text(name)];
        let mut ask = async |sql: &str, more: &str| -> Result<Vec<Vec<String>>, Fault> {
            let all = conn.once(&format!("{sql}{IS_IT}{more}"), &of).await?;
            (0..all.rows.len()).map(|i| all.row(i).map_err(Fault::Ours).map(|r| (0..r.0.len()).map(|i| r.text(i)).collect())).collect()
        };
        let yes = |s: &String| s == "1";
        let all: Vec<Found> = ask(COLUMNS, " ORDER BY ordinal_position").await?.into_iter().map(|c| Found {
            null: yes(&c[3]), filled: yes(&c[4]), counts: yes(&c[5]), readable: yes(&c[7]), fillable: yes(&c[8]), name: c[0].clone(), ty: c[1].to_lowercase(), whole: c[2].clone(), decimals: c[6].clone(), letters: c[9].clone(), made: yes(&c[10]),
        }).collect();
        // Each index, with its columns in their order.
        let mut indexes: Vec<(String, bool, Vec<String>)> = vec![];
        for i in ask(INDEXES, " ORDER BY index_name, seq_in_index").await? {
            match indexes.last_mut().filter(|x| x.0 == i[0]) {
                Some(x) => x.2.push(i[2].clone()),
                None => indexes.push((i[0].clone(), yes(&i[1]), vec![i[2].clone()])),
            }
        }
        let kind = ask("SELECT table_type, COALESCE((SELECT e.transactions FROM information_schema.engines e WHERE e.engine = tables.engine), ''), COALESCE(engine, ''), table_schema, table_name FROM information_schema.tables WHERE ", "").await?;
        let mut kind = kind.into_iter().next().unwrap_or_default();
        judge(t, &all, &indexes, &kind, &mut problems, &mut notes);
        // What the program says about one of them would not hold for the other.
        let name = kind.split_off(kind.len().min(3));
        if let Some((other, _)) = names.iter().find(|(_, n)| *n == name && !name.is_empty()) {
            problems.push(format!("{other} and {} are two names for the same table", t.name));
        }
        names.push((t.name, name));
        seen.push((t, all));
    }
    for (t, all) in &seen {
        for c in t.columns.iter().filter(|c| c.sql == "text") {
            let letters = |all: &[Found], name: &str| all.iter().find(|f| f.name.eq_ignore_ascii_case(name)).map(|f| f.letters.clone());
            let (Some(to), Some(ours)) = (c.refs, letters(all, c.name)) else { continue };
            // It would lead to a row of someone else, and the right to see that one.
            if !ours.ends_with("_bin") && seen.iter().find(|s| s.0.name == to.table).and_then(|s| letters(&s.1, to.id)).as_ref() != Some(&ours) {
                problems.push(looser(t.name, c, &ours));
            }
        }
    }
    if by_words && away.asks.iter().any(|q| q.locks()) {
        problems.push("it passes changes on to a copy with `binlog_format = STATEMENT`, and then nobody who waits for a `lock` sees what the one before them did. Set that to `ROW` or `MIXED` there".into());
    }
    // When a table does not fit, this only says the same once more.
    for q in away.asks.iter().filter(|_| problems.is_empty()) {
        let sql = q.example();
        match conn.prepare(&sql).await {
            Err(why @ Fault::Said(..)) => {
                problems.push(format!("the database does not take a query of the program: {}, in {}", why.why(), sql.chars().take(400).collect::<String>()));
                break;
            }
            known => _ = known?,
        }
    }
    // There are names in it that someone else chose.
    let lines = |all: Vec<String>| all.iter().map(|l| one_line(l)).collect();
    Ok((lines(problems), lines(notes)))
}
fn judge(t: &Table, all: &[Found], indexes: &[(String, bool, Vec<String>)], kind: &[String], problems: &mut Vec<String>, notes: &mut Vec<String>) {
    let table = t.name;
    if all.is_empty() {
        problems.push(format!("there is no table {table}, or this user of the database may not use any of its columns"));
        return;
    }
    // A view has no indexes, and its columns can say that they are never empty when they are.
    let plain = kind.first().is_some_and(|k| k.contains("TABLE"));
    let find = |name: &str| all.iter().find(|f| f.name.eq_ignore_ascii_case(name));
    let missing = |name: &str| format!("{table} has no column {name}. It has {}", all.iter().take(60).map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "));
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let unique = |names: &[&str]| indexes.iter().any(|(_, unique, on)| *unique && on.iter().all(|c| names.iter().any(|n| same(n, c))));
    if !t.key.sql.is_empty() {
        match find(t.key.name) {
            None => problems.push(missing(t.key.name) + ". If another one says which row it is, write `id: Int as \"...\"`. If none does, write `id: none`"),
            Some(f) if !f.fits(t.key.sql) => {
                let how = match f.suits().first().map(String::as_str) {
                    Some(s @ ("Int" | "Uuid" | "Text")) => format!("write `id: {s}`"),
                    _ => "a program can only use a whole number, a uuid or a text for that. Write `id: none`".into(),
                };
                problems.push(format!("{table}.{} is {}, so {how}", f.name, f.whole));
            }
            Some(f) if plain && !unique(&[t.key.name]) => problems.push(format!("two rows of {table} can have the same {}, so it is no id. Write `id: none`", f.name)),
            Some(f) if t.inserts && t.key.sql == "bigint" && !f.counts => {
                problems.push(format!("the program adds rows to {table}, but the database does not give them a {}. Whoever takes care of that table has to change that", f.name));
            }
            Some(_) => {}
        }
    }
    for c in t.columns {
        let Some(f) = find(c.name) else {
            problems.push(missing(c.name));
            continue;
        };
        let says = c.says.trim_end_matches('?');
        if !f.fits(c.sql) {
            problems.push(match f.suits().first() {
                Some(w) if w == "JSON" => format!("{table}.{} is {}, so its type is a list or a `type`, and not `{}`", c.name, f.whole, c.says),
                Some(w) => format!("{table}.{} is {}, so its type is `{w}{}` and not `{}`", c.name, f.whole, if f.null { "?" } else { "" }, c.says),
                None => format!("{table}.{} is {}, which a program cannot use. Leave it out", c.name, f.whole),
            });
        } else if plain && f.null && !c.null {
            problems.push(format!("{table}.{} can be empty, so its type is `{says}?`", c.name));
        } else if plain && !f.null && c.null && !f.has_days() {
            problems.push(format!("{table}.{} is never empty, so its type is `{says}`", c.name));
        }
        let (there, ours) = (f.choices(), c.choices);
        if c.writes && f.made {
            problems.push(format!("{table}.{} is worked out by the database, and the program writes to it. Leave it out of what the program adds and changes", c.name));
        }
        // An enum of a program is one of its choices, and each of them has a name.
        let unlike = if f.ty == "set" { Some("a set, which can be more than one of its choices at once") } else { there.iter().any(String::is_empty).then_some("an enum with an empty choice") };
        if let (true, Some(what), true) = (c.writes, unlike, ours.is_empty()) {
            problems.push(format!("{table}.{} is {what}, and the program writes to it. There, a text like `2` is the second choice, and no type of a program says what this is. Leave it out of what the program adds and changes", c.name));
        } else if c.writes && !there.is_empty() && ours.is_empty() {
            let all: Vec<_> = there.iter().take(20).map(|l| format!("`{l}`")).collect();
            problems.push(format!("{table}.{} is an enum, and the program writes to it. There, a text like `2` is the second choice, so its type is an enum of {}: `enum State {{ Paid as \"paid\" }}`", c.name, all.join(", ")));
        }
        if !there.is_empty() && !ours.is_empty() {
            let list = |all: Vec<&str>| all.iter().map(|l| format!("`{l}`")).collect::<Vec<_>>().join(", ");
            let more: Vec<&str> = there.iter().map(String::as_str).filter(|l| !ours.contains(l)).collect();
            let fewer: Vec<&str> = ours.iter().copied().filter(|l| !there.iter().any(|t| t == l)).collect();
            if !more.is_empty() {
                problems.push(format!("{table}.{} can also be {} there. Add that to the enum", c.name, list(more)));
            }
            if !fewer.is_empty() {
                problems.push(format!("{table}.{} cannot be {} there. Take that out of the enum, or say what it is called: `Paid as \"paid\"`", c.name, list(fewer)));
            }
        }
        if !f.readable || t.inserts && !f.fillable {
            let (what, may) = if f.readable { ("fill in", "INSERT") } else { ("read", "SELECT") };
            problems.push(format!("this user of the database may not {what} {table}.{}: GRANT {may} ON {} TO ...", c.name, table.replace('.', "`.`")));
        }
        if plain && c.unique && !unique(&[c.name]) {
            problems.push(format!("two rows of {table} can have the same {}, so it is not `unique`", c.name));
        }
    }
    for u in t.uniques.iter().map(|u| names_in(u).collect::<Vec<_>>()).filter(|u| plain && !unique(u)) {
        problems.push(format!("two rows of {table} can have the same {} together, so that is not `unique`", u.join(", ")));
    }
    for f in all.iter().filter(|f| t.inserts && !f.filled && !same(&f.name, t.key.name) && !t.columns.iter().any(|c| same(c.name, &f.name))) {
        problems.push(match f.suits().first() {
            Some(w) if w != "JSON" => format!("the program adds rows to {table} without {0}, which the database requires. Add it to the table in the program: `{0}: {w}`", f.name),
            _ => format!("the program adds rows to {table} without {}, which the database requires", f.name),
        });
    }
    let links = t.columns.iter().filter(|c| c.refs.is_some()).map(|c| vec![c.name]);
    for mut want in links.chain(t.indexes.iter().map(|i| names_in(i).collect())).filter(|_| plain) {
        // There, the id follows what is in an index anyway.
        want.pop_if(|last| same(last, t.key.name));
        let has = |on: &Vec<String>| on.len() >= want.len() && on.iter().zip(&want).all(|(a, b)| same(a, b));
        if !indexes.iter().any(|i| has(&i.2)) {
            let columns: Vec<_> = want.iter().map(|w| format!("`{w}`")).collect();
            notes.push(format!("{table} has no index on {}, so pages that go by it get slower with every row: CREATE INDEX {} ON {} ({})", want.join(", "), want.join("_"), table, columns.join(", ")));
        }
    }
    if kind.get(1).is_some_and(|k| k == "NO") {
        notes.push(format!("{table} is kept by {}, which cannot take anything back. When a page saves something there and then fails, that stays", kind[2]));
    }
}
/// For `oplang tables`: what is in each of these databases that this program has not.
#[cfg(debug_assertions)]
pub(crate) async fn tables(all: &[Away], keys: Vec<Option<SecretKey<'_>>>) -> Result<String, String> {
    use crate::tables::{write, Col, There};
    let mut out = String::new();
    for (away, key) in all.iter().zip(keys) {
        let mut conn = first(away, key).await?.1;
        let mut ask = async |sql: &str| -> Result<Vec<Vec<String>>, String> {
            let all = conn.once(sql, &[]).await.map_err(|f| cannot_look(away, &f))?;
            (0..all.rows.len()).map(|i| all.row(i).map(|r| (0..r.0.len()).map(|i| r.text(i)).collect()).map_err(|_| cannot_look(away, &odd()))).collect()
        };
        let mut there: Vec<There> = vec![];
        for t in ask("SELECT table_name, table_type LIKE '%TABLE%' FROM information_schema.tables WHERE table_schema = DATABASE() ORDER BY table_name LIMIT 2000").await? {
            if !away.tables.iter().any(|a| a.name.eq_ignore_ascii_case(&t[0])) {
                there.push(There { name: t[0].clone(), kept: t[1] == "1", ..There::default() });
            }
        }
        let at = |there: &[There], name: &str| there.iter().position(|t| t.name == name);
        for c in ask("SELECT table_name, column_name, data_type, column_type, is_nullable = 'YES', COALESCE(numeric_scale, 0), privileges LIKE '%select%', COALESCE(collation_name, ''), COALESCE(character_maximum_length, 0) \
             FROM information_schema.columns WHERE table_schema = DATABASE() ORDER BY table_name, ordinal_position").await? {
            let Some(i) = at(&there, &c[0]) else { continue };
            let f = Found { name: c[1].clone(), ty: c[2].to_lowercase(), whole: c[3].clone(), null: c[4] == "1", filled: true, counts: false, decimals: c[5].clone(), readable: c[6] == "1", fillable: true, letters: c[7].clone(), made: false };
            // As an id, that is a uuid. Anywhere else, it is a text.
            let says = f.suits().into_iter().find(|s| s != "Uuid").filter(|s| s != "JSON" && s.strip_prefix("Decimal<").is_none_or(|n| n.trim_end_matches('>').parse::<u32>().is_ok_and(|n| n <= 12)));
            let labels = if f.ty == "enum" { f.choices() } else { vec![] };
            // Those sizes are in bytes, and nobody chose them.
            let max = c[8].parse().ok().filter(|_| f.ty == "varchar" || f.ty == "char");
            let sql = if ["uuid", "json"].contains(&f.ty.as_str()) { f.ty.clone() } else { f.whole.clone() };
            let loose = if f.letters.ends_with("_bin") { String::new() } else { f.letters.clone() };
            there[i].columns.push(Col { name: f.name, sql, says, null: f.null, max, labels, loose, readable: f.readable });
        }
        let mut indexes: Vec<(String, String, bool, Vec<String>)> = vec![];
        // One that goes by a part of a text, or by what is worked out, says less than its columns do.
        for x in ask("SELECT table_name, index_name, non_unique = 0, COALESCE(column_name, ''), sub_part IS NOT NULL OR column_name IS NULL OR index_type <> 'BTREE' FROM information_schema.statistics \
             WHERE table_schema = DATABASE() ORDER BY table_name, index_name, seq_in_index").await? {
            let on = if x[4] == "1" { String::new() } else { x[3].clone() };
            match indexes.last_mut().filter(|i| i.0 == x[0] && i.1 == x[1]) {
                Some(i) => i.3.push(on),
                None => indexes.push((x[0].clone(), x[1].clone(), x[2] == "1", vec![on])),
            }
        }
        for (table, name, unique, on) in indexes.into_iter().filter(|i| !i.3.iter().any(String::is_empty)) {
            let Some(t) = at(&there, &table).map(|i| &mut there[i]) else { continue };
            match (name.as_str(), unique) {
                ("PRIMARY", _) => t.key = on,
                (_, true) => t.uniques.push(on),
                _ => t.indexes.push(on),
            }
        }
        for l in ask("SELECT MIN(table_name), MIN(column_name), MIN(referenced_table_name), MIN(referenced_column_name) FROM information_schema.key_column_usage \
             WHERE table_schema = DATABASE() AND referenced_table_schema = DATABASE() GROUP BY table_name, constraint_name HAVING COUNT(*) = 1 ORDER BY 1, 2").await? {
            if let Some(i) = at(&there, &l[0]) {
                there[i].links.push((l[1].clone(), l[2].clone(), l[3].clone()));
            }
        }
        out += &write(&there, Some(away.name));
        conn.leave().await;
    }
    Ok(out)
}
/// Most rows that `migrate` looks at.
const LOOKED_AT: usize = 200_000;
/// What `migrate` has to say about these tables. It changes nothing in there.
pub(crate) async fn visit(all: &[Away], keys: Vec<Option<SecretKey<'_>>>) -> Result<Vec<String>, String> {
    let mut out = vec![];
    for (away, key) in all.iter().zip(keys) {
        let (database, mut conn) = first(away, key).await?;
        let (problems, mut notes) = compare(&mut conn, away, database.by_words).await.map_err(|f| cannot_look(away, &f))?;
        if !problems.is_empty() {
            let what = "Another program takes care of these tables, so change this program, or ask whoever has the other one";
            return Err(format!("the program does not match the database `{}`:\n  {}\n{what}", away.name, problems.join("\n  ")));
        }
        for t in away.tables {
            unreadable(&mut conn, away, t, &mut notes).await;
        }
        out.extend(notes.iter().map(|n| format!("Database `{}`: {n}", away.name)));
        conn.leave().await;
    }
    Ok(out)
}
/// Says how many rows have something that the program cannot read. Nothing keeps that
/// out, so there can be more of them later.
async fn unreadable(conn: &mut Conn, away: &Away, t: &Table, notes: &mut Vec<String>) {
    const NO_VALUE: &str = "something there that the program has no value for, so a page that needs that fails";
    let mut tests: Vec<(&str, String, String)> = vec![];
    // `=` goes by the letters of the column. Where those are all the same to it, nothing differs.
    let ids = t.columns.iter().map(|c| (c.name, c.sql)).chain([(t.key.name, t.key.sql)]);
    for (name, _) in ids.filter(|c| c.1 == "uuid") {
        let n = sql_name(name);
        tests.push((name, format!("{n} <> LOWER({n})"), "a uuid with capitals there. The program writes it in small letters, and this column tells those apart, so it cannot find the row by that".into()));
    }
    for c in t.columns {
        let n = sql_name(c.name);
        let mut test = |sql: String| tests.push((c.name, sql, NO_VALUE.into()));
        match c.sql {

            "date" | "timestamp with time zone" => {
                // Some have days that are only zeros, or in part.
                let zeros = if c.sql == "date" { "'0000-00-00'" } else { "'0000-00-00 00:00:00'" };
                test(format!("{n} <> {zeros} AND ({n} < '0001-01-01' OR MONTH({n}) = 0 OR DAY({n}) = 0)"));
                if !c.null {
                    tests.push((c.name, format!("{n} = {zeros}"), format!("{NO_VALUE}. There, it is only zeros. With the type `{}?` that is `none`", c.says)));
                }
            }
            "time without time zone" => test(format!("{n} < '00:00:00' OR {n} >= '24:00:00'")),
            "uuid" => test(format!("{n} NOT REGEXP '^[0-9a-fA-F]{{8}}-([0-9a-fA-F]{{4}}-){{3}}[0-9a-fA-F]{{12}}$'")),
            "text" if !c.choices.is_empty() => {
                let all: Vec<_> = c.choices.iter().map(|c| format!("'{}'", c.replace('\'', "''"))).collect();
                test(format!("CONVERT({n} USING utf8mb4) COLLATE utf8mb4_bin NOT IN ({})", all.join(", ")));
            }
            _ => {}
        }
    }
    let mut found: Vec<(i64, &str, String)> = vec![];
    let table = sql_name(t.name);
    let mut failed = None;
    if !tests.is_empty() {
        let counts: Vec<_> = tests.iter().map(|t| format!("COUNT(CASE WHEN {} THEN 1 END)", t.1)).collect();
        let columns: BTreeSet<_> = tests.iter().map(|t| sql_name(t.0)).collect();
        let few = format!("SELECT {} FROM {table} LIMIT {LOOKED_AT}", columns.into_iter().collect::<Vec<_>>().join(", "));
        match conn.once(&format!("SELECT {} FROM ({few}) AS few", counts.join(", ")), &[]).await {
            Ok(a) => found.extend(a.row(0).iter().flat_map(|r| r.0.iter().zip(&tests)).filter_map(|(n, t)| i64::take(n).map(|n| (n, t.0, t.2.clone())))),
            Err(why) => failed = Some(why),
        }
    }
    for c in t.columns.iter().filter(|c| c.email && c.sql == "text") {
        let n = sql_name(c.name);
        match conn.once(&format!("SELECT {n} FROM {table} WHERE {n} IS NOT NULL LIMIT {LOOKED_AT}"), &[]).await {
            Ok(a) => found.push(((0..a.rows.len()).filter(|i| a.row(*i).is_ok_and(|r| !parse::email(&r.text(0)))).count() as i64, c.name, NO_VALUE.into())),
            Err(why) => failed = Some(why),
        }
    }
    // The database can take them for the same, also where it looks after the links.
    for (c, to) in t.columns.iter().filter(|c| c.sql == "text").filter_map(|c| Some((c, c.refs.filter(|to| away.tables.iter().any(|t| t.name == to.table))?))) {
        let (n, id, there) = (sql_name(c.name), sql_name(to.id), sql_name(to.table));
        let few = format!("SELECT {n} AS op_link FROM {table} WHERE {n} IS NOT NULL LIMIT {LOOKED_AT}");
        let sql = format!("SELECT COUNT(*) FROM ({few}) AS few JOIN {there} op_1 ON op_1.{id} = few.op_link WHERE CAST(CONVERT(op_1.{id} USING utf8mb4) AS BINARY) <> CAST(CONVERT(few.op_link USING utf8mb4) AS BINARY)");
        match conn.once(&sql, &[]).await {
            Ok(a) => found.extend(a.row(0).iter().filter_map(|r| i64::take(r.0.first()?)).map(|n| (n, c.name, format!("the {} of a row of {} there, but written in another way, like `A` for `a`. For the program, that leads to no row", to.id, to.table)))),
            Err(why) => failed = Some(why),
        }
    }
    notes.extend(found.iter().filter(|f| f.0 > 0).map(|(n, column, what)| {
        let have = if *n == 1 { "row has" } else { "rows have" };
        format!("{}.{column}: {n} {have} {what}", t.name)
    }));
    notes.extend(failed.map(|why| format!("nobody knows whether the program can read all rows of {}: {}", t.name, why.why())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let read = |url: &str| Address::read(url).map(|a| (a.user, a.password, a.host, a.port, a.name, a.socket, a.how.is_some()));
        let at = |user: &str, password: &str, host: &str, port, name: &str, socket: Option<&str>, secret| Ok((user.into(), password.into(), host.into(), port, name.into(), socket.map(String::from), secret));
        assert_eq!(read("mysql://ann:p%40ss%2Fw%3Ard%C3%A9@localhost/shop"), at("ann", "p@ss/w:rdé", "localhost", 3306, "shop", None, false));
        assert_eq!(read("mariadb://ann@127.0.0.1:3307/shop?charset=utf8mb4"), at("ann", "", "127.0.0.1", 3307, "shop", None, false));
        assert_eq!(read("mysql://ann:a:b@[::1]:3307/shop"), at("ann", "a:b", "::1", 3307, "shop", None, false));
        assert_eq!(read("mysql://ann:x@/shop?socket=%2Frun%2Fmysqld%2Fmysqld.sock"), at("ann", "x", "", 3306, "shop", Some("/run/mysqld/mysqld.sock"), false));
        // Far away it is always encrypted, unless someone says so.
        assert_eq!(read("mysql://ann:x@db.example.com/shop"), at("ann", "x", "db.example.com", 3306, "shop", None, true));
        assert_eq!(read("mysql://ann:x@db.example.com/shop?ssl-mode=DISABLED"), at("ann", "x", "db.example.com", 3306, "shop", None, false));
        assert_eq!(read("mysql://ann:x@localhost/shop?sslmode=verify_identity"), at("ann", "x", "localhost", 3306, "shop", None, true));
        let own = std::env::temp_dir().join(format!("oplang-ca-{}", std::process::id()));
        std::fs::write(&own, "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n").unwrap();
        assert_eq!(read(&format!("mysql://ann:x@localhost/shop?ssl-ca={}", own.display())), at("ann", "x", "localhost", 3306, "shop", None, true));
        assert_eq!(read(&format!("mysql://ann:x@localhost/shop?ssl-ca={}&ssl-mode=disabled", own.display())), at("ann", "x", "localhost", 3306, "shop", None, false));
        std::fs::remove_file(&own).unwrap();
        assert!([("mysql://ann:x@h/shop", false), ("mysql://ann:x@h/shop?send-password=yes", true), ("mysql://ann:x@h/shop?ssl-mode=disabled", false)].iter().all(|(url, sends)| Address::read(url).unwrap().sends == *sends));
        for (url, why) in [("postgres://ann:hunter2@h/shop", "mysql://user"), ("mysql://hunter2", "mysql://user"), ("mysql://ann:hunter2@h", "mysql://user"), ("mysql://ann:hunter2@h/", "mysql://user"), ("mysql://:hunter2@h/shop", "mysql://user"),
            ("mysql://ann:hunter2%@h/shop", "mysql://user"), ("mysql://ann:hunter2%00@h/shop", "mysql://user"), ("mysql://ann:hunter2@h:0/shop", "mysql://user"), ("mysql://ann:hunter2@h:99999/shop", "mysql://user"), ("mysql://ann:hun/ter2@h/shop", "mysql://user"),
            ("mysql://ann:hunter2@h/shop?useSSL=true", "`usessl`"), ("mysql://ann:x@h/shop?hunter2", "an option"), ("mysql://ann:hunter2@h/shop?ssl-mode=hunter2", "`disabled` or `required`"),
            ("mysql://ann:hunter2@h/shop?send-password=hunter2", "only be `yes`"), ("mysql://ann:hunter2@h/shop?ssl-ca=/nowhere", "`ssl-ca`")] {
            let said = read(url).unwrap_err();
            assert!(said.contains(why) && !said.contains("hunter2") && !said.contains("ter2"), "{url}: {said}");
        }
    }

    #[test]
    fn queries() {
        static PARTS: &[Part] = &[Part::Sql("a = "), Part::Value(1), Part::Sql(" AND b IN ("), Part::List(0), Part::Sql(") AND "), Part::Each { list: 0, any: true, parts: &[Part::Sql("c > "), Part::It, Part::Sql(" + "), Part::Value(1)] },
            Part::Sql(" AND "), Part::Each { list: 2, any: false, parts: &[Part::Sql("d = "), Part::It] }];
        let ask = Ask { id: 0, parts: PARTS };
        let (n, x) = (Arg::Int, Arg::Text("x"));
        let (three, one) = ([n(5), n(6), n(7)], [n(9)]);
        fn filled<'g>(ask: &Ask, given: &[Arg<'g>]) -> (Vec<u32>, Vec<Arg<'g>>) {
            ask.values(given).map(|f| (f.sizes, f.values)).unwrap_or_default()
        }
        let (sizes, values) = filled(&ask, &[Arg::List(&three), x, Arg::List(&one)]);
        assert_eq!(sizes, [4, 4, 1]);
        assert_eq!(values, [x, n(5), n(6), n(7), n(7), n(5), x, n(6), x, n(7), x, n(7), x, n(9)]);
        let sql = ask.sql(&sizes);
        assert_eq!(sql, "a = ? AND b IN (?,?,?,?) AND (c > ? + ? OR c > ? + ? OR c > ? + ? OR c > ? + ?) AND (d = ?)");
        assert_eq!(sql.matches('?').count(), values.len());
        // Nothing is in an empty list, and all of its values are right.
        let (sizes, values) = filled(&ask, &[Arg::List(&[]), x, Arg::List(&[])]);
        assert_eq!((ask.sql(&sizes).as_str(), &values[..]), ("a = ? AND b IN (?) AND false AND true", &[x, Arg::None][..]));
        assert_eq!(ask.example(), "a = ? AND b IN (?) AND (c > ? + ?) AND (d = ?)");
        // The database takes 65,535 values, so a list is only filled up as long as they fit.
        static LONG: &[Part] = &[Part::Sql("a = "), Part::Value(1), Part::Sql(" AND b IN ("), Part::List(0), Part::Sql(")")];
        let long = |many: usize| Ask { id: 0, parts: LONG }.values(&[Arg::List(&vec![n(1); many]), x]).map(|f| (f.sizes[0], f.values.len(), f.common)).map_err(|f| matches!(f, Fault::Ours(Stop::Invalid(_))));
        assert_eq!([long(32_768), long(32_769), long(65_534)], [Ok((32_768, 32_769, true)), Ok((32_769, 32_770, false)), Ok((65_534, 65_535, false))]);
        assert_eq!([long(65_535), long(100_000)], [Err(true); 2]);
        // A day outside the years 1 to 9999 never goes there, alone or in a list.
        let (first, last) = (parse::days(1, 1, 1), parse::days(9999, 12, 31));
        let goes = |v: Arg| [ask.values(&[Arg::List(&[]), v, Arg::List(&[])]).is_ok(), ask.values(&[Arg::List(&[n(1), v]), x, Arg::List(&[v])]).is_ok()];
        for (v, fine) in [(Arg::Day(first), true), (Arg::Day(last), true), (Arg::Day(first - 1), false), (Arg::Day(last + 1), false), (Arg::Moment(first * DAY), true), (Arg::Moment(last * DAY + DAY - 1), true),
            (Arg::Moment(first * DAY - 1), false), (Arg::Moment(last * DAY + DAY), false), (Arg::Clock(DAY - 1), true), (Arg::Int(i64::MAX), true)] {
            assert_eq!(goes(v), [fine; 2], "{v:?}");
        }
    }

    /// One visitor gets half of the connections, and nothing is left of whoever is gone.
    #[test]
    fn shares() {
        let database = Database { name: "shop", to: Address::read("mysql://ann@localhost/shop").unwrap(), setup: String::new(), insist: String::new(), longer: String::new(), room: 9, each: 4, patient: 1, remembers: 9, most: 9, by_words: false };
        let all = Arc::new(vec![database]);
        let run = |f| tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap().block_on(f);
        run(async {
            let [pool, jobs] = [None, Some(4)].map(|jobs| Pool::all(&all, jobs).remove(0));
            let soon = || tokio::time::Instant::now() + PATIENCE;
            let [ann, bob] = [1, 2].map(|n| Some(IpAddr::from([203, 0, 113, n])));
            let first = pool.place(ann, soon()).await.ok().unwrap();
            let second = pool.place(ann, soon()).await.ok().unwrap();
            // The third one waits, and others do not.
            assert!(matches!(pool.place(ann, soon()).await, Err(Fault::Ours(Stop::Busy))));
            let [third, fourth] = [pool.place(bob, soon()).await, pool.place(None, soon()).await].map(|p| p.ok().unwrap());
            assert!(matches!(pool.place(bob, soon()).await, Err(Fault::Ours(Stop::Busy))));
            // Whoever is gone while they wait takes nothing along.
            assert!(timeout(Duration::from_secs(1), pool.place(ann, soon())).await.is_err());
            drop((first, fourth));
            let again = pool.place(ann, soon()).await.ok().unwrap();
            assert_eq!((pool.parts.borrow().len(), pool.places.available_permits()), (2, 1));
            drop((second, third, again));
            assert_eq!((pool.parts.borrow().len(), pool.places.available_permits()), (0, 4));
            // Nobody visits a job.
            let mut all = vec![];
            for _ in 0..4 {
                all.push(jobs.place(ann, soon()).await.ok().unwrap());
            }
            assert!(jobs.parts.borrow().is_empty());
        });
    }

    #[test]
    fn rows() {
        let kinds = |all: &[(u8, bool)]| all.iter().map(|k| Kind { code: k.0, unsigned: k.1 }).collect::<Vec<_>>();
        let all = kinds(&[(1, false), (2, true), (3, false), (8, true), (8, true), (4, false), (5, false), (10, false), (12, false), (7, false), (11, false), (11, false), (253, false), (12, false), (10, false), (3, false)]);
        let mut message = vec![0, 0, 0, 0b10];
        for part in [&[0xff][..], &[0xff, 0xff], &[0xfe, 0xff, 0xff, 0xff], &i64::MAX.to_le_bytes(), &u64::MAX.to_le_bytes(), &0.1f32.to_le_bytes(), &0.1f64.to_le_bytes(), &[4, 0xb1, 7, 12, 31], &[11, 0xea, 7, 3, 1, 23, 59, 58, 1, 0, 0, 0],
            &[7, 0xea, 7, 3, 1, 0, 0, 1], &[8, 0, 0, 0, 0, 0, 6, 30, 0], &[8, 1, 0, 0, 0, 0, 6, 30, 0], &[3, b'a', 0xc3, 0xa9], &[4, 0, 0, 0, 0], &[4, 0xea, 7, 2, 0]] {
            message.extend(part);
        }
        let day = parse::days(2026, 3, 1);
        let want = [Cell::Int(-1), Cell::Int(0xffff), Cell::Int(-2), Cell::Int(i64::MAX), Cell::Odd, Cell::Float(0.1), Cell::Float(0.1), Cell::Day(-1), Cell::Moment(day * DAY + 86_398_000_001), Cell::Moment(day * DAY + 1_000_000),
            Cell::Clock(23_400_000_000), Cell::Odd, Cell::Text("aé".as_bytes()), Cell::Zeros, Cell::Odd, Cell::None];
        assert_eq!(Row::read(&all, &message).unwrap().0, want);
        // Whatever is cut off or made up, it only says that it cannot read that.
        assert!((0..message.len()).all(|n| Row::read(&all, &message[..n]).is_none()));
        for seed in 0..2000u32 {
            let noise: Vec<u8> = (0..60u32).map(|i| (seed.wrapping_mul(2_654_435_761).rotate_left(i) ^ i.wrapping_mul(seed)) as u8).collect();
            _ = Row::read(&all, &noise);
            _ = said(&noise);
        }
        let arena = Bump::new();
        let one = |c: Cell<'static>| Row(vec![c]);
        assert_eq!(far::<i64>(&arena, &one(Cell::Text(b"12")), 0, "x").ok(), Some(12));
        assert_eq!(far::<Option<bool>>(&arena, &one(Cell::Text(&[1])), 0, "x").ok(), Some(Some(true)));
        assert_eq!([0, 1, 2, -1].map(|n| far::<bool>(&arena, &one(Cell::Int(n)), 0, "x").ok()), [Some(false), Some(true), Some(true), Some(true)]);
        assert_eq!(far::<Option<bool>>(&arena, &one(Cell::None), 0, "x").ok(), Some(None));
        assert_eq!(far::<Option<Date>>(&arena, &one(Cell::Zeros), 0, "x").ok(), Some(None));
        assert_eq!(far::<&str>(&arena, &one(Cell::Text("é".as_bytes())), 0, "x").ok(), Some("é"));
        assert_eq!(far::<Decimal<2>>(&arena, &one(Cell::Text(b"-1.50")), 0, "x").ok(), Some(Decimal(-150)));
        // None of these is a value that the program knows, so it says so.
        for (what, odd) in [("empty", far::<i64>(&arena, &one(Cell::None), 0, "x").is_err()), ("zero", far::<&str>(&arena, &one(Cell::Text(b"a\0b")), 0, "x").is_err()),
            ("letters", far::<&str>(&arena, &one(Cell::Text(&[0xff])), 0, "x").is_err()), ("zeros", far::<Date>(&arena, &one(Cell::Zeros), 0, "x").is_err()), ("no day", far::<Option<Date>>(&arena, &one(Cell::Odd), 0, "x").is_err()), ("not there", far::<i64>(&arena, &one(Cell::Int(1)), 1, "x").is_err())] {
            assert!(odd, "{what}");
        }
    }

    #[test]
    fn passwords() {
        let salt: Vec<u8> = (1..=20).collect();
        let hex = |method: &str, password: &str| proof(method, password, &salt).unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(NATIVE, "p@ss wörd"), "a36cf60d1604ff5b3a71562a1959e5f01fffc24d");
        assert_eq!(hex(SHA2, "p@ss wörd"), "3c1780ecd315284f33dcd2629e0771b21467b3185f93d776a28b20bd5a367df5");
        assert_eq!((hex(NATIVE, ""), hex(SHA2, "")), (String::new(), String::new()));
        // This one would send it as it is.
        assert!(proof("mysql_clear_password", "x", &salt).is_none());
        assert!(sealed("x", &salt, b"no key").is_none());
    }

    /// What a database says, in messages that each side counts.
    fn framed(all: &[Vec<u8>], first: u8) -> Vec<u8> {
        all.iter().enumerate().flat_map(|(i, m)| [&(m.len() as u32 | u32::from(first.wrapping_add(i as u8)) << 24).to_le_bytes()[..], m].concat()).collect()
    }
    fn hello(method: &str) -> Vec<u8> {
        let can = (WE_CAN | 0x8_0000).to_le_bytes();
        [&[10][..], b"8.4.0\0", &[7, 0, 0, 0], &[b's'; 8], &[0], &can[..2], &[45, 2, 0], &can[2..], &[21], &[0; 10], &[b't'; 12], &[0], method.as_bytes(), &[0]].concat()
    }
    /// Signs in to someone who says all of this, whatever they hear. Gives what they got.
    fn talk(url: &str, says: &[u8], more: bool) -> (Result<bool, String>, Vec<u8>) {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            let (here, mut there) = tokio::io::duplex(1 << 20);
            there.write_all(says).await.unwrap();
            there.shutdown().await.unwrap();
            let done = async {
                let mut conn = Address::read(url).unwrap().sign_in(Conn::new(Box::new(here))).await?;
                if more {
                    let all = conn.once("SELECT ?", &[Arg::Int(1)]).await?;
                    (0..all.rows.len()).for_each(|i| _ = all.row(i).map(|r| r.text(0)));
                }
                Ok(conn.remembered)
            }.await.map_err(|f: Fault| f.why());
            let mut got = vec![];
            there.read_to_end(&mut got).await.unwrap();
            (done, got)
        })
    }
    const KEY: &[u8] = b"\x01-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA5C7IStyjATaO+g04ahXdWuDLVz82PrVNICvGkANfX0SBZAM+1YDCSisOgkRdXEcdnEMM1yswJhFvHcaglVfL2+02M6a78ksQpcGhLQZpE1FfBxEH5U004rY/3Lyna3tCZD7OI4lYZNyd+OuBmb3YS+YWktgKOPzvU0VBI/7Mx4/jQR3CrUJ/tVdlzbshmJgJrdu2R6KkMgcIHW/Pff8efY0H0DTEIkZziPnSC8PZchNc1X7L/p2Ny4ut4Sk9ECVb1SZw30j4YAzPQxVK43RUyZmxCEOfsGlb+fKwUfnfaD1w1xNWofmpMWhzS3mkqlfZt8dvCCWJHn1qOG6yZEqARwIDAQAB\n-----END PUBLIC KEY-----\n";

    /// Whoever answers without encryption does not get the password, whatever they ask for.
    #[test]
    fn a_password_that_nobody_gets() {
        let (near, sends) = ("mysql://ann:hunter2hunter2@localhost/shop", "mysql://ann:hunter2hunter2@localhost/shop?send-password=yes");
        let ok = vec![0, 0, 0, 2, 0, 0, 0];
        let switch = |method: &str| [&[0xfe][..], method.as_bytes(), &[0], &[b'u'; 20], &[0]].concat();
        let try_all = |url, first: &str, then: &[Vec<u8>]| {
            // Ours come in between, so the numbers of theirs go up by two.
            let says = [vec![hello(first)], then.to_vec()].concat().iter().enumerate().flat_map(|(i, m)| framed(std::slice::from_ref(m), 2 * i as u8)).collect::<Vec<_>>();
            let (done, got) = talk(url, &says, false);
            assert!(!got.windows(7).any(|w| w == b"hunter2"));
            // The last message is the longest one if there is a sealed password in it.
            (done, got.len() > 256)
        };
        for then in [vec![vec![1, 4]], vec![vec![1, 4], KEY.to_vec()], vec![KEY.to_vec()], vec![switch(SHA2), vec![1, 4], KEY.to_vec()]] {
            let (done, sent) = try_all(near, SHA2, &then);
            let said = done.unwrap_err();
            assert!(said.contains("wants the password itself") && said.contains("ssl-mode=required") && said.contains("send-password=yes") && !sent, "{said}");
        }
        assert!(try_all(near, NATIVE, &[switch("mysql_clear_password")]).0.unwrap_err().contains("does not know"));
        // Whoever says that this is fine gets in, and so does everyone who need not send it.
        let (done, sent) = try_all(sends, SHA2, &[vec![1, 4], KEY.to_vec(), ok.clone()]);
        assert_eq!((done, sent), (Ok(false), true));
        assert_eq!(try_all(near, NATIVE, std::slice::from_ref(&ok)).0, Ok(false));
        assert_eq!(try_all(near, SHA2, &[switch(NATIVE), ok.clone()]).0, Ok(false));
        // There, two messages come one after the other.
        let says = [framed(&[hello(SHA2)], 0), framed(&[vec![1, 3], ok], 2)].concat();
        assert_eq!(talk(near, &says, false).0, Ok(true));
    }

    /// What it says for a query with one row, with the numbers of the messages in between.
    fn answers() -> Vec<(u8, Vec<Vec<u8>>)> {
        let ok = vec![0, 0, 0, 2, 0, 0, 0];
        let column = |code: u8| [&[3][..], b"def", &[0; 4], &[1, b'x', 0x0c, 45, 0, 9, 0, 0, 0, code, 0, 0, 0, 0, 0]].concat();
        let end = vec![0xfe, 0, 0, 2, 0];
        let row = [&[0, 0, 2][..], b"abc", &[7, 0xea, 7, 3, 1, 5, 6, 7], &[4, 0xea, 7, 3, 1], &5i64.to_le_bytes()].concat();
        vec![
            (0, vec![hello(SHA2)]), (2, vec![vec![1, 3], ok.clone()]),
            (1, vec![[&[0][..], &1u32.to_le_bytes(), &4u16.to_le_bytes(), &1u16.to_le_bytes(), &[0; 3]].concat(), column(253), end.clone(), column(253), column(12), column(10), column(8), end.clone()]),
            (1, vec![vec![4], column(253), column(12), column(10), column(8), end.clone(), row.clone(), row, end]),
        ]
    }

    #[test]
    fn damaged_answers() {
        let url = "mysql://ann:hunter2hunter2@localhost/shop";
        let whole = |all: &[(u8, Vec<Vec<u8>>)]| all.iter().flat_map(|(first, m)| framed(m, *first)).collect::<Vec<_>>();
        assert_eq!(talk(url, &whole(&answers()), true).0, Ok(true));
        let mut chance = crate::noise::Chance::new(1);
        let pieces: [&[u8]; 10] = [&[0xfe], &[0xff], &[0xfc, 0xff, 0xff], &[0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f], &[1, 4], &[0xff, 0x15, 4], b"\0", KEY, NATIVE.as_bytes(), &[0xfb]];
        let mut fine = 0;
        for n in 0..6000 {
            let mut all = answers();
            let says = if n % 4 == 0 {
                // Also what says how long each message is.
                chance.damage(&whole(&all), &pieces)
            } else {
                let i = chance.below(all.len());
                let some = &mut all[i].1;
                let j = chance.below(some.len());
                some[j] = chance.damage(&some[j], &pieces);
                whole(&all)
            };
            let (done, got) = talk(url, &says, true);
            fine += usize::from(done.is_ok());
            assert!(!got.windows(7).any(|w| w == b"hunter2") && got.len() < 4000, "{says:?}");
        }
        // Some damage changes nothing that counts, and most of it does.
        assert!((100..5000).contains(&fine), "{fine}");
    }

    #[test]
    fn long_answers() {
        let url = "mysql://ann:x@localhost/shop";
        let says = |rows: usize| {
            let mut all = answers();
            let (end, row) = (all[3].1.pop().unwrap(), all[3].1.pop().unwrap());
            all[3].1.extend(std::iter::repeat_n(row, rows));
            all[3].1.push(end);
            all.iter().flat_map(|(first, m)| framed(m, *first)).collect::<Vec<_>>()
        };
        crate::noise::grows_evenly("rows of a database", 200, says, |s| assert!(talk(url, s, true).0.is_ok()));
        crate::noise::grows_evenly("an error of a database", 20_000, |n| [&[0xff, 1, 1][..], &b"\xff\n".repeat(n)].concat(), |m| _ = said(m));
    }

    #[test]
    fn columns() {
        let found = |ty: &str, whole: &str| Found { letters: String::new(), name: "x".into(), ty: ty.into(), whole: whole.into(), decimals: "2".into(), null: false, filled: false, counts: false, readable: true, fillable: true, made: false };
        assert_eq!(found("enum", "enum('a','it''s','','b,c','d'',''e','f''')").choices(), ["a", "it's", "", "b,c", "d','e", "f'"]);
        assert_eq!(found("varchar", "varchar(9)").choices(), Vec::<String>::new());
        for (ty, whole, sql, fits) in [("tinyint", "tinyint(1)", "boolean", true), ("tinyint", "tinyint(4) unsigned", "bigint", true), ("bit", "bit(1)", "boolean", true), ("bit", "bit(8)", "boolean", false), ("decimal", "decimal(12,2)", "numeric(38,2)", true),
            ("decimal", "decimal(12,2)", "numeric(38,3)", false), ("char", "char(36)", "uuid", true), ("char", "char(35)", "uuid", false), ("uuid", "uuid", "uuid", true), ("longtext", "longtext", "jsonb", true), ("json", "json", "text[]", true),
            ("json", "json", "text", false), ("int", "int", "text", false), ("blob", "blob", "text", false), ("float", "float", "double precision", true), ("timestamp", "timestamp", "timestamp with time zone", true), ("time", "time", "time without time zone", true)] {
            assert_eq!(found(ty, whole).fits(sql), fits, "{whole} as {sql}");
        }
    }

    #[test]
    fn faults() {
        let stop = |code, words: &str, reads| match Fault::Said(code, words.into()).stop(reads) {
            Stop::Invalid(why) | Stop::Internal(why) => why,
            Stop::Conflict => "conflict".into(),
            Stop::Busy => "busy".into(),
            _ => "something else".into(),
        };
        assert_eq!(stop(1292, "Truncated incorrect INTEGER value: 'op_limit points '", false), "The value for points is too large or not allowed.");
        assert_eq!([stop(1062, "Duplicate entry 'Ann' for key 'x'", false), stop(1213, "", false), stop(1205, "", true), stop(3024, "", true)], ["conflict", "conflict", "busy", "busy"]);
        assert_eq!(stop(1292, "Truncated incorrect INTEGER value: 'op_step Draft'", false), "conflict");
        assert_eq!([stop(1406, "", false), stop(1452, "", false), stop(3854, "Cannot convert string 'Ann' from utf8mb4 to latin1", true)], ["A value is too long.", "This refers to something that does not exist or is still in use.", "A value is not allowed."]);
        assert_eq!([stop(1366, "Incorrect string value: '\\xF0\\x9F\\x90\\xB1' for column `a`.`t`.`big` at row 1", false), stop(1366, "Incorrect integer value: 'x' for column 'n' at row 1", false)], ["A value is too long or not allowed.", "A value is not allowed."]);
        // A total that is too large is no row that `migrate` could count.
        assert!(matches!(crate::key::unknown("a total"), Stop::Internal(why) if why.contains("a total is too large for its type, or has something")));
        assert!(matches!(crate::key::unknown("t.c"), Stop::Internal(why) if why.starts_with("t.c has something")));
        // For the log, without what is in a row or came from a visitor.
        assert_eq!(stop(1690, "BIGINT value is out of range in '(5 + 7)'", true), "database: 1690 a value does not fit");
        assert_eq!(stop(1146, "Table 'a.b' doesn't exist", true), "database: 1146 Table 'a.b' doesn't exist");
        assert_eq!(Fault::Said(1062, "Duplicate entry 'Ann' for key 'x'".into()).why(), "1062 a value does not fit");
    }
}
