//! Database queries. SQL text is assembled here from names the compiler has
//! checked. Every value becomes a numbered parameter.
//!
//! For tables in another database, that is the SQL of MySQL and MariaDB. Values have
//! no numbers there, and a list cannot be one of them. So a query for that is made
//! with marks in it, and `parts` turns those into what the runtime takes.

use crate::check::rights::{worked, Asks, At, Beyond, Right, Role, MOST_ASKED, MOST_ROLES};
use crate::check::steps::Step;
use crate::check::{also, bare, common, fixed, from_json, hidden, limit, list, maybe, opt, plain, result, rust, show, unmarked, written, Gen, COLUMNS, NO_PASSWORD};
use crate::parse;
use crate::syntax::*;
use std::collections::HashSet;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::LazyLock;

/// The type of an id, written the way Postgres does.
pub fn pg_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Number => "bigint",
        Kind::Uuid => "uuid",
        Kind::Text => "text",
        Kind::None => "",
    }
}
/// The type of a column.
pub fn pg(p: &Program, t: &Ty) -> String {
    match t {
        Ty::Id(n) => pg_key(p.key(n)).into(),
        Ty::Int | Ty::File => "bigint".into(),
        Ty::Float => "double precision".into(),
        Ty::Decimal(n) => format!("numeric({DIGITS},{n})"),
        Ty::Bool => "boolean".into(),
        Ty::Time => "timestamp with time zone".into(),
        Ty::Date => "date".into(),
        Ty::TimeOfDay => "time without time zone".into(),
        Ty::Opt(t) => pg(p, t),
        t if is_json(t) => "jsonb".into(),
        Ty::List(t) => pg(p, t) + "[]",
        _ => "text".into(),
    }
}
/// Most digits a Decimal can have, before and after the point together.
const DIGITS: u32 = 38;

/// The type of a parameter. A Decimal keeps the decimals that it has.
pub fn cast(p: &Program, t: &Ty) -> String {
    match bare(t) {
        Ty::Decimal(_) => "numeric".into(),
        Ty::List(t) if matches!(**t, Ty::Decimal(_)) => "numeric[]".into(),
        t => pg(p, t),
    }
}
/// Whether a column keeps this as text, or a list of it. Other programs have more
/// than one type for that.
fn texty(p: &Program, t: &Ty) -> bool {
    pg(p, t).starts_with("text")
}

/// Follows the second of two columns that are compared. Each can sort text in
/// its own way, and then Postgres does not know which one to use.
fn order(p: &Program, t: &Ty) -> &'static str {
    if texty(p, t) { " COLLATE \"C\"" } else { "" }
}

/// Whether a column keeps this as JSON.
pub fn is_json(t: &Ty) -> bool {
    match bare(t) {
        Ty::Row(_) => true,
        Ty::List(t) => is_json(t),
        _ => false,
    }
}

/// Where rows come from, because each of these has its own way to give them.
#[derive(Clone, Copy, PartialEq)]
pub enum Home {
    /// A table of this program.
    Ours,
    /// One that another program has in the same database.
    Theirs,
    /// One in another database.
    Away,
}
impl Home {
    pub fn of(t: &Table) -> Home {
        match t.place {
            Some(_) => Home::Away,
            None if t.theirs => Home::Theirs,
            None => Home::Ours,
        }
    }
}

/// Rust that reads column `i` of a row.
fn value(t: &Ty, i: usize) -> String {
    format!("rt::col::<{}>(a, r, {i})", rust(t))
}
fn read(ty: &Ty, l: &Limits, i: usize) -> String {
    if !is_json(ty) {
        return value(ty, i);
    }
    let all = format!("rt::col_json(a, r, {i}, {})", from_json(ty, l));
    if let Ty::Opt(_) = ty { all } else { all + ".unwrap()" }
}
/// The same for a table of another program. Nothing of ours looks after what is in
/// there, so it can be something that the program has no value for.
fn strange(ty: &Ty, l: &Limits, i: usize, at: &str, home: Home) -> String {
    let every = |of: &Ty| matches!(bare(of), Ty::Email) || matches!(bare(of), Ty::List(t) if **t == Ty::Email);
    let way = if home == Home::Away { "far" } else { "strange" };
    match ty {
        t if is_json(t) || home == Home::Away && is_list(t) => {
            let all = format!("rt::{way}_json(a, r, {i}, {at:?}, {})?", from_json(t, l));
            if let Ty::Opt(_) = t { all } else { format!("rt::there({all}, {at:?})?") }
        }
        t => format!("rt::{way}{}::<{}>(a, r, {i}, {at:?})?", if every(t) { "_email" } else { "" }, rust(t)),
    }
}
fn is_list(t: &Ty) -> bool {
    matches!(bare(t), Ty::List(_))
}
/// Rust for a field of a type that a query fills. The column that it comes from has
/// limits of its own.
pub fn read_into(t: &Table, c: &Column, i: usize, home: Home) -> String {
    let l = Limits::default();
    if home == Home::Ours { read(&c.ty, &l, i) } else { strange(&c.ty, &l, i, &format!("{}.{}", t.name, c.name), home) }
}
/// Rust for everything in a row of a table, in the order of `columns`. `used` says
/// which of them the query gives. The others stay blank, and nothing looks at them.
pub fn reads(t: &Table, used: &[bool]) -> String {
    let (at, home) = (|c: &str| format!("{}.{c}", t.called()), Home::of(t));
    let (mut out, mut n, id) = (String::new(), 0, Ty::Id(t.name.clone()));
    if t.key.kind != Kind::None {
        _ = write!(out, "c_id: {}, ", if t.theirs { strange(&id, &t.key.limits, 0, &at(&t.key.name), home) } else { value(&id, 0) });
        n = 1;
    }
    for (c, used) in t.cols.iter().zip(used) {
        _ = match used {
            false => write!(out, "c_{}: Blank::BLANK, ", c.name),
            true if t.theirs => write!(out, "c_{}: {}, ", c.name, strange(&c.ty, &c.limits, n, &at(c.called()), home)),
            true => write!(out, "c_{}: {}, ", c.name, read(&c.ty, &c.limits, n)),
        };
        n += usize::from(*used);
    }
    out
}
/// Those as SQL, with `of` before each. Always the id, if there is one.
pub fn columns(p: &Program, t: &Table, of: &str, used: &[bool]) -> String {
    let id = (t.key.kind != Kind::None).then(|| match Home::of(t) {
        Home::Ours => format!("{of}id"),
        Home::Theirs => format!("{of}\"{}\"::{}", t.key.name, pg_key(t.key.kind)),
        Home::Away => format!("{of}\"{}\"", t.key.name),
    });
    let rest = t.cols.iter().zip(used).filter(|c| *c.1).map(|(c, _)| ours(p, t, &c.ty, format!("{of}\"{}\"", c.called())));
    let all: Vec<_> = id.into_iter().chain(rest).collect();
    // A query has to give something.
    if all.is_empty() { "true".into() } else { all.join(", ") }
}
/// A column with the type that the program knows it by. In a table of another
/// program that can be another one there, like `integer` or `varchar`. From another
/// database, the runtime takes each of them as it comes.
fn ours(p: &Program, t: &Table, ty: &Ty, sql: String) -> String {
    match bare(ty) {
        Ty::Err => sql,
        _ if t.place.is_some() => sql,
        // There, someone can have none. Then nothing fits it.
        Ty::Password if t.theirs => format!("coalesce({sql}::text, '{NO_PASSWORD}')"),
        _ if t.theirs => format!("{sql}::{}", cast(p, ty)),
        _ => sql,
    }
}

/// How many programs with MySQL write that there is no day. A `Time?` and a `Date?`
/// read that as `none`, so a query has to see it in the same way.
fn zeros(t: &Ty) -> Option<&'static str> {
    match t {
        Ty::Opt(t) if **t == Ty::Date => Some("'0000-00-00'"),
        Ty::Opt(t) if **t == Ty::Time => Some("'0000-00-00 00:00:00'"),
        _ => None,
    }
}
/// A column of another database without those.
fn no_zeros(t: &Ty, sql: String) -> String {
    zeros(t).map(|z| format!("CASE WHEN {sql} > {z} THEN {sql} END")).unwrap_or(sql)
}
/// The column in that, and its zeros. No index helps with more than the column.
fn with_zeros<'s>(t: &Ty, sql: &'s str) -> Option<(&'s str, &'static str)> {
    let z = zeros(t)?;
    let column = sql.strip_prefix("CASE WHEN ")?.split(&format!(" > {z} THEN ")).next()?;
    (no_zeros(t, column.into()) == sql).then_some((column, z))
}

/// A text there letter by letter. What that database calls equal can have other capitals,
/// other accents or a space at the end, so `=` alone finds one row in many ways. An index
/// still goes by the `=` next to this. In an address (`mail`), capitals mean nothing, but some
/// letters that no address has turn into one of ours when they are made small.
fn letters(mail: bool, sql: &str) -> String {
    let text = format!("CONVERT({sql} USING utf8mb4)");
    match mail {
        false => format!("CAST({text} AS BINARY)"),
        true => format!("CASE WHEN CHAR_LENGTH({sql}) = LENGTH({text}) THEN CAST(LOWER({text}) AS BINARY) END"),
    }
}

/// Turns a value into something the driver can send.
fn bind(t: &Ty, c: &str) -> String {
    match t {
        t if !is_json(t) => format!("rt::bind::<{}>(cx, {c})", rust(t)),
        Ty::Opt(t) => format!("rt::save_opt::<{}>(cx, {c})", rust(t)),
        t => format!("rt::save::<{}>(cx, {c})", rust(t)),
    }
}
/// The same for another database, where a list in a column is JSON too.
fn give(t: &Ty, c: &str) -> String {
    match t {
        t if !is_json(t) && !is_list(t) => format!("rt::give::<{}>(cx, {c})", rust(t)),
        Ty::Opt(t) => format!("rt::give_saved(cx, rt::save_opt::<{}>(cx, {c}))", rust(t)),
        t => format!("rt::give_saved(cx, rt::save::<{}>(cx, {c}))", rust(t)),
    }
}

/// The default of a column for a new row, in the SQL of the database that it is in.
fn filled(p: &Program, table: &Table, t: &Ty, e: &Expr) -> Option<String> {
    let sql = default(p, t, e)?;
    Some(match (&e.k, t) {
        _ if table.place.is_none() => sql,
        (E::Name(_), Ty::Time) => "UTC_TIMESTAMP(6)".into(),
        (E::Name(_), Ty::Date) => "UTC_DATE()".into(),
        (E::List(_), _) => "'[]'".into(),
        _ => sql,
    })
}
pub fn default(p: &Program, t: &Ty, e: &Expr) -> Option<String> {
    Some(match (&e.k, t) {
        (E::Name(n), Ty::Time) if n == "now" => "now()".into(),
        (E::Name(n), Ty::Date) if n == "today" => "(now() AT TIME ZONE 'UTC')::date".into(),
        (E::Int(n), Ty::Int) => n.to_string(),
        (E::Float(n), Ty::Float) => n.clone(),
        (E::Int(_) | E::Float(_), Ty::Decimal(places)) => {
            let n = if let E::Float(n) = &e.k { n.clone() } else if let E::Int(n) = e.k { n.to_string() } else { return None };
            parse::decimal(&n, *places).ok().map(|_| n)?
        }
        // Not twice, because in SQL `--` starts a comment.
        (E::Neg(x), Ty::Int | Ty::Float | Ty::Decimal(_)) if !matches!(x.k, E::Neg(_)) => format!("-{}", default(p, t, x)?),
        (E::Bool(b), Ty::Bool) => b.to_string(),
        (E::List(l), Ty::List(_)) if l.is_empty() => if is_json(t) { "'[]'" } else { "'{}'" }.into(),
        (E::Str(parts), Ty::Text) => match parts.as_slice() {
            [] => "''".into(),
            [Part::Lit(s)] => format!("'{}'", s.replace('\'', "''")),
            _ => return None,
        },
        (E::Str(parts), Ty::Email) => match parts.as_slice() {
            [Part::Lit(s)] => Some(parse::small(s).collect::<String>()).filter(|s| parse::email(s)).map(|s| text(&s))?,
            _ => return None,
        },
        (E::Call(f, args), Ty::Date | Ty::TimeOfDay | Ty::Zone | Ty::Language) => match &f.k {
            E::Name(n) => fixed(n, args).ok().filter(|f| f.ty == *t)?.sql,
            _ => return None,
        },
        (E::Field(b, v, _), Ty::Enum(n)) => match &b.k {
            E::Name(m) if m == n => text(p.choices(n)?.iter().find(|c| c.name == *v)?.text()),
            _ => return None,
        },
        _ => return None,
    })
}
/// A text in SQL. Without a backslash in it, that is all it takes.
pub(crate) fn text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The names of an enum's choices, as SQL.
pub(crate) fn choices(p: &Program, name: &str) -> String {
    let all: Vec<_> = p.choices(name).unwrap_or_default().iter().map(|v| text(v.text())).collect();
    all.join(", ")
}

/// Tests that keep out what the database can hold, but the program cannot:
/// `NaN`, `24:00`, `infinity`, and years that are not written with four digits.
fn unusual(t: &Ty) -> &'static [&'static str] {
    match t {
        Ty::Decimal(_) => &["'NaN' <>"],
        // For Postgres `NaN` is larger than everything, so this keeps that out too.
        Ty::Float => &["'-Infinity' <", "'Infinity' >"],
        Ty::TimeOfDay => &["'24:00' >"],
        Ty::Date => &["'0001-01-01' <=", "'9999-12-31' >="],
        Ty::Time => &["'0001-01-01Z' <=", "'10000-01-01Z' >"],
        _ => &[],
    }
}

/// What `min` and `max` of a column say about `q`.
fn limits(c: &Column, q: &str) -> Vec<String> {
    let size = match bare(&c.ty) {
        Ty::Text => format!("char_length({q})"),
        t if is_json(t) => format!("jsonb_array_length({q})"),
        Ty::List(_) => format!("cardinality({q})"),
        _ => q.to_string(),
    };
    let (min, max) = (c.limits.min.iter(), c.limits.max.iter());
    min.map(|n| format!("{size} >= {n}")).chain(max.map(|n| format!("{size} <= {n}"))).collect()
}
/// That, and what no value may be.
fn ranges(c: &Column, q: &str) -> Vec<String> {
    limits(c, q).into_iter().chain(unusual(bare(&c.ty)).iter().map(|test| format!("{test} {q}"))).collect()
}
/// A new value that the database works out for a column of another program. No rule
/// looks after the limits there, so this does: what is outside of them ends in an
/// error with the name of the column in it, which the runtime knows.
fn kept(p: &Program, t: &Table, c: &Column, v: String) -> String {
    let tests = if t.place.is_some() { limits(c, &v) } else { ranges(c, "x") };
    if tests.is_empty() {
        return v;
    }
    let (tests, ty) = (tests.join(" AND "), cast(p, &c.ty));
    if t.place.is_some() {
        return format!("CASE WHEN ({tests}) IS NOT FALSE THEN {v} ELSE CAST('op_limit {} ' AS SIGNED) END", c.name);
    }
    format!("(SELECT CASE WHEN ({tests}) IS NOT FALSE THEN x ELSE ('op_limit {} ' || x::text)::bigint::text::{ty} END FROM (SELECT {v}) AS op_new(x))", c.name)
}

/// How long texts can be, for a function that looks into a list of them.
fn lengths(l: &Limits) -> Option<String> {
    let some = l.min.is_some() || l.max.is_some();
    some.then(|| format!("{}, {}", l.min.as_deref().unwrap_or("0"), l.max.as_deref().unwrap_or("2147483647")))
}

/// What the database checks for a column, also when others write to it.
/// `None` if that is too much, `Some(None)` if there is nothing. For a table of
/// another program, this is what the program can read: nobody checks more there.
pub fn check(p: &Program, theirs: bool, c: &Column) -> Option<Option<String>> {
    let (base, none) = (bare(&c.ty), Limits::default());
    let q = if theirs { format!("\"{}\"::{}", c.called(), cast(p, &c.ty)) } else { format!("\"{}\"", c.called()) };
    let (limits, items) = if theirs { (&none, &none) } else { (&c.limits, &c.items) };
    if is_json(base) {
        let mut shape = Shape { p, theirs, path: String::new(), more: vec![] };
        shape.add(base, limits, items, "@", "$")?;
        let empty = if let Ty::Opt(_) = c.ty { format!("{q} IS NULL OR ") } else { String::new() };
        let more: String = shape.more.iter().map(|(name, at, limits)| format!(" AND {name}(jsonb_path_query_array({q}, 'lax {at}'){limits})")).collect();
        return Some(Some(format!("{empty}({q} @? 'strict $ ? ({})') IS TRUE{more}", shape.path)));
    }
    let mut checks = if theirs { unusual(base).iter().map(|test| format!("{test} {q}")).collect() } else { ranges(c, &q) };
    let form = if theirs { parse::ADDRESS.into() } else { parse::small_address() };
    let address = |x: &str| format!("{x} ~ '{form}' AND char_length({x}) <= {}", parse::LONGEST_ADDRESS);
    match base {
        Ty::Enum(n) => checks.push(format!("{q} IN ({})", choices(p, n))),
        Ty::Email => checks.push(address(&q)),
        // A column there can have more decimals than the program knows.
        Ty::Decimal(places) if theirs => checks.push(format!("{q} = round({q}, {places}) AND abs({q}) < 1e{}", DIGITS - places)),
        Ty::Zone | Ty::Language if !theirs => checks.push(format!("{}({q})", parse::known(*base == Ty::Zone).0)),
        Ty::List(t) => {
            checks.push(format!("array_position({q}, NULL) IS NULL"));
            checks.extend(unusual(t).iter().map(|test| format!("{test} ALL({q})")));
            match &**t {
                Ty::Enum(n) => checks.push(format!("{q} <@ ARRAY[{}]::text[]", choices(p, n))),
                Ty::Email if theirs => checks.push(format!("NOT EXISTS (SELECT FROM unnest({q}) AS x WHERE NOT ({}))", address("x"))),
                Ty::Email => checks.push(format!("{}({q})", parse::ADDRESSES)),
                Ty::Decimal(places) if theirs => checks.push(format!("NOT EXISTS (SELECT FROM unnest({q}) AS x WHERE x <> round(x, {places}) OR abs(x) >= 1e{})", DIGITS - places)),
                Ty::Text => checks.extend(lengths(items).map(|l| format!("{}({q}, {l})", parse::LENGTHS))),
                Ty::Zone | Ty::Language if !theirs => checks.push(format!("{}({q})", parse::known(**t == Ty::Zone).0)),
                Ty::Int | Ty::Float | Ty::Decimal(_) => {
                    checks.extend(items.min.iter().map(|n| format!("{n} <= ALL({q})")));
                    checks.extend(items.max.iter().map(|n| format!("{n} >= ALL({q})")));
                }
                _ => {}
            }
        }
        _ => {}
    }
    Some(if checks.is_empty() { None } else { Some(checks.join(" AND ")) })
}

/// Longest condition for one JSON column.
const MAX_SHAPE: usize = 30_000;
/// How deep an unknown field in saved JSON can be nested: `MAX_DEPTH` in the
/// runtime's `json.rs`, which a test compares.
const DEEPEST: usize = 64;

/// A condition, as a Postgres JSON path, that only JSON meets that `from_json`
/// can read. Every part is true or false, never unknown, because the kind of a
/// value is tested before what is in it.
///
/// No method follows parentheses, as in `(@ * 100).floor()`. Postgres leaves them
/// out when it writes the rule into a backup, which then cannot be read again.
struct Shape<'p> {
    p: &'p Program,
    /// Whether it is for a table of another program.
    theirs: bool,
    path: String,
    /// What a path cannot say: a function that says it, where the values are in all
    /// of the column, and what else the function takes.
    more: Vec<(String, String, String)>,
}
impl Shape<'_> {
    /// `at` is the value it is about, and `whole` is where that is in the column.
    fn add(&mut self, t: &Ty, l: &Limits, items: &Limits, at: &str, whole: &str) -> Option<()> {
        if self.path.len() > MAX_SHAPE {
            return None;
        }
        let none = Limits::default();
        let (l, items) = if self.theirs { (&none, &none) } else { (l, items) };
        let kind = match t {
            Ty::Row(_) => "object",
            Ty::List(_) => "array",
            Ty::Int | Ty::Float | Ty::Time => "number",
            Ty::Bool => "boolean",
            Ty::Decimal(n) => {
                // Our own are text, but others may have written a number.
                let (unit, part) = (format!("1{}", "0".repeat(*n as usize)), if *n > 0 { format!("([.][0-9]{{1,{n}}})?") } else { String::new() });
                let number = format!("{at}.type() == \"number\" && {at} * {unit} % 1 == 0 && {at}.abs() < 1{}", "0".repeat((DIGITS - n) as usize));
                _ = write!(self.path, "({number} || {at}.type() == \"string\" && {at} like_regex \"^-?[0-9]{{1,{}}}{part}$\")", DIGITS - n);
                // In a path, a text only becomes a number that is not exact.
                if l.min.is_some() || l.max.is_some() {
                    let [low, high] = [(&l.min, "-1e39"), (&l.max, "1e39")].map(|(n, all)| n.as_deref().unwrap_or(all));
                    self.more(parse::AMOUNTS, whole, format!(", {low}, {high}"));
                }
                return Some(());
            }
            _ => "string",
        };
        _ = write!(self.path, "{at}.type() == \"{kind}\"");
        match t {
            Ty::Row(n) => {
                let (p, mut others) = (self.p, String::new());
                for c in p.tables.iter().filter(|t| t.name == *n).flat_map(|t| &t.cols) {
                    let field = format!("{at}.\"{}\"", c.name);
                    let missing = format!("({field}.type() == \"\") is unknown");
                    match &c.ty {
                        Ty::Opt(_) => _ = write!(self.path, " && ({missing} || {field}.type() == \"null\" || "),
                        _ => _ = write!(self.path, " && !({missing}) && ("),
                    }
                    self.add(bare(&c.ty), &c.limits, &c.items, &field, &format!("{whole}.\"{}\"", c.name))?;
                    self.path.push(')');
                    _ = write!(others, "{}@.key != \"{}\"", if others.is_empty() { " ? (" } else { " && " }, c.name);
                }
                if !others.is_empty() {
                    others.push(')');
                }
                // A field that the program does not know is passed over when a row is
                // read, but only this many levels deep. Level 0 is the field itself.
                // Looking at the names of all fields takes long, so that only happens
                // when something in the record is that deep at all.
                let deep = format!(".**{{{DEEPEST} to last}}");
                _ = write!(self.path, " && !(exists({at}.*{deep}) && exists({at}.keyvalue(){others}.value{deep}))");
            }
            Ty::List(t) => {
                _ = write!(self.path, " && !exists({at}[*] ? (!(");
                self.add(t, items, &none, "@", &format!("{whole}[*]"))?;
                self.path.push_str(")))");
                l.min.iter().for_each(|n| _ = write!(self.path, " && {at}.size() >= {n}"));
                l.max.iter().for_each(|n| _ = write!(self.path, " && {at}.size() <= {n}"));
            }
            Ty::Int => _ = write!(self.path, " && {at}.floor() == {at} && {at} >= {} && {at} <= {}", l.min.clone().unwrap_or(i64::MIN.to_string()), l.max.clone().unwrap_or(i64::MAX.to_string())),
            // The years 1 to 9999, in microseconds.
            Ty::Time => _ = write!(self.path, " && {at} * 1000000 % 1 == 0 && {at} >= -62135596800 && {at} < 253402300800"),
            Ty::Float => {
                _ = write!(self.path, " && {at}.abs() <= {:e}", f64::MAX);
                l.min.iter().for_each(|n| _ = write!(self.path, " && {at} >= {n}"));
                l.max.iter().for_each(|n| _ = write!(self.path, " && {at} <= {n}"));
            }
            Ty::Date => _ = write!(self.path, " && {at} like_regex \"^[0-9]{{4}}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$\" && !({at} starts with \"0000\") && exists({at} ? (@.datetime().type() == \"date\"))"),
            Ty::TimeOfDay => _ = write!(self.path, " && {at} like_regex \"^([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9]([.][0-9]{{1,6}})?)?$\""),
            Ty::Zone | Ty::Language => self.more(&parse::known(*t == Ty::Zone).0, whole, String::new()),
            Ty::Enum(n) => {
                let all: Vec<_> = self.p.choices(n).unwrap_or_default().iter().map(|v| format!("{at} == \"{}\"", v.text().replace('\'', "''"))).collect();
                _ = write!(self.path, " && ({})", all.join(" || "));
            }
            Ty::Email => {
                _ = write!(self.path, " && {at} like_regex \"{}\"", parse::ADDRESS);
                self.more(parse::LENGTHS, whole, format!(", 0, {}", parse::LONGEST_ADDRESS));
            }
            Ty::Text => {
                if let Some(l) = lengths(l) {
                    self.more(parse::LENGTHS, whole, format!(", {l}"));
                }
            }
            _ => {}
        }
        Some(())
    }
    fn more(&mut self, function: &str, whole: &str, limits: String) {
        // Another program's database does not have our functions.
        if !self.theirs {
            self.more.push((function.into(), whole.into(), limits));
        }
    }
}

/// SQL for the JSON `x`, written in one way for everything that the program
/// reads as the same value. Others may have written `1.5` for our `"1.50"`,
/// `14:30:00` for `14:30`, or fields that we do not know. A field that is
/// `none` can also be missing, which `jsonb_strip_nulls` takes care of.
fn plainly(p: &Program, t: &Ty, x: &str, depth: usize) -> String {
    match t {
        Ty::Opt(t) => plainly(p, t, x, depth),
        Ty::Decimal(_) => format!("to_jsonb(({x} #>> '{{}}')::numeric)"),
        Ty::TimeOfDay => format!("to_jsonb(({x} #>> '{{}}')::time)"),
        Ty::List(t) => {
            let (y, n) = (format!("y{depth}"), format!("n{depth}"));
            match plainly(p, t, &y, depth + 1) {
                same if same == y => x.into(),
                each => format!(
                    "CASE jsonb_typeof({x}) WHEN 'array' THEN (SELECT coalesce(jsonb_agg({each} ORDER BY {n}), '[]') FROM jsonb_array_elements({x}) WITH ORDINALITY AS l{depth}({y}, {n})) END"
                ),
            }
        }
        Ty::Row(name) => {
            let fields: Vec<_> = p.tables.iter().filter(|t| t.name == *name).flat_map(|t| &t.cols).collect();
            let field = |c: &&Column| format!("'{}', {}", c.name, plainly(p, &c.ty, &format!("{x}->'{}'", c.name), depth));
            // A function takes 100 values at most.
            let parts: Vec<_> = fields.chunks(50).map(|f| format!("jsonb_build_object({})", f.iter().map(field).collect::<Vec<_>>().join(", "))).collect();
            let all = if parts.is_empty() { "jsonb_build_object()".into() } else { parts.join(" || ") };
            // A record without anything in it is not the same as no record.
            format!("CASE jsonb_typeof({x}) WHEN 'object' THEN {all} END")
        }
        _ => x.into(),
    }
}

/// The tables that are in our database, or in one of the others, for the runtime.
pub fn schema(p: &Program, place: Option<usize>) -> String {
    let mut out = String::new();
    // The tables that the program adds rows to, and the columns that it writes to.
    let (mut added, mut written) = (HashSet::new(), HashSet::new());
    for s in p.routes.iter().flat_map(|r| &r.body).chain(p.funcs.iter().flat_map(|f| &f.body)) {
        crate::walk::stmt(s, &mut |e| if let E::Db(op, q) = &e.k {
            if op == "insert" {
                added.insert(q.table.as_str());
            }
            if op == "insert" || op == "update" {
                written.extend(q.fields.iter().map(|f| (q.table.as_str(), f.0.as_str())));
            }
        });
    }
    for t in p.tables.iter().filter(|t| t.stored && p.away(t) == place) {
        let longest = (t.key.kind == Kind::Text && !t.theirs).then(|| {
            let (min, max) = (t.key.limits.min.as_deref().unwrap_or("1"), t.key.limits.max.as_deref().unwrap_or(LONGEST_ID));
            format!("char_length(id) >= {min} AND char_length(id) <= {max}")
        });
        _ = writeln!(out, "Table {{ name: {:?}, theirs: {}, key: Ids {{ name: {:?}, sql: {:?}, check: {longest:?} }}, columns: &[", t.called(), t.theirs, t.key.name, pg_key(t.key.kind));
        for c in &t.cols {
            let base = bare(&c.ty);
            let refs = match base {
                Ty::Id(n) => p.tables.iter().find(|t| t.stored && t.name == *n).map_or("None".into(), |t| format!("Some({})", refs(t, c.cascade))),
                Ty::File => "Some(OWN_FILE)".into(),
                _ => "None".into(),
            };
            let def = c.default.as_ref().and_then(|e| filled(p, t, base, e));
            let check = if place.is_some() { None } else { check(p, t.theirs, c).flatten() };
            let item = if let Ty::List(t) = base { &**t } else { base };
            let choices: Vec<&str> = if let Ty::Enum(n) = item { p.choices(n).unwrap_or_default().iter().map(Choice::text).collect() } else { vec![] };
            let writes = place.is_some() && written.contains(&(t.name.as_str(), c.name.as_str()));
            _ = writeln!(out, "Column {{ name: {:?}, says: {:?}, sql: {:?}, email: {}, null: {}, unique: {}, default: {def:?}, check: {check:?}, choices: &{choices:?}, refs: {refs}, writes: {writes} }},",
                c.called(), show(&c.ty) + &c.kept.map_or(String::new(), |k| format!(" {}", k.0.word())), pg(p, &c.ty), *item == Ty::Email, matches!(c.ty, Ty::Opt(_)), c.unique);
        }
        let lists: HashSet<&str> = t.cols.iter().filter(|c| matches!(c.ty, Ty::List(_))).map(|c| c.name.as_str()).collect();
        let indexes: Vec<_> = t.indexes.iter().map(|i| format!("{}({})", if i.iter().any(|c| lists.contains(c.0.as_str())) { "USING gin " } else { "" }, sorted(t, i))).collect();
        let uniques: Vec<_> = t.uniques.iter().map(|u| sorted(t, u)).collect();
        let gone: Vec<_> = t.gone.iter().map(|g| &g.0).collect();
        _ = writeln!(out, "], indexes: &{indexes:?}, uniques: &{uniques:?}, gone: &{gone:?}, inserts: {}, user: {} }},", added.contains(t.name.as_str()), if t.name == "User" { format!("Some(Kept::{})", new_passwords(t)) } else { "None".into() });
    }
    out
}
/// How new passwords are made, in the words of the runtime: like those that are
/// there, if another program has to read them too, and otherwise our own way.
pub fn new_passwords(t: &Table) -> &'static str {
    match t.cols.iter().find_map(|c| c.kept).filter(|_| t.theirs) {
        Some((Kept::Bcrypt, _)) => "Bcrypt",
        Some((Kept::Pbkdf2, _)) => "Pbkdf2",
        None => "Argon2",
    }
}
/// What a column with an id of this table points to, for the runtime.
pub fn refs(t: &Table, cascade: bool) -> String {
    format!("Refs {{ table: {:?}, id: {:?}, theirs: {}, cascade: {cascade} }}", t.called(), t.key.name, t.theirs)
}
/// Most characters in an id that is a text. `in_id` in the runtime goes by this too.
const LONGEST_ID: &str = "255";

/// Columns as SQL, for an index.
fn sorted(t: &Table, cols: &Index) -> String {
    let cols: Vec<_> = cols.iter().map(|(n, _, desc)| format!("\"{}\"{}", t.column(n), if *desc { " DESC" } else { "" })).collect();
    cols.join(", ")
}

/// Most rows of other tables that one query gets to by its columns.
const MOST_JOINED: usize = 16;
/// Stands in a query for the tables of those, and around the number of each where
/// the right to see it goes.
const JOINS: &str = "\u{2}";
const RIGHT: char = '\u{3}';
/// Around the number of a side of an `or`, before and after it.
const SIDE: char = '\u{4}';
/// No query that is ready has any of these in it.
pub const MARKS: [char; 3] = ['\u{2}', RIGHT, SIDE];
/// In a query for another database: after the number of a list, around the list that
/// a loop goes through, where that loop ends, and for the value whose turn it is.
const LIST: char = '\u{5}';
const EACH: char = '\u{6}';
const DONE: char = '\u{7}';
const IT: char = '\u{8}';
/// Whether this is only a value that comes with the query, like `$2`.
fn is_param(sql: &str) -> bool {
    sql.strip_prefix('$').is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
}
/// What `db.group` and `into` cannot fill, because no column ever holds it.
fn never_stored(t: &Ty) -> bool {
    matches!(t, Ty::Map(..) | Ty::Url | Ty::Html | Ty::Xml | Ty::Reply | Ty::Secret | Ty::PrivateKey | Ty::Password | Ty::Upload | Ty::Image | Ty::HttpAnswer | Ty::Ended)
}
/// Whether this is a total over many rows, like `count()` or `sum(.price)`.
fn is_total(e: &Expr) -> bool {
    matches!(&e.k, E::Call(f, _) if matches!(f.k, E::Name(_)))
}
/// The id of a row of `t`, which the query calls `a`.
pub fn id_of(t: &Table, a: &str) -> String {
    if t.key.name == "id" { format!("{a}.id") } else { format!("{a}.\"{}\"", t.key.name) }
}

/// Most rows one query may load.
const MAX_LIMIT: i64 = 10_000;
/// Most rows that it may pass over. The database reads all of those too.
const MAX_OFFSET: i64 = 100_000;
/// How to change what another database cannot change in its place.
const LOAD: &str = "Load the row with `lock`, and set all of the column.";
/// How to get further than that.
const FURTHER: &str = "To go through all of a long list, start where the last page ended: `where .id < last order .id desc limit 50`.";

/// A row of another table that a query gets to by a column: `.author.name`.
struct Joined<'p> {
    t: &'p Table,
    /// The column that leads there, and what the query calls the row.
    link: String,
    name: String,
    /// The lines in its table that let others see what the query looks at there.
    by: Vec<usize>,
    /// What whoever asks has to be allowed to see, there and in the row before it,
    /// if that is not sure already.
    needs: Vec<Beyond<'p>>,
    sure: bool,
}
/// Parameters collected while a query is built, and what else it has by then.
pub struct Params<'p> {
    p: &'p Program,
    all: Vec<String>,
    /// How many tables have a name of their own in it.
    tables: usize,
    /// Whether the next text takes over the type of the column that it is next to.
    loose: bool,
    /// Whether one of them may not be in the query itself.
    spare: bool,
    /// Who asks, and whether they may see everything.
    asks: Option<Rc<Asks>>,
    open: bool,
    /// Columns that it follows, and that not everyone may see who finds the row.
    hidden: Vec<&'p str>,
    joined: Vec<Joined<'p>>,
    /// The ways to them, like `asset.owner`.
    ways: HashSet<String>,
    /// The sides of each `or` that take a right of their own.
    sides: Vec<&'p Expr>,
    /// Whether they need one for what they look at in the row itself.
    splits: bool,
    /// Whether each value from another table is a query of its own. In an update,
    /// the database looks at a row again when somebody else has just changed it.
    apart: bool,
    /// What accounts can be like, where that makes it another query.
    pub roles: Vec<Role>,
    /// Which of the other databases it is for, if it is not for ours.
    pub away: Option<usize>,
    /// Each `==` that only says that a row is at the same place in the order.
    level: Vec<Span>,
}
impl<'p> Params<'p> {
    /// For a query on this table.
    pub fn new(p: &'p Program, t: &Table) -> Params<'p> {
        let away = p.away(t);
        Params { p, all: vec![], tables: 0, loose: false, spare: false, asks: None, open: false, hidden: vec![], joined: vec![], ways: HashSet::new(), sides: vec![], splits: false, apart: false, roles: vec![], away, level: vec![] }
    }
    /// Adds what the driver sends, and gives its number.
    fn push(&mut self, code: String) -> usize {
        self.all.push(code);
        self.all.len()
    }
    /// Adds a value, and gives the SQL that stands for it.
    pub fn add(&mut self, t: &Ty, code: &str) -> String {
        let n = self.push(self.sent(t, code));
        if self.loose && texty(self.p, t) {
            self.spare = true;
            return format!("${}", self.push(format!("rt::loose(cx, p{n})")));
        }
        format!("${n}{}", self.says(t))
    }
    /// The same for a list whose values the query looks at one by one.
    fn add_list(&mut self, t: &Ty, code: &str) -> String {
        match self.away {
            None => self.add(t, code),
            Some(_) => format!("${}{LIST}", self.push(format!("rt::give::<{}>(cx, {code})", rust(t)))),
        }
    }
    /// The Rust that makes something of a value that can be sent.
    fn sent(&self, t: &Ty, code: &str) -> String {
        if self.away.is_some() { give(t, code) } else { bind(t, code) }
    }
    /// What stands behind a value to say its type. Only our own database wants that.
    pub fn says(&self, t: &Ty) -> String {
        if self.away.is_some() { String::new() } else { format!("::{}", cast(self.p, t)) }
    }
    /// See `letters`. A value from here is a text like that already.
    fn exact(&mut self, mail: bool, sql: &str) -> String {
        let given = sql.strip_prefix('$').and_then(|n| n.trim_end_matches(LIST).parse::<usize>().ok());
        match given {
            Some(_) if !mail => sql.into(),
            Some(n) => {
                let code = format!("rt::small(cx, p{n})");
                let small = self.all.iter().position(|p| unmarked(p) == unmarked(&code)).map_or_else(|| self.push(code), |i| i + 1);
                sql.replacen(&n.to_string(), &small.to_string(), 1)
            }
            None if sql.starts_with(IT) => if mail { format!("LOWER({sql})") } else { sql.into() },
            None => letters(mail, sql),
        }
    }
    /// Whether the column `c` of `t`, or its id, is a text in another database.
    fn is_text(&self, t: &Table, c: &str) -> bool {
        let text = |c: &Column| texty(self.p, &c.ty);
        self.away.is_some() && if c == "id" { t.key.kind == Kind::Text } else { t.cols.iter().any(|x| x.name == c && text(x)) }
    }
    /// That `a` is the same as `b`, where one of them is the column `c` of `t`.
    pub fn same(&self, (t, c): (&Table, &str), a: &str, b: &str) -> String {
        let exact = |x: &str| if is_param(x) { x.into() } else { letters(false, x) };
        if self.is_text(t, c) { format!("{a} = {b} AND {} = {}", exact(a), exact(b)) } else { format!("{a} = {b}") }
    }
    /// Whether `x`, which is the column `c` of `t`, is one of the ids that a query finds:
    /// `SELECT {id} {from}`. An array of them is what lets our own database go by an index
    /// next to an `OR`.
    pub fn among(&self, (t, c): (&Table, &str), x: &str, id: &str, from: &str) -> String {
        match self.away {
            None => format!("{x} = ANY(ARRAY(SELECT {id} {from}))"),
            Some(_) if self.is_text(t, c) => format!("{x} IN (SELECT {id} {from} AND {})", self.same((t, c), id, x)),
            Some(_) => format!("{x} IN (SELECT {id} {from})"),
        }
    }
    /// What follows `EXISTS (SELECT`.
    pub fn one(&self) -> &'static str {
        if self.away.is_some() { " 1" } else { "" }
    }
    /// The SQL for a value that `add` gave, with its type. A condition on another
    /// table can only compare it like that.
    fn typed(&self, t: &Ty, sql: &str) -> String {
        match sql.strip_prefix('$').and_then(|n| n.parse::<usize>().ok()).filter(|_| self.away.is_none()) {
            Some(n) => format!("${}::{}", n - 1, cast(self.p, t)),
            None => sql.into(),
        }
    }
    /// The SQL for a value that the query has already.
    pub fn find(&self, t: &Ty, code: &str) -> Option<String> {
        let code = unmarked(&self.sent(t, code));
        self.all.iter().position(|p| unmarked(p) == code).map(|n| format!("${}{}", n + 1, self.says(t)))
    }
    /// Adds a value, unless it has that.
    pub fn again(&mut self, t: &Ty, code: &str) -> String {
        self.find(t, code).unwrap_or_else(|| self.add(t, code))
    }
    /// A name for a table in the query, that no table of a program can have.
    pub fn alias(&mut self) -> String {
        self.tables += 1;
        format!("op_{}", self.tables)
    }
    /// How many of those there are.
    pub fn tables(&self) -> usize {
        self.tables
    }
    /// Whether this side of an `or` takes a right of its own.
    pub fn splits(&self, e: &Expr) -> bool {
        self.splits && self.sides.iter().any(|s| std::ptr::eq(*s, e))
    }
    /// The rows of other tables that this SQL looks at, also on the way to another
    /// one, where not everyone may see them.
    fn behind(&self, sql: &str) -> Vec<usize> {
        let mut all: Vec<usize> = vec![];
        // The row that leads to another one is before it.
        for (n, j) in self.joined.iter().enumerate().rev().filter(|_| !self.apart) {
            let name = format!("{}.", j.name);
            if sql.contains(&name) || all.iter().any(|k| self.joined[*k].link.starts_with(&name)) {
                all.push(n);
            }
        }
        all.retain(|n| !self.joined[*n].needs.is_empty());
        all
    }
    /// For a calculation: a value of another table is only there once the database
    /// knows that whoever asks may see it. Otherwise it could calculate first, and an
    /// error would say something about that row.
    fn waits(&self, mut sql: String) -> String {
        for j in &self.joined {
            let rights: String = self.behind(&format!("{}.", j.name)).iter().map(|n| format!("{RIGHT}{n}{RIGHT}")).collect();
            if rights.is_empty() {
                continue;
            }
            let (mut out, mut rest, name) = (String::new(), &sql[..], format!("{}.\"", j.name));
            while let Some(at) = rest.find(&name) {
                let end = rest[at + name.len()..].find('"').map_or(rest.len(), |n| at + name.len() + n + 1);
                _ = write!(out, "{}CASE WHEN true{rights} THEN {} END", &rest[..at], &rest[at..end]);
                rest = &rest[end..];
            }
            sql = out + rest;
        }
        sql
    }
}

/// The same SQL with only the parameters that it uses, from `$1` on, and which
/// ones those are.
fn on_its_own(sql: &str) -> (String, Vec<usize>) {
    let (mut out, mut used, mut rest, mut quoted) = (String::new(), vec![], sql, false);
    while let Some(at) = rest.find(['$', '\'']) {
        out.push_str(&rest[..at]);
        let digits = rest[at + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let (mark, end) = (&rest[at..=at], at + 1 + digits);
        match rest[at + 1..end].parse::<usize>() {
            Ok(n) if mark == "$" && !quoted => {
                let i = used.iter().position(|u| *u == n).unwrap_or_else(|| {
                    used.push(n);
                    used.len() - 1
                });
                _ = write!(out, "${}", i + 1);
            }
            _ => {
                quoted ^= mark == "'";
                out.push_str(&rest[at..end]);
            }
        }
        rest = &rest[end..];
    }
    (out + rest, used)
}

/// What finds a new row again in a table without ids: something that only one row
/// has, that is never empty, and that comes back the way it went in.
fn known_by(t: &Table) -> Option<Vec<&Column>> {
    let one = t.cols.iter().filter(|c| c.unique).map(|c| vec![c]);
    let several = t.uniques.iter().filter_map(|u| u.iter().map(|c| t.cols.iter().find(|x| x.name == c.0)).collect());
    let same = |c: &&Column| matches!(c.ty, Ty::Id(_) | Ty::Int | Ty::Bool | Ty::Text | Ty::Email | Ty::Date | Ty::Decimal(_) | Ty::Enum(_));
    one.chain(several).find(|u: &Vec<&Column>| u.iter().all(same))
}

/// The parts of a query for another database, as Rust. The number of each value is
/// its place among those that are given.
pub fn parts(sql: &str) -> String {
    let (mut out, mut text, mut quoted) = (String::new(), String::new(), false);
    let mut rest = sql.chars().peekable();
    let number = |rest: &mut std::iter::Peekable<std::str::Chars>| {
        let mut n = 0;
        while let Some(d) = rest.peek().and_then(|c| c.to_digit(10)) {
            n = n * 10 + d;
            rest.next();
        }
        n.saturating_sub(1)
    };
    let flush = |text: &mut String, out: &mut String| if !text.is_empty() {
        _ = write!(out, "Part::Sql({text:?}), ");
        text.clear();
    };
    while let Some(c) = rest.next() {
        quoted ^= c == '\'';
        if quoted || !matches!(c, '$' | EACH | DONE | IT) {
            text.push(c);
            continue;
        }
        flush(&mut text, &mut out);
        match c {
            '$' => {
                let n = number(&mut rest);
                let kind = if rest.next_if_eq(&LIST).is_some() { "List" } else { "Value" };
                _ = write!(out, "Part::{kind}({n}), ");
            }
            EACH => {
                let any = rest.next() == Some('|');
                // The `$` before the number of the list, and the marks after it.
                rest.next();
                let list = number(&mut rest);
                rest.by_ref().find(|c| *c == EACH);
                _ = write!(out, "Part::Each {{ list: {list}, any: {any}, parts: &[");
            }
            DONE => out.push_str("] }, "),
            _ => out.push_str("Part::It, "),
        }
    }
    flush(&mut text, &mut out);
    out
}

/// The value for a link to a row that has a text as its id. That database also takes one that
/// is written in another way, and then the same row has two ids for the program: what it knows
/// about one of them, it does not know about the other. Ours never has that.
fn linked(p: &Program, t: &Table, c: &Column, v: &str) -> String {
    let to = if let Ty::Id(to) = bare(&c.ty) { p.tables.iter().find(|x| x.name == *to) } else { None };
    let Some(to) = to.filter(|to| t.place.is_some() && p.away(to) == p.away(t) && to.key.kind == Kind::Text && is_param(v)) else { return v.into() };
    let id = format!("\"{}\"", to.key.name);
    // In a table of its own, because MySQL does not look into the one that it changes. And it
    // takes the type of the new value from what else can be there, so that is a text too.
    let row = format!("SELECT {id} FROM {} WHERE {id} = {v} LIMIT 1", to.sql());
    format!("CASE WHEN EXISTS (SELECT 1 FROM ({row}) op_row WHERE NOT ({} <=> {v})) THEN CAST(CAST('op_link ' AS SIGNED) AS CHAR) ELSE {v} END", letters(false, &id))
}

/// Whether a column of type `to` can take what the database has as `from`.
fn takes(to: &Ty, from: &Ty) -> bool {
    let optional = |t: &Ty| matches!(t, Ty::Opt(_));
    let fewer = matches!((bare(from), bare(to)), (Ty::Decimal(n), Ty::Decimal(m)) if n <= m);
    *from == Ty::Err || (also(bare(from), bare(to)) || fewer) && (optional(to) || !optional(from))
}

/// Rust for the value `v` of the field `n`, that refuses it outside its limits.
fn within(n: &str, t: &Ty, limit: Option<String>, v: String) -> String {
    match limit {
        Some(l) => format!("{{ let v: {} = {v}; rt::at({n:?}, {l})?; v }}", rust(t)),
        None => v,
    }
}

/// Whether one of these is in there: a column, or a name that `is` knows.
fn has(e: &Expr, cols: bool, is: &dyn Fn(&str) -> bool) -> bool {
    // The end of a long row is near, and its start is not.
    if let E::Bin(_, a, b) = &e.k {
        return has(b, cols, is) || has(a, cols, is);
    }
    let mut found = false;
    crate::walk::expr_if(e, &mut |e| {
        found |= match &e.k {
            E::Col(_) => cols,
            E::Name(n) => is(n),
            _ => false,
        };
        !found
    });
    found
}
pub fn has_col(e: &Expr) -> bool {
    has(e, true, &|_| false)
}
/// `.title`, or `.author.name`, as the columns in it and where each of them is.
pub fn steps(e: &Expr) -> Option<Vec<(&str, Span)>> {
    match &e.k {
        E::Col(n) => Some(vec![(n, e.s)]),
        E::Field(b, n, s) => {
            let mut all = steps(b)?;
            all.push((n, *s));
            Some(all)
        }
        _ => None,
    }
}
/// Every `.author.name` in an expression, where a query goes to another table.
pub fn paths<'p>(e: &'p Expr, f: &mut dyn FnMut(Vec<(&'p str, Span)>)) {
    ways(e, &mut |all| if all.len() > 1 { f(all) });
}
/// The same for every column in it, each with the way there.
pub fn ways<'p>(e: &'p Expr, f: &mut dyn FnMut(Vec<(&'p str, Span)>)) {
    let mut called: Option<&Expr> = None;
    crate::walk::expr_if(e, &mut |e| {
        // In `.created.date()`, `date` is no column.
        let method = called.take().is_some_and(|c| std::ptr::eq(c, e));
        if let E::Call(c, _) = &e.k {
            called = Some(c);
        }
        match steps(e).filter(|_| !method) {
            Some(all) => f(all),
            None => return !matches!(e.k, E::Db(..)),
        }
        false
    });
}
/// Whether the database has to calculate with a row for this. That can end in an
/// error, like a number that gets too large.
fn calculates(e: &Expr) -> bool {
    let mut names = HashSet::new();
    crate::walk::expr(e, &mut |e| if let E::Holds(_, c) = &e.k { names.extend(c.turns.iter().flat_map(|l| &l.names).map(|n| n.0.as_str())) });
    let mut found = false;
    crate::walk::expr(e, &mut |e| {
        let does = match &e.k {
            E::Neg(_) | E::Bin(Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem, ..) => true,
            E::Call(f, _) => !matches!(&f.k, E::Field(_, m, _) if m == "has_any" || m == "has_all"),
            _ => false,
        };
        found |= does && has(e, true, &|n| names.contains(n));
    });
    found
}
/// `.tag == w` for each `w` in a list is `.tag in words`, and `w in .tags` is
/// `.tags.has_any(words)`. Gives the column, and whether that is a list.
fn at_once<'p>(e: &'p Expr, w: &str) -> Option<(&'p Expr, bool)> {
    let it = |e: &Expr| matches!(&e.k, E::Name(n) if n == w);
    let other = |e: &Expr| !has(e, false, &|n| n == w);
    match &e.k {
        E::Bin(Op::Eq, a, b) if it(b) && other(a) => Some((&**a, false)),
        E::Bin(Op::Eq, a, b) if it(a) && other(b) => Some((&**b, false)),
        E::Bin(Op::In, a, b) if it(a) && steps(b).is_some() => Some((&**b, true)),
        _ => None,
    }
}

impl<'p> Gen<'p> {
    /// Whether the database has to work this out: it has a column in it, or the
    /// name of a loop that runs there.
    fn has_col(&self, e: &Expr) -> bool {
        has(e, true, &|n| self.turns.iter().any(|t| t.0 == n))
    }
    pub fn column(&mut self, t: &'p Table, n: &str, s: Span) -> Ty {
        let has_id = t.key.kind != Kind::None;
        if n == "id" && has_id {
            return Ty::Id(t.name.clone());
        }
        match self.col(t, n) {
            Some(c) => c.ty.clone(),
            None => {
                let mut known = self.others(t.cols.iter().map(|c| &c.name));
                known.extend(has_id.then(|| "id".into()));
                let best = known.iter().find(|k| k.eq_ignore_ascii_case(n)).cloned();
                let d = self.err("OP401", format!("{} has no column `{n}`.", t.name), s);
                d.help = Some(format!("Columns: {}.", known.join(", ")));
                // In some places, the dot is not part of what is wrong.
                let dot = if s.1 - s.0 > n.len() { "." } else { "" };
                d.edit = best.map(|b| (s, format!("{dot}{b}")));
                Ty::Err
            }
        }
    }

    /// What a column is called in this query, or its value where that is known. Its
    /// type is the one that it has in the database, so that an index on it helps.
    fn raw(&self, t: &Table, n: &str) -> String {
        self.place.as_ref().map_or_else(|| format!("\"{}\"", t.column(n)), |p| p.col(t, n))
    }
    /// That for a column of another program. A value that it is compared with takes
    /// over its type, which can be `citext`, `uuid` or an enum of that program.
    fn theirs(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params<'p>) -> Option<String> {
        if ps.away.is_some() || !matches!((t.theirs, &e.k), (true, E::Col(_)) | (_, E::Field(..))) {
            return None;
        }
        let before = ps.joined.len();
        let found = self.quiet(|g| g.reached(t, e, ps)).filter(|(of, ty, _)| of.theirs && *ty != Ty::Err);
        if found.is_none() {
            ps.joined.truncate(before);
        }
        found.map(|f| f.2)
    }
    /// Says that a query cannot do this with a table in another database.
    fn not_there(&mut self, what: &str, s: Span, help: &str) {
        self.err("OP401", format!("In another database, a query cannot {what}."), s).help = Some(help.into());
    }
    /// The column that `.title` is, or the one that `.author.name` leads to: its
    /// table, its type, and what the query calls it. `None` if it is no column.
    fn reached(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params<'p>) -> Option<(&'p Table, Ty, String)> {
        let path = steps(e)?;
        let (last, links) = path.split_last()?;
        if links.is_empty() {
            return Some((t, self.column(t, last.0, last.1), self.raw(t, last.0)));
        }
        let bad = Some((t, Ty::Err, String::new()));
        let (mut of, mut maybe) = (t, false);
        // The rows on the way, by their numbers in `joined`.
        let mut way: Vec<usize> = vec![];
        for (i, (c, s)) in links.iter().enumerate() {
            let ty = self.column(of, c, *s);
            let next = path[i + 1];
            let to = match bare(&ty) {
                Ty::Err => return bad,
                Ty::Id(to) if *c != "id" => self.table(to).filter(|t| t.stored),
                Ty::Id(_) => {
                    self.err("OP105", "`.id` is the id of the row itself, so there is nothing behind it.", *s);
                    None
                }
                ty => {
                    let d = self.err("OP105", format!("`.{c}` is {}, so a query cannot look for `.{}` in it.", show(ty), next.0), next.1);
                    d.help = is_json(ty).then(|| "Queries cannot look inside JSON. Give what you search by a column of its own.".into());
                    None
                }
            };
            let Some(to) = to else { return bad };
            if next.0 == "id" && i + 1 == links.len() {
                let d = self.err("OP105", format!("`.{c}` is that id already."), next.1);
                (d.help, d.edit) = (Some("Leave out the `.id`.".into()), Some(((s.1, next.1.1), String::new())));
                return bad;
            }
            if self.p.away(to) != self.p.away(of) {
                self.err("OP401", format!("{} is in another database than {}, and a query only looks at one.", to.name, of.name), *s).help =
                    Some(format!("Load what it leads to with a query of its own, like `db.one({} where .id == found.{c})`.", to.name));
                return bad;
            }
            let link = way.last().map_or_else(|| self.raw(of, c), |n| format!("{}.\"{}\"", ps.joined[*n].name, of.column(c)));
            let open = ps.open || self.is_open(of, c, to);
            let by = if open { vec![] } else { self.lines_about(to, next.0) };
            let same = ps.joined.iter().position(|j| !ps.apart && j.link == link && j.by == by);
            let n = match same {
                Some(n) => n,
                None => {
                    // Where each value is a query of its own, the same row can be there twice.
                    ps.ways.insert(path[..=i].iter().map(|p| p.0).collect::<Vec<_>>().join("."));
                    if ps.ways.len() > MOST_JOINED {
                        self.err("OP401", format!("This gets to more than {MOST_JOINED} rows of other tables at once."), e.s).help = Some("Load some of them in a query of their own.".into());
                        return bad;
                    }
                    let name = ps.alias();
                    let here = (i == 0 && ps.hidden.contains(c)).then(|| (Beyond { t, cols: vec![c], at: At::table(t) }, *s));
                    let there = (!open).then(|| (Beyond { t: to, cols: vec![next.0], at: At::one(&name, &link) }, next.1));
                    let (mut needs, mut sure) = (vec![], open || ps.asks.is_some());
                    // What they may not see is `none`, as if there was no such row.
                    for (need, s) in here.into_iter().chain(there) {
                        if let Some(asks) = ps.asks.clone() {
                            if !self.can_see(need.t, need.cols[0], s, &asks) {
                                return bad;
                            }
                            let tables = ps.tables;
                            sure &= self.quiet(|g| g.beyond(&need, &asks, ps)) == Right::Always;
                            ps.tables = tables;
                        }
                        needs.push(need);
                    }
                    ps.joined.push(Joined { t: to, link, name, by, needs, sure });
                    ps.joined.len() - 1
                }
            };
            // Only between tables of ours, the database sees to it that it is there.
            maybe |= matches!(ty, Ty::Opt(_)) || of.theirs || to.theirs || !ps.joined[n].sure;
            way.push(n);
            of = to;
        }
        let ty = self.column(of, last.0, last.1);
        let ty = if maybe && ty != Ty::Err { opt(bare(&ty).clone()) } else { ty };
        let end = format!("{}.\"{}\"", ps.joined[*way.last()?].name, of.column(last.0));
        if !ps.apart {
            return Some((of, ty, end));
        }
        let on = |n: &usize| {
            let j = &ps.joined[*n];
            (format!("{} {}", j.t.sql(), j.name), format!("{}{RIGHT}{n}{RIGHT}", ps.same((j.t, "id"), &id_of(j.t, &j.name), &j.link)))
        };
        let (from, first) = on(&way[0]);
        let more: String = way[1..].iter().map(on).map(|(t, on)| format!(" JOIN {t} ON {on}")).collect();
        Some((of, ty, format!("(SELECT {end} FROM {from}{more} WHERE {first})")))
    }
    /// One of the conditions of a query.
    fn condition(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params<'p>) -> String {
        let all = crate::walk::row(Op::Or, e);
        if all.len() == 1 || ps.asks.is_none() || !ps.splits {
            let sql = self.truth(t, e, ps, false);
            return if calculates(e) { ps.waits(sql) } else { sql };
        }
        // Each side on its own: what someone may not see on one of them says nothing
        // about the other. For some accounts that is another right, so it comes later.
        let sides: Vec<_> = all.into_iter().map(|e| {
            let sql = self.truth(t, e, ps, false);
            let sql = if calculates(e) { ps.waits(sql) } else { sql };
            ps.sides.push(e);
            let mark = format!("{SIDE}{}{SIDE}", ps.sides.len() - 1);
            format!("{mark}{sql}{mark}")
        }).collect();
        format!("({})", sides.join(" OR "))
    }
    /// Puts the right to see what a side of an `or` looks at next to that side.
    fn with_sides(&mut self, mut sql: String, t: &'p Table, q: &'p Query, ps: &mut Params<'p>) -> String {
        let Some(asks) = ps.asks.clone() else { return sql };
        for n in 0..ps.sides.len() {
            let e = ps.sides[n];
            let late = calculates(e);
            let (before, after) = match self.side(t, q, (e, late), &asks, ps).test() {
                None => Default::default(),
                Some(may) if !late => ("(".into(), format!(" AND {may})")),
                Some(may) => (format!("CASE WHEN {may} THEN "), " ELSE false END".into()),
            };
            // What has to be true first is there again next to what waits for it.
            let mark = format!("{SIDE}{n}{SIDE}");
            let mut open = false;
            while let Some(at) = sql.find(&mark) {
                open = !open;
                sql.replace_range(at..at + mark.len(), if open { &before } else { &after });
            }
        }
        sql
    }
    /// Puts the tables that a query gets to into it, with the right to see them.
    fn with_joined(&mut self, sql: String, ps: &mut Params<'p>) -> String {
        if ps.joined.is_empty() {
            return sql.replace(JOINS, "");
        }
        let all: String = ps.joined.iter().enumerate().map(|(n, j)| format!(" LEFT JOIN {} {} ON {}{RIGHT}{n}{RIGHT}", j.t.sql(), j.name, ps.same((j.t, "id"), &id_of(j.t, &j.name), &j.link))).collect();
        let mut sql = sql.replace(JOINS, &all);
        for n in 0..ps.joined.len() {
            let mut right = String::new();
            if let Some(asks) = ps.asks.clone() {
                for need in ps.joined[n].needs.clone() {
                    right.extend(self.beyond(&need, &asks, ps).test().map(|r| format!(" AND {r}")));
                }
            }
            // Here, MySQL 8.4 can forget what is asked inside of an `EXISTS`, like for whom that is,
            // when it turns it into a join (semijoin). Then people see what they may not.
            if ps.away.is_some() {
                right = right.replace("(SELECT ", "(SELECT /*+ NO_SEMIJOIN() */ ");
            }
            sql = sql.replace(&format!("{RIGHT}{n}{RIGHT}"), &right);
        }
        sql.replace("CASE WHEN true AND ", "CASE WHEN ")
    }

    fn param(&mut self, e: &'p Expr, want: Option<&Ty>, ps: &mut Params) -> (Ty, String) {
        let (t, c) = match want {
            Some(w) => (w.clone(), self.want(e, w)),
            None => self.expr(e, None),
        };
        let v = ps.add(&t, &c);
        (t, v)
    }
    /// A value next to a column of the type `beside`. The database calculates
    /// exactly, so a Decimal can have other decimals than the column.
    fn value(&mut self, e: &'p Expr, beside: &Ty, op: Op, ps: &mut Params) -> (Ty, String) {
        let wish = match (beside, written(e)) {
            (Ty::Decimal(_), Some(n)) => Ty::Decimal(n),
            _ => beside.clone(),
        };
        let (t, c) = self.expr(e, Some(&wish));
        let exact = matches!((beside, &t), (Ty::Decimal(_), Ty::Decimal(_)));
        if exact || (op == Op::Mul && result(op, beside, &t).is_some()) {
            let v = ps.add(&t, &c);
            return (t, v);
        }
        let c = self.suit(e, t, c, beside);
        (beside.clone(), ps.add(beside, &c))
    }

    /// An expression over columns, as SQL. Parts without columns become
    /// parameters. `not` marks that it makes a difference whether the result is
    /// false or unknown, because it will be negated, compared or saved.
    fn sql(&mut self, t: &'p Table, e: &'p Expr, want: Option<&Ty>, ps: &mut Params<'p>, not: bool) -> (Ty, String) {
        if !self.has_col(e) {
            return self.param(e, want, ps);
        }
        match &e.k {
            E::Name(n) => match self.turns.iter().find(|t| t.0 == n) {
                Some((_, ty, code)) => (ty.clone(), code.clone()),
                None => (Ty::Err, String::new()),
            },
            E::Holds(all, c) => (Ty::Bool, self.for_each(t, *all, c, ps, not, e.s)),
            E::Col(_) | E::Field(..) if steps(e).is_some() => match self.reached(t, e, ps) {
                Some((of, ty, raw)) => {
                    let sql = if ps.away.is_some() { no_zeros(&ty, raw) } else { ours(self.p, of, &ty, raw) };
                    (ty, sql)
                }
                None => (Ty::Err, String::new()),
            },
            E::Not(x) => (Ty::Bool, format!("(NOT {})", self.truth(t, x, ps, true))),
            E::Neg(x) => {
                let (ty, c) = self.sql(t, x, None, ps, false);
                if !matches!(ty, Ty::Int | Ty::Float | Ty::Decimal(_) | Ty::Err) {
                    self.err("OP105", format!("Cannot do arithmetic on {}.", show(&ty)), e.s).help = matches!(ty, Ty::Opt(_)).then(|| maybe(x));
                }
                (ty, format!("(-{c})"))
            }
            E::Bin(Op::Else, a, b) => self.instead(t, a, b, ps),
            E::Bin(op @ (Op::And | Op::Or), a, b) => {
                if *op == Op::Or && ps.away.is_some() {
                    ps.level.extend(self.level(e));
                }
                let (x, y) = (self.truth(t, a, ps, not), self.truth(t, b, ps, not));
                (Ty::Bool, format!("({x} {} {y})", if *op == Op::And { "AND" } else { "OR" }))
            }
            E::Bin(op, a, b) => self.compare(t, *op, a, b, ps, not, e.s),
            E::Call(f, args) if matches!(&f.k, E::Field(_, m, _) if ["date", "date_in", "round", "has_any", "has_all"].contains(&m.as_str())) => {
                let E::Field(x, m, _) = &f.k else { unreachable!() };
                self.computed(t, x, (m, args), ps, not, e.s)
            }
            _ => {
                let changes = matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(_, m, _) if m == "concat" || m == "without"));
                let w = self.turns.iter().find(|t| has(e, false, &|n| n == t.0)).map(|t| t.0);
                self.err("OP401", "This cannot run inside a query.", e.s).help = Some(match w {
                    _ if changes => "In `set`, a list can change itself, with values from outside of the query: `.tags = .tags.concat([tag])` or `.tags = .tags.without(tag)`.".into(),
                    _ if matches!(e.k, E::If(..) | E::Match(..)) => "In a query, this only works without columns in it. Load the row with `lock`, and work out the value from that. Or write one query for each case, with the condition in its `where`.".into(),
                    Some(w) => format!("Make a list of these before the query, like `let ready = [{w}.trim() for {w} in list]`, and go through that."),
                    None => "Compare a column with a value, like `.title == name`.".into(),
                });
                (Ty::Err, String::new())
            }
        }
    }
    /// `all(.title contains w for w in words)`: the database goes through the list
    /// for each row, or finds the rows with an index where that can be.
    fn for_each(&mut self, t: &'p Table, all: bool, c: &'p Comp, ps: &mut Params<'p>, not: bool, s: Span) -> String {
        let ([l], [(w, ws)]) = (&c.turns[..], &c.turns[0].names[..]) else {
            self.err("OP401", "In a query, this goes through one list.", s).help = Some("Make that list before the query, with a name of its own.".into());
            return String::new();
        };
        if ps.away.is_some() && (!self.turns.is_empty() || self.has_col(&l.over)) {
            let (what, help) = match self.turns.is_empty() {
                false => ("go through a list for each value of another one", "Make one list of what to look for before the query."),
                true => ("look inside a list", "Load the rows, and look in the program."),
            };
            self.not_there(what, s, help);
            return String::new();
        }
        let parts = if all { vec![&c.value] } else { crate::walk::row(Op::Or, &c.value) };
        let parts: Option<Vec<_>> = parts.into_iter().map(|e| at_once(e, w).filter(|(x, many)| c.cond.is_none() && if *many { self.is_list(t, x, ps) } else { !all && self.has_col(x) })).collect();
        if let Some(parts) = parts {
            // The names are checked as in any other loop.
            self.scoped(|g| _ = g.declare(w, *ws, Ty::Err, false));
            let mut is = vec![];
            for (x, many) in parts {
                is.push(if many {
                    self.computed(t, x, (if all { "has_all" } else { "has_any" }, std::slice::from_ref(&l.over)), ps, not, s).1
                } else {
                    self.compare(t, Op::In, x, &l.over, ps, not, s).1
                });
            }
            return format!("({})", is.join(" OR "));
        }
        let (list, code) = match self.has_col(&l.over) {
            true => self.sql(t, &l.over, None, ps, false),
            false => {
                let (list, code) = self.expr(&l.over, None);
                let code = ps.add_list(&list, &code);
                (list, code)
            }
        };
        // Where a link leads to nothing, there is nothing to go through.
        let of = match bare(&list) {
            Ty::Err => Ty::Err,
            Ty::List(of) if plain(of) || **of == Ty::Time => (**of).clone(),
            _ => {
                let help = if is_json(&list) { Some("Make a list of one of their fields before the query, like `[x.name for x in list]`.") } else { None };
                self.err("OP105", format!("In a query, this goes through a list of plain values, and this is {}.", show(&list)), l.over.s).help = help.map(Into::into);
                Ty::Err
            }
        };
        if of == Ty::Err {
            return String::new();
        }
        let name = ps.alias();
        self.scoped(|g| {
            g.declare(w, *ws, of.clone(), false);
            // No column of a program starts with an uppercase letter.
            g.turns.push((w, of, if ps.away.is_some() { IT.into() } else { format!("{name}.\"V\"") }));
            let cond = c.cond.as_ref().map_or(String::new(), |e| g.truth(t, e, ps, false) + " AND ");
            let is = g.truth(t, &c.value, ps, false);
            g.turns.pop();
            if ps.away.is_some() {
                // The runtime writes this down once for each value of the list.
                let (kind, test) = match (all, cond.strip_suffix(" AND ")) {
                    (true, Some(cond)) => ('&', format!("({cond} IS NOT TRUE OR {is} IS TRUE)")),
                    (true, None) => ('&', format!("({is} IS TRUE)")),
                    (false, _) => ('|', format!("(({cond}{is}) IS TRUE)")),
                };
                return format!("{EACH}{kind}{code}{EACH}{test}{DONE}");
            }
            let from = format!("EXISTS (SELECT FROM unnest({code}) AS {name}(\"V\") WHERE {cond}{is}");
            if all { format!("(NOT {from} IS NOT TRUE))") } else { format!("({from}))") }
        })
    }
    /// Whether a column is a list that is always there.
    fn is_list(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params<'p>) -> bool {
        self.quiet(|g| g.reached(t, e, ps)).is_some_and(|r| matches!(r.1, Ty::List(_)))
    }
    /// `.nick ?? .name`: the second one where the first is empty.
    fn instead(&mut self, t: &'p Table, a: &'p Expr, b: &'p Expr, ps: &mut Params<'p>) -> (Ty, String) {
        let (ta, x) = self.sql(t, a, None, ps, false);
        let Ty::Opt(of) = &ta else {
            if ta != Ty::Err {
                self.err("OP105", format!("`??` needs an optional on the left, this is {}.", show(&ta)), a.s);
            }
            return (Ty::Err, x);
        };
        let (tb, y) = match self.has_col(b) {
            true => self.sql(t, b, None, ps, false),
            false if self.is_optional(b) => self.param(b, Some(&ta), ps),
            false => self.value(b, of, Op::Else, ps),
        };
        let (of, other) = (&**of, bare(&tb));
        if !(also(of, other) || also(other, of) || matches!((of, other), (Ty::Decimal(_), Ty::Decimal(_)) | (Ty::Err, _) | (_, Ty::Err))) {
            self.err("OP105", format!("Expected {}, found {}.", show(of), show(&tb)), b.s);
            return (Ty::Err, x);
        }
        let both = common(of, other);
        let order = if ps.away.is_none() && self.has_col(a) && self.has_col(b) { order(self.p, of) } else { "" };
        (if let Ty::Opt(_) = tb { opt(both) } else { both }, format!("COALESCE({x}, {y}{order})"))
    }
    /// The methods that the database can run.
    fn computed(&mut self, t: &'p Table, x: &'p Expr, (m, args): (&str, &'p [Expr]), ps: &mut Params<'p>, not: bool, s: Span) -> (Ty, String) {
        let (ty, c) = self.sql(t, x, None, ps, false);
        let (to, code) = match (m, bare(&ty), args) {
            (_, Ty::Err, _) => return (Ty::Err, c),
            ("date", Ty::Time, []) if ps.away.is_some() => (Ty::Date, format!("DATE({c})")),
            ("date_in", Ty::Time, _) | ("has_any" | "has_all", Ty::List(_), _) if ps.away.is_some() => {
                match m {
                    "date_in" => self.not_there("work out which day it is in a time zone", s, "Load the times, and use `.date_in(zone)` in the program. Or compare with the start and the end of that day, which the program knows."),
                    _ => self.not_there("look inside a list", s, "Load the rows, and look in the program."),
                }
                return (Ty::Err, c);
            }
            ("date", Ty::Time, []) => (Ty::Date, format!("(({c} AT TIME ZONE 'UTC')::date)")),
            ("date_in", Ty::Time, [z]) => {
                let (zone, z) = self.sql(t, z, Some(&Ty::Zone), ps, false);
                if !matches!(zone, Ty::Zone | Ty::Err) {
                    self.err("OP105", format!("Expected Zone, found {}.", show(&zone)), s);
                }
                (Ty::Date, format!("(({c} AT TIME ZONE {z})::date)"))
            }
            ("round", Ty::Decimal(_), [Expr { k: E::Int(n), .. }]) if (0..=i64::from(MAX_PLACES)).contains(n) => (Ty::Decimal(*n as u32), format!("round({c}, {n})")),
            ("has_any" | "has_all", Ty::List(i), [l]) if !is_json(i) => {
                let (other, l) = self.sql(t, l, Some(bare(&ty)), ps, false);
                if !also(bare(&other), bare(&ty)) && other != Ty::Err {
                    self.err("OP105", format!("Expected {}, found {}.", show(&ty), show(&other)), s);
                }
                let order = if self.has_col(&args[0]) { order(self.p, bare(&ty)) } else { "" };
                let is = format!("({c} {} {l}{order})", if m == "has_any" { "&&" } else { "@>" });
                // Where a link leads to nothing, there is nothing in the list.
                let empty = not && [&ty, &other].iter().any(|t| matches!(t, Ty::Opt(_)));
                return (Ty::Bool, if empty { format!("COALESCE({is}, false)") } else { is });
            }
            _ => {
                let d = self.err("OP105", format!("`.{m}` cannot be used like this in a query, on {}.", show(&ty)), s);
                d.help = Some("Times have `.date()` and `.date_in(zone)`, Decimals `.round(2)`, and lists `.has_any(list)` and `.has_all(list)`.".into());
                return (Ty::Err, c);
            }
        };
        (if let Ty::Opt(_) = ty { opt(to) } else { to }, code)
    }
    /// `x in .tags`, in the form that can use an index on the list.
    fn member(&mut self, t: &'p Table, a: &'p Expr, b: &'p Expr, ps: &mut Params<'p>, not: bool, s: Span) -> (Ty, String) {
        let (list, y) = self.sql(t, b, None, ps, false);
        let item = match bare(&list) {
            Ty::Err => Ty::Err,
            Ty::List(i) if !is_json(i) && ps.away.is_some() => {
                self.not_there("look inside a list", s, "Load the rows, and look in the program.");
                Ty::Err
            }
            Ty::List(i) if !is_json(i) => (**i).clone(),
            _ => {
                let help = match bare(&list) {
                    Ty::Text | Ty::Email => "To look for a part of a text, write `.name contains part`.",
                    _ if is_json(&list) => "Queries cannot look inside JSON. Give what you search by a column of its own.",
                    _ => "",
                };
                self.err("OP105", format!("`in` needs a list on its right, this is {}.", show(&list)), b.s).help = Some(help.into()).filter(|h: &String| !h.is_empty());
                Ty::Err
            }
        };
        let x = if self.has_col(a) {
            let (ta, x) = self.sql(t, a, None, ps, true);
            if !also(bare(&ta), &item) && ta != Ty::Err && item != Ty::Err {
                self.err("OP105", format!("Cannot look for {} in {}.", show(&ta), show(&list)), s);
            }
            x + order(self.p, &item)
        } else {
            self.param(a, Some(&item), ps).1
        };
        let is = format!("({y} @> ARRAY[{x}])");
        // Where a link leads to nothing, there is nothing in the list.
        (Ty::Bool, if not && matches!(list, Ty::Opt(_)) { format!("COALESCE({is}, false)") } else { is })
    }
    pub fn truth(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params<'p>, not: bool) -> String {
        let (ty, c) = self.sql(t, e, Some(&Ty::Bool), ps, not);
        if !matches!(ty, Ty::Bool | Ty::Err) {
            let text = crate::syntax::one_line(self.src, &self.p.comments, e.s);
            self.err("OP105", format!("Expected Bool, found {}.", show(&ty)), e.s).help =
                (*bare(&ty) == Ty::Bool).then(|| format!("Write `{text} == true`, which is false where there is nothing."));
        }
        c
    }

    /// The `==` in `.name > last or .name == last and .id > id`, which goes on after a row.
    /// There, `>` goes by the rules of that database, to which `Ann` and `ann` can be the
    /// same. So this one does too, or nobody would get to see the second of them.
    fn level(&self, e: &Expr) -> Vec<Span> {
        let text = |e: &Expr| crate::syntax::one_line(self.src, &self.p.comments, e.s);
        let sides: Vec<Vec<&Expr>> = crate::walk::row(Op::Or, e).into_iter().map(|e| crate::walk::row(Op::And, e)).collect();
        let onward = |side: &[&Expr], x: &Expr| {
            let E::Bin(Op::Eq, a, b) = &x.k else { return false };
            let (a, b) = (text(a), text(b));
            let after = |y: &Expr| matches!(&y.k, E::Bin(Op::Lt | Op::Gt, c, d) if [(&a, &b), (&b, &a)].contains(&(&text(c), &text(d))));
            // All else that is asked there is asked here too, so this lets in nobody else.
            sides.iter().any(|other| other.iter().any(|y| after(y)) && other.iter().all(|y| after(y) || side.iter().any(|z| text(z) == text(y))))
        };
        sides.iter().flat_map(|side| side.iter().filter(|x| onward(side, x)).map(|x| x.s)).collect()
    }
    #[allow(clippy::too_many_arguments)]
    fn compare(&mut self, t: &'p Table, op: Op, a: &'p Expr, b: &'p Expr, ps: &mut Params<'p>, not: bool, s: Span) -> (Ty, String) {
        let (in_a, in_b) = (self.has_col(a), self.has_col(b));
        if op == Op::In && in_b {
            return self.member(t, a, b, ps, not, s);
        }
        let sorts = matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge);
        // What an Email contains, or comes before, is any text.
        let beside = |t: &Ty| if *t == Ty::Email && (sorts || op == Op::Contains) { Ty::Text } else { t.clone() };
        // Work out the type from whichever side is a column.
        let (ta, mut x, tb, mut y);
        // Next to a value, a column of another program stays what it is there.
        let compares = sorts || matches!(op, Op::Eq | Op::Ne | Op::In);
        let theirs = if compares && !(in_a && in_b) { self.theirs(t, if in_a { a } else { b }, ps) } else { None };
        // Either side can be a comparison itself, and then it has to be true or
        // false: `.tag == "x"` is false when there is no tag.
        if in_a {
            (ta, x) = self.sql(t, a, None, ps, true);
            let base = bare(&ta).clone();
            if matches!(b.k, E::None) && matches!(op, Op::Eq | Op::Ne) {
                if !matches!(ta, Ty::Opt(_) | Ty::Err) {
                    self.err("OP105", "This column is never `none`.", s);
                }
                return (Ty::Bool, match with_zeros(&ta, &x) {
                    Some((column, zeros)) if op == Op::Eq => format!("({column} IS NULL OR {column} = {zeros})"),
                    // Where unknown is as good as false, an index helps with this one.
                    Some((column, zeros)) if !not => format!("({column} > {zeros})"),
                    _ => format!("({x} IS {}NULL)", if op == Op::Ne { "NOT " } else { "" }),
                });
            }
            // There, anything but 0 is true. Next to a fixed value, an index still helps.
            if let (true, E::Bool(yes), Ty::Bool, Op::Eq | Op::Ne) = (ps.away.is_some(), &b.k, &ta, op) {
                return (Ty::Bool, format!("({x} {} 0)", if *yes == (op == Op::Eq) { "<>" } else { "=" }));
            }
            ps.loose = theirs.is_some();
            (tb, y) = match op {
                _ if in_b => self.sql(t, b, None, ps, true),
                _ if base == Ty::Err => self.param(b, None, ps),
                Op::In => {
                    let all = list(base.clone());
                    let code = self.want(b, &all);
                    let code = ps.add_list(&all, &code);
                    (all, code)
                }
                // A value that may be `none` has to match an empty column.
                Op::Eq | Op::Ne if matches!(ta, Ty::Opt(_)) && self.is_optional(b) => self.param(b, Some(&ta), ps),
                _ => self.value(b, &beside(&base), op, ps),
            };
            x = theirs.unwrap_or(x);
            if in_b {
                let bb = bare(&tb);
                let ok = also(bb, &base) || also(&base, bb) || matches!((bb, &base), (Ty::Decimal(_), Ty::Decimal(_))) || result(op, &base, bb).is_some();
                if !ok && base != Ty::Err && *bb != Ty::Err {
                    self.err("OP105", format!("Cannot combine {} with {}.", show(&ta), show(&tb)), s);
                }
            }
        } else {
            (tb, y) = self.sql(t, b, None, ps, true);
            ps.loose = theirs.is_some();
            // Parameters are numbered, so building the right side first is fine.
            (ta, x) = match bare(&tb).clone() {
                Ty::Err => self.param(a, None, ps),
                base => self.value(a, &beside(&base), op, ps),
            };
            y = theirs.unwrap_or(y);
        }
        ps.loose = false;
        let base = bare(&ta);
        if *base == Ty::Password {
            self.err("OP302", "Secrets cannot be compared.", s).help = Some("Use `auth.login(email, password)`.".into());
        }
        let nullable = matches!(ta, Ty::Opt(_)) || matches!(tb, Ty::Opt(_));
        let away = ps.away.is_some();
        // Also for an enum: the other program can have written a choice with other capitals or accents.
        let exact = away && matches!(op, Op::Eq | Op::Ne | Op::In) && texty(self.p, base) && !ps.level.contains(&s);
        let mail = *base == Ty::Email || *bare(&tb) == Ty::Email;
        // Plain `=` can use an index, so keep it unless both sides can be empty.
        let word = match op {
            Op::Eq if away && matches!((&ta, &tb), (Ty::Opt(_), Ty::Opt(_))) => "<=>",
            Op::Eq if matches!((&ta, &tb), (Ty::Opt(_), Ty::Opt(_))) => "IS NOT DISTINCT FROM",
            Op::Ne if nullable => "IS DISTINCT FROM",
            Op::Eq => "=",
            Op::Ne => "<>",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            // Refused below.
            Op::In if matches!(base, Ty::List(_)) || is_json(base) => "=",
            Op::In => {
                let x = with_zeros(&ta, &x).map_or(x.as_str(), |w| w.0);
                let c = match away {
                    false => format!("({x} = ANY({y}))"),
                    true if exact => format!("({x} IN ({y}) AND {} IN ({}))", ps.exact(mail, x), ps.exact(mail, &y)),
                    // Anything but 0 is true.
                    true if *base == Ty::Bool => format!("(({x} <> 0) IN ({y}))"),
                    true => format!("({x} IN ({y}))"),
                };
                // There, an empty list becomes one with nothing in it that is known.
                return (Ty::Bool, if not && (nullable || away) { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Contains => {
                if !matches!(base, Ty::Text | Ty::Email | Ty::Err) {
                    self.err("OP105", "`contains` searches in text.", s);
                }
                // Not in the order of the column, which only knows the letters a to z.
                let c = match away {
                    true => format!("(LOCATE(LOWER({y}), LOWER({x})) > 0)"),
                    false => format!("(position(lower({y} COLLATE \"default\") in lower({x} COLLATE \"default\")) > 0)"),
                };
                return (Ty::Bool, if not && nullable { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem => {
                let o = match op {
                    Op::Add => "+",
                    Op::Sub => "-",
                    Op::Mul => "*",
                    Op::Rem => "%",
                    // There, `/` gives a part of a whole number too.
                    _ if away && matches!(bare(&ta), Ty::Int) => "DIV",
                    _ => "/",
                };
                if op == Op::Rem && (ta == Ty::Float || tb == Ty::Float) {
                    self.err("OP105", "A query has no `%` for a Float.", s).help = Some("Load the row and work it out there, or count in whole numbers, like cents.".into());
                    return (Ty::Err, x);
                }
                // Without this, a zero would end the request.
                let maybe_zero = matches!(op, Op::Div | Op::Rem) && self.may_be_zero(b);
                let y = if maybe_zero { format!("nullif({y}, 0)") } else { y };
                let gives = result(op, &ta, &tb);
                if gives.is_none() && ta != Ty::Err && tb != Ty::Err {
                    if matches!((&ta, &tb), (Ty::Decimal(_), Ty::Decimal(_))) && op == Op::Div {
                        self.err("OP105", "A query cannot divide a Decimal.", s).help = Some("Multiply it, like `.price * 0.5`, or divide the result: `total.divide(2, 2)`.".into());
                    } else if matches!((&ta, &tb), (Ty::Decimal(_), Ty::Decimal(_))) {
                        self.no_math(op, &ta, &tb, s);
                    } else {
                        let (t, e) = if let Ty::Opt(_) = tb { (&tb, b) } else { (&ta, a) };
                        self.err("OP105", format!("Cannot do arithmetic on {}.", show(t)), s).help = matches!(t, Ty::Opt(_)).then(|| maybe(e));
                    }
                }
                let gives = gives.unwrap_or(Ty::Err);
                // There, a column can be one that is never below 0, and then no result may be
                // either. An exact number has room for all of them, and next to one of those
                // a value would get decimals.
                let signed = |e: &Expr, column: bool, sql: String| match e.k {
                    _ if !away || gives != Ty::Int => sql,
                    E::Neg(_) | E::Bin(Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem, ..) if column => sql,
                    _ if column && !sql.starts_with(IT) => format!("CAST({sql} AS DECIMAL(20, 0))"),
                    _ => format!("CAST({sql} AS SIGNED)"),
                };
                let (x, y) = (signed(a, in_a, x), signed(b, in_b, y));
                return (if maybe_zero { opt(gives) } else { gives }, format!("({x} {o} {y})"));
            }
            _ => {
                self.err("OP401", "This cannot run inside a query.", s);
                "="
            }
        };
        if matches!(base, Ty::List(_)) || is_json(base) {
            let help = if is_json(base) { "Queries cannot look inside JSON. Give what you search by a column of its own." } else { "Look for one value: `x in .tags`." };
            self.err("OP105", format!("{} cannot be compared in a query.", show(&ta)), s).help = Some(help.into());
        } else if sorts && !matches!(base, Ty::Int | Ty::Float | Ty::Decimal(_) | Ty::Time | Ty::Date | Ty::TimeOfDay | Ty::Text | Ty::Email | Ty::Id(_) | Ty::Err) {
            self.err("OP105", format!("{} has no order to compare.", show(&ta)), s);
        }
        if away && *base == Ty::Bool {
            for (side, _) in [(&mut x, in_a), (&mut y, in_b)].into_iter().filter(|s| s.1) {
                *side = format!("({side} <> 0)");
            }
        }
        let order = if in_a && in_b && !away { order(self.p, base) } else { "" };
        let mut c = format!("({x} {word} {y}{order})");
        if exact {
            // Both can be empty where `<=>` is, and it is never unknown.
            let same = if ["<=>", "IS DISTINCT FROM"].contains(&word) { "<=>" } else { "=" };
            let (a, b) = (ps.exact(mail, &x), ps.exact(mail, &y));
            c = format!("({x} {same} {y} AND {a} <=> {b})");
            if op == Op::Ne {
                c = format!("(NOT {c})");
            }
        } else if word == "IS NOT DISTINCT FROM" && !not {
            // That cannot use an index. Where unknown is as good as false, this
            // says the same and can.
            c = format!("(({x} = {y}{order}) OR ({x} IS NULL AND {y} IS NULL))");
        } else if away && word == "IS DISTINCT FROM" {
            c = format!("(NOT ({x} <=> {y}))");
        } else if away && word != "<=>" {
            // No value is only zeros, but those come before each of them.
            let (a, b) = (with_zeros(&ta, &x), with_zeros(&tb, &y));
            let first = if matches!(op, Op::Lt | Op::Le) { a } else { b.filter(|_| sorts) };
            let real = first.map_or(String::new(), |(column, zeros)| format!(" AND {column} > {zeros}"));
            c = format!("({} {word} {}{real})", a.map_or(x.as_str(), |a| a.0), b.map_or(y.as_str(), |b| b.0));
        }
        let coalesce = not && nullable && !["IS NOT DISTINCT FROM", "<=>"].contains(&word) && op != Op::Ne;
        (Ty::Bool, if coalesce { format!("COALESCE({c}, false)") } else { c })
    }

    /// Whether the `where` leaves out all rows that have `none` in this column.
    pub fn leaves_out_none(&mut self, q: &'p Query, col: &'p Expr) -> bool {
        let same = |e: &Expr| steps(e).is_some_and(|a| steps(col).is_some_and(|b| a.iter().map(|x| x.0).eq(b.iter().map(|x| x.0))));
        q.filter.iter().flat_map(|f| crate::walk::row(Op::And, f)).any(|e| match &e.k {
            E::Bin(Op::Ne, a, b) => same(a) && matches!(b.k, E::None),
            E::Bin(Op::In, a, b) => same(a) && !self.has_col(b),
            E::Bin(Op::Eq, a, b) => same(a) && !self.has_col(b) && !self.is_optional(b) || same(b) && !self.has_col(a) && !self.is_optional(a),
            E::Bin(Op::Lt | Op::Le | Op::Gt | Op::Ge, a, b) => same(a) || same(b),
            _ => false,
        })
    }

    fn is_optional(&mut self, e: &'p Expr) -> bool {
        !self.has_col(e) && matches!(self.quiet(|g| g.expr(e, None)).0, Ty::Opt(_))
    }

    /// The value for a column with a file. What a visitor sent is saved first.
    fn saved(&mut self, e: &'p Expr, to: &Ty) -> String {
        let (t, v) = self.expr(e, Some(to));
        if !matches!(bare(&t), Ty::Upload | Ty::Image) || matches!((&t, to), (Ty::Opt(_), Ty::File)) {
            return self.fit(t, v, to, e.s);
        }
        let add = self.query("INSERT INTO op_file (name, kind, data) VALUES ($1, $2, $3) RETURNING id".into());
        match (t, to) {
            (Ty::Opt(_), _) => format!("match {v} {{ Some(u) => Some(cx.keep(&Q{add}, u).await?), None => None }}"),
            (_, Ty::Opt(_)) => format!("Some(cx.keep(&Q{add}, {v}).await?)"),
            _ => format!("cx.keep(&Q{add}, {v}).await?"),
        }
    }

    /// True if `e` is the id of the person making the request.
    pub fn is_me(&mut self, e: &'p Expr) -> bool {
        let E::Field(b, n, _) = &e.k else { return false };
        n == "id" && matches!(b.k, E::Name(_)) && {
            self.quiet(|g| g.expr(b, None)).0 == Ty::SignedIn
        }
    }
    pub fn mine(&mut self, owner: &str, e: &'p Expr) -> bool {
        match &e.k {
            E::Bin(Op::And, a, b) => self.mine(owner, a) || self.mine(owner, b),
            E::Bin(Op::Eq, a, b) => {
                let col = |e: &Expr| matches!(&e.k, E::Col(c) if c == owner);
                (col(a) && self.is_me(b)) || (col(b) && self.is_me(a))
            }
            _ => false,
        }
    }

    /// One total over columns. `rows` means there is always at least one row,
    /// so a column that is never empty gives a total that is never empty.
    fn total(&mut self, t: &'p Table, f: &str, e: &'p Expr, ps: &mut Params<'p>, rows: bool) -> (Ty, String) {
        if !has_col(e) {
            self.err("OP401", format!("`{f}` needs a column, like `.price`."), e.s);
            return (Ty::Err, String::new());
        }
        let (ty, c) = self.sql(t, e, None, ps, false);
        let (base, empty) = match &ty {
            Ty::Opt(b) => (&**b, true),
            b => (b, !rows),
        };
        let maybe = |t: Ty| if empty { opt(t) } else { t };
        let number = matches!(base, Ty::Int | Ty::Float | Ty::Decimal(_));
        match f {
            _ if *base == Ty::Err => (Ty::Err, c),
            "sum" if number && ps.away.is_some() => (base.clone(), format!("coalesce(sum({c}), 0)")),
            // Of exact numbers, it would only give four more decimals than they have.
            "avg" if number && ps.away.is_some() => (maybe(Ty::Float), format!("avg({c} + 0e0)")),
            "sum" if number => (base.clone(), format!("coalesce(sum({c}), 0)::{}", pg(self.p, base))),
            "avg" if number => (maybe(Ty::Float), format!("avg({c})::double precision")),
            "min" | "max" if number || matches!(base, Ty::Time | Ty::Date | Ty::TimeOfDay | Ty::Text | Ty::Email) => (maybe(base.clone()), format!("{f}({c})")),
            _ => {
                let code = if *base == Ty::Password { "OP302" } else { "OP105" };
                self.err(code, format!("`{f}` does not work on {}.", show(&ty)), e.s);
                (Ty::Err, c)
            }
        }
    }

    /// The columns for `into`, in the order the type declares them, and which of
    /// them are what the rows of `db.group` are grouped by.
    fn fill(&mut self, op: &str, t: &'p Table, q: &'p Query, ps: &mut Params<'p>, s: Span) -> Option<(&'p Table, Vec<String>, Vec<String>)> {
        let group = op == "group";
        let Some((name, ns)) = &q.into else {
            self.err("OP401", "`db.group` needs a type to fill.", s).help = Some(format!(
                "Declare `type Total {{ day: Date, n: Int }}` and write `db.group({} into Total {{ day: .created.date(), n: count() }} where ... limit 100)`.",
                t.name
            ));
            return None;
        };
        let Some(to) = self.table(name).filter(|t| !t.stored) else {
            self.err("OP101", format!("There is no type `{name}`."), *ns).help = Some("Declare it with `type`.".into());
            return None;
        };
        self.known_fields(to, &q.fields);
        let keyed = q.fields.iter().any(|f| !is_total(&f.2));
        let (mut cols, mut keys) = (vec![], vec![]);
        for c in &to.cols {
            // What a column never holds, and what is too much for one total.
            if never_stored(bare(&c.ty)) || group && matches!(bare(&c.ty), Ty::List(_) | Ty::Row(_)) {
                self.err("OP105", format!("`db.{op}` cannot fill `{}`, which is {}.", c.name, show(&c.ty)), *ns);
                continue;
            }
            let Some((_, fs, e)) = q.fields.iter().find(|f| f.0 == c.name) else {
                if !matches!(c.ty, Ty::Opt(_)) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
                cols.push(format!("NULL{}", ps.says(&c.ty)));
                continue;
            };
            let many = matches!(&e.k, E::Call(f, a) if matches!(&f.k, E::Name(n) if n == "count" && a.is_empty() || ["sum", "avg", "min", "max"].contains(&n.as_str()) && has_col(e)));
            let (ty, code) = match &e.k {
                _ if !group && many => {
                    self.err("OP401", format!("This is about many rows, and `db.{op}` gives one row at a time."), e.s).help =
                        Some("`db.group` works out totals, and gives one row for each group.".into());
                    (Ty::Err, String::new())
                }
                // A value that the program has already comes along with each row.
                _ if !group => self.sql(t, e, Some(&c.ty), ps, true),
                E::Call(f, args) if is_total(e) => {
                    let E::Name(f) = &f.k else { unreachable!() };
                    match (f.as_str(), args.as_slice()) {
                        ("count", []) => (Ty::Int, "count(*)".into()),
                        ("sum" | "avg" | "min" | "max", [x]) => self.total(t, f, x, ps, keyed),
                        _ => {
                            self.err("OP401", format!("`{f}` cannot be used here like this."), e.s).help =
                                Some("Totals are `count()`, `sum(.x)`, `avg(.x)`, `min(.x)` and `max(.x)`.".into());
                            (Ty::Err, String::new())
                        }
                    }
                }
                E::Col(_) | E::Field(..) | E::Call(..) if has_col(e) => {
                    keys.push((cols.len() + 1).to_string());
                    let (ty, code) = self.sql(t, e, None, ps, false);
                    // Anything but 0 is true, and all of that is one group.
                    let code = if ps.away.is_some() && *bare(&ty) == Ty::Bool { format!("({code} <> 0)") } else { code };
                    (ty, code)
                }
                _ => {
                    self.err("OP401", "This cannot be grouped by.", e.s).help =
                        Some("Use a column like `.status`, a day like `.created.date_in(zone)`, or a total like `count()`.".into());
                    (Ty::Err, String::new())
                }
            };
            if !takes(&c.ty, &ty) {
                let (far, text) = (steps(e).is_some_and(|s| s.len() > 1), one_line(self.src, &self.p.comments, e.s));
                let d = self.err("OP105", format!("`{}` is {}, this is {}.", c.name, show(&c.ty), show(&ty)), *fs);
                if takes(&opt(c.ty.clone()), &ty) {
                    let when = if far { "when there is no such row, or when whoever asks may not see it" } else { "when there is nothing to work with" };
                    d.help = Some(format!("It is `none` {when}. Declare `{}: {}`, or say what it is then, like `{text} ?? ...`.", c.name, show(&ty)));
                }
            }
            cols.push(code);
        }
        if ps.away.is_some() {
            self.far.insert(name.clone());
            return Some((to, cols, keys));
        }
        if t.theirs || ps.joined.iter().any(|j| j.t.theirs) {
            self.strange.insert(name.clone());
        }
        self.grouped.insert(name.clone());
        Some((to, cols, keys))
    }

    /// `.tags.concat([x])` and `.tags.without(x)`, as the new value of `.tags`.
    /// The database changes the list that it has at that moment, so nothing gets
    /// lost that others add at the same time. `None` if it is something else.
    fn changed(&mut self, t: &'p Table, c: &'p Column, e: &'p Expr, ps: &mut Params<'p>) -> Option<String> {
        let (E::Call(f, args), Ty::List(item)) = (&e.k, &c.ty) else { return None };
        let (E::Field(on, m, _), [x]) = (&f.k, &args[..]) else { return None };
        if !(m == "concat" || m == "without") || has_col(x) {
            return None;
        }
        let old = match &on.k {
            E::Col(n) if *n == c.name => {
                if ps.away.is_some() {
                    self.not_there("change a list that is there", e.s, LOAD);
                }
                ours(self.p, t, &c.ty, format!("\"{}\"", c.called()))
            }
            _ => self.changed(t, c, on, ps)?,
        };
        if m == "concat" {
            let v = self.want(x, &c.ty);
            // The database looks at the size of the whole list, but not at that
            // of each text in it.
            let new = ps.add(&c.ty, &within(&c.name, &c.ty, limit(&c.ty, &Limits::default(), &c.items, "v"), v));
            return Some(format!("({old} || {new})"));
        }
        let v = self.want(x, item);
        if !is_json(item) {
            return Some(format!("array_remove({old}, {})", ps.add(item, &v)));
        }
        let n = ps.push(format!("rt::save::<{}>(cx, {v})", rust(item)));
        let [x, v] = ["x".into(), format!("${n}::jsonb")].map(|x| format!("jsonb_strip_nulls({})", plainly(self.p, item, &x, 0)));
        Some(format!("(SELECT coalesce(jsonb_agg(x ORDER BY n), '[]') FROM jsonb_array_elements({old}) WITH ORDINALITY AS l(x, n) WHERE {x} IS DISTINCT FROM {v})"))
    }

    /// The field that `.address.city` leads to. Every step before it has to be
    /// one record.
    pub fn inside(&mut self, t: &'p Table, names: &'p [(String, Span)]) -> Option<&'p Column> {
        let (mut of, mut found) = (t, None);
        for (i, (n, s)) in names.iter().enumerate() {
            let Some(c) = self.col(of, n) else {
                if i == 0 {
                    // Only `id` is a column without being declared.
                    let ty = self.column(t, n, *s);
                    if ty != Ty::Err {
                        self.err("OP105", format!("`.{n}` is {}, which has no fields.", show(&ty)), *s);
                    }
                } else {
                    let known = self.others(of.cols.iter().map(|c| &c.name));
                    self.unknown("OP101", &format!("field on {}", of.name), n, *s, &known);
                }
                return None;
            };
            found = Some(c);
            if i + 1 == names.len() {
                break;
            }
            match bare(&c.ty) {
                Ty::Row(r) => of = self.table(r)?,
                Ty::Err => return None,
                ty => {
                    let (msg, help) = match ty {
                        Ty::List(_) => (format!("`.{n}` is a list, so this could be about any value in it."), "Load the row with `lock`, and set the whole list: `db.one(Order where .id == id lock)`."),
                        ty => (format!("`.{n}` is {}, which has no fields.", show(ty)), ""),
                    };
                    self.err("OP105", msg, *s).help = Some(help.into()).filter(|h: &String| !h.is_empty());
                    return None;
                }
            }
        }
        found
    }

    /// The order in which another database has to set these columns. It does one after
    /// the other, and a value finds what is there by then. So what reads a column comes
    /// before what sets it.
    fn in_turn(&mut self, q: &'p Query) -> Vec<&'p str> {
        let mut left: Vec<(&str, Vec<&str>, Span)> = q.fields.iter().map(|(n, s, e)| {
            let mut reads = vec![];
            ways(e, &mut |way| reads.push(way[0].0));
            (n.as_str(), reads, *s)
        }).collect();
        let mut turns = vec![];
        while !left.is_empty() {
            let read = |i: usize| left.iter().enumerate().any(|(j, l)| j != i && l.1.contains(&left[i].0));
            let Some(i) = (0..left.len()).find(|i| !read(*i)) else {
                self.not_there("set two columns that each need what the other one was before", left[0].2, "Load the row with `lock`, and set both to what the program works out.");
                break;
            };
            turns.push(left.remove(i).0);
        }
        turns
    }

    pub fn db(&mut self, op: &str, q: &'p Query, s: Span) -> (Ty, String) {
        // A value in a query can come from another one.
        let place = self.place.take();
        let done = self.one_query(op, q, s);
        self.place = place;
        done
    }
    fn one_query(&mut self, op: &str, q: &'p Query, s: Span) -> (Ty, String) {
        let bad = (Ty::Err, String::new());
        let unused = std::mem::take(&mut self.unused);
        if self.not_in_tests(op) {
            if self.for_new() {
                self.err("OP204", "`first_rows` only adds rows, each on a line of its own.", s).help = Some("There is nothing to look up or to change in a new database. An insert can give the row that it has made: `let menu = db.insert(Menu { ... })`.".into());
                return bad;
            }
            let d = self.err("OP204", "A test only adds rows, on a line of its own, and then looks at pages.", s);
            d.help = Some(if op == "insert" { "Write it before the `assert`, like `let note = db.insert(...)`." } else { "Open the page that shows this, like `as ann get \"/notes\"`, and look at its `text`." }.into());
            return bad;
        }
        self.use_effect(if ["insert", "update", "delete"].contains(&op) { "db.write" } else { "db.read" }, s);
        let Some(t) = self.table(&q.table).filter(|t| t.stored) else {
            let known = self.others(self.p.tables.iter().filter(|t| t.stored).map(|t| &t.name));
            let near = known.iter().find(|k| k.eq_ignore_ascii_case(&q.table)).cloned();
            let small = q.table.starts_with(|c: char| c.is_ascii_lowercase());
            let d = self.err("OP401", format!("There is no table `{}`.", q.table), q.ts);
            d.help = Some(match &near {
                Some(t) => format!("Write `{t}`."),
                None if small => format!("Tables: {}. Only rows that got a name before, in this block or around it, have one in small letters: `let found = Note for user where ...`.", known.join(", ")),
                None => format!("Tables: {}.", known.join(", ")),
            });
            d.edit = near.map(|t| (q.ts, t));
            return bad;
        };
        let (one, all, count) = (op == "one", op == "all", op == "count");
        let (insert, update, delete) = (op == "insert", op == "update", op == "delete");
        let (total, group) = (["sum", "avg", "min", "max"].contains(&op), op == "group");
        if !(one || all || count || insert || update || delete || total || group) {
            self.err("OP401", format!("There is no `db.{op}`."), s).help = Some("Use db.one, db.all, db.count, db.sum, db.avg, db.min, db.max, db.group, db.insert, db.update or db.delete.".into());
            return bad;
        }

        // Clauses that belong to this operation.
        let need = |c: bool, m: &str, g: &mut Self| {
            if c {
                g.err("OP401", format!("`db.{op}` {m}."), s);
            }
        };
        need(insert && q.filter.is_some(), "has no `where`", self);
        need(update && q.set.is_none(), "needs `set .column = value`", self);
        need(!update && q.set.is_some(), "has no `set`", self);
        if !insert && q.into.is_none() && q.set.is_none() && !q.fields.is_empty() {
            let d = self.err("OP401", format!("`db.{op}` takes no values in braces."), s);
            if one || all || group {
                d.help = Some(format!("To load just some columns, or some of what they lead to, name a type for them: `type Line {{ title: Text }}`, and `db.{op}({} into Line {{ title: .title }} ...)`.", t.name));
            }
            return bad;
        }
        need(!all && !one && q.lock.is_some(), "has no `lock`", self);
        if let Some(s) = q.lock {
            // Others have to wait, which a page that anyone can link to must not cause.
            self.use_effect("db.write", s);
        }
        need(!group && !all && !one && q.into.is_some(), "has no `into`", self);
        need(!total && q.of.is_some(), "does not take a column", self);
        if total && q.of.is_none() {
            self.err("OP401", format!("`db.{op}` needs a column."), s).help = Some(format!("Write it after the table: `db.{op}({} .price where ...)`.", t.name));
            return bad;
        }
        need(!all && !one && !group && !q.order.is_empty(), "has no `order`", self);
        need(!all && !group && (q.limit.is_some() || q.offset.is_some()), "has no `limit`", self);
        if (one || update || delete) && q.filter.is_none() {
            let d = self.err("OP404", format!("`db.{op}` needs a `where`."), s);
            d.help = Some(if one { "Say which row, like `where .id == id`." } else { "To change every row on purpose, write `where true`." }.into());
        }
        // Without a column to group by there is only one row.
        let grouped = group && q.fields.iter().any(|f| !is_total(&f.2));
        if (all || grouped) && q.limit.is_none() {
            let d = self.err("OP405", "This could load the whole table.", s);
            d.help = Some("Add a `limit`.".into());
            d.edit = Some(((q.end, q.end), " limit 100".into()));
        }

        if let Some(Expr { k: E::Int(n), s }) = &q.limit {
            if *n > MAX_LIMIT {
                self.err("OP405", format!("A query loads at most {MAX_LIMIT} rows."), *s).help = Some("Use `offset` for more pages.".into());
            }
        }
        if let Some(e) = &q.offset {
            let far = |n: i64| !(0..=MAX_OFFSET).contains(&n);
            match (&q.reach, self.always(e)) {
                (Some((n, s)), _) if n.parse().map_or(true, far) => {
                    self.err("OP405", format!("A query passes over at most {MAX_OFFSET} rows."), *s).help = Some(FURTHER.into());
                }
                (_, Some(n)) if far(n) => {
                    self.err("OP405", format!("A query passes over at most {MAX_OFFSET} rows."), e.s).help = Some(FURTHER.into());
                }
                (None, None) => {
                    let d = self.err("OP405", "This can pass over any number of rows, and the database reads all of them first.", e.s);
                    d.help = Some(format!("Say how far it goes, for example `max 10000`. After that, the list is empty. {FURTHER}"));
                    d.edit = Some(((q.reach_at, q.reach_at), " max 10000".into()));
                }
                _ => {}
            }
        }

        // Rows that belong to someone.
        let asks = self.asked(op, t, q, s).map(Rc::new);
        self.searches(op, t, q, s);
        let mut ps = Params::new(self.p, t);
        let away = ps.away;
        (ps.asks, ps.open, ps.apart) = (asks.clone(), q.any_owner.is_some(), update || delete);
        if asks.is_some() {
            (ps.hidden, ps.splits) = (self.hidden(op, t, q), self.splits(op, t, q));
        }
        // Columns of two tables can have the same name.
        let mut far = q.into.is_some() && !group;
        worked(op, q).for_each(|e| paths(e, &mut |_| far = true));
        self.place = far.then(|| At::table(t));
        let (name, cols) = (t.sql(), COLUMNS);
        let from = if far && !ps.apart { format!("{name}{JOINS}") } else { name.clone() };
        let row = Ty::Row(t.name.clone());
        if (!q.fields.is_empty() && q.into.is_none()) || insert {
            self.known_fields(t, &q.fields);
        }
        let (mut sets, mut moves) = (vec![], vec![]);
        for (n, fs, e) in q.fields.iter().filter(|_| q.into.is_none()) {
            if n == "id" && t.key.kind == Kind::Text {
                if update {
                    self.err("OP105", "Others point to a row by its `id`, so that never changes.", *fs);
                }
                let v = self.want(e, &Ty::Text);
                let l = &t.key.limits;
                let all = Limits { min: l.min.clone().or(Some("1".into())), max: l.max.clone().or(Some(LONGEST_ID.into())) };
                sets.push((n, ps.add(&Ty::Text, &within(n, &Ty::Text, limit(&Ty::Text, &all, &Limits::default(), "v"), v))));
                continue;
            }
            let Some(c) = self.col(t, n) else { continue };
            let changed = if update { self.changed(t, c, e, &mut ps) } else { None };
            ps.loose = t.theirs && away.is_none();
            let v = if let Some(v) = changed {
                if t.theirs { kept(self.p, t, c, v) } else { v }
            } else if update && has_col(e) {
                ps.loose = false;
                // Who may do this can depend on it, inside a query on another table.
                let old = std::mem::replace(&mut self.place, (far || asks.is_some()).then(|| At::table(t)));
                let (ty, v) = self.sql(t, e, Some(&c.ty), &mut ps, true);
                if !takes(&c.ty, &ty) {
                    let d = self.err("OP105", format!("`{n}` is {}, this is {}.", show(&c.ty), show(&ty)), *fs);
                    d.help = match (&ty, &c.ty) {
                        (Ty::Opt(of), to) if takes(to, of) => Some(maybe(e)),
                        (from, to) => match (bare(from), bare(to)) {
                            (Ty::Decimal(_), Ty::Decimal(places)) => Some(format!("Say that it may be rounded: `(...).round({places})`.")),
                            _ => None,
                        },
                    };
                }
                // Between two columns of another program, a type of its own stays.
                let same = if t.theirs && ranges(c, "").is_empty() { self.theirs(t, e, &mut ps) } else { None };
                self.place = old;
                match same {
                    Some(same) => same,
                    _ if t.theirs => kept(self.p, t, c, v),
                    _ => v,
                }
            } else if *bare(&c.ty) == Ty::File {
                let v = self.saved(e, &c.ty);
                ps.add(&c.ty, &v)
            } else {
                let v = self.want(e, &c.ty);
                // A value that is too long gets a clear message instead of a database error.
                ps.add(&c.ty, &within(n, &c.ty, limit(&c.ty, &c.limits, &c.items, "v"), v))
            };
            ps.loose = false;
            // Another program can have kept an address with capitals. Ours never are.
            let copied = !t.theirs && *bare(&c.ty) == Ty::Email && self.p.tables.iter().any(|t| t.theirs);
            if insert {
                self.first_choice(t, c, e);
            } else {
                let old = ours(self.p, t, &c.ty, format!("\"{}\"", c.called()));
                moves.extend(self.step((t, c), (e, q), (&old, &ps.typed(&c.ty, &v)), away.is_some()).map(|step| (n, step)));
            }
            sets.push((n, if copied { format!("lower({v} COLLATE \"C\")") } else { v }));
        }
        if update && away.is_some() {
            let turns = self.in_turn(q);
            sets.sort_by_key(|set| turns.iter().position(|t| t == set.0));
        }
        let mut parts: Vec<(&String, String)> = vec![];
        for (i, p) in q.paths.iter().enumerate().filter(|_| update) {
            let (column, at) = &p.names[0];
            if away.is_some() {
                self.not_there("change a part of a record", (at.0, p.names.last().unwrap().1.1), LOAD);
                continue;
            }
            let same = |o: &Path| o.names.iter().zip(&p.names).all(|(a, b)| a.0 == b.0);
            if q.paths[..i].iter().any(same) || q.fields.iter().any(|f| f.0 == *column) {
                self.err("OP102", "This is set twice.", (at.0, p.names.last().unwrap().1.1));
            }
            let Some(f) = self.inside(t, &p.names) else {
                self.quiet(|g| g.expr(&p.value, None));
                continue;
            };
            if has_col(&p.value) {
                self.err("OP401", "A query cannot look inside JSON, so this takes no columns.", p.value.s).help =
                    Some("Load the row with `lock`, calculate the new value, and set it: `db.one(Page where .id == id lock)`.".into());
                continue;
            }
            let v = self.want(&p.value, &f.ty);
            let limit = p.names[1..p.names.len() - 1].iter().rev().fold(limit(&f.ty, &f.limits, &f.items, "v").map(|l| format!("rt::at({:?}, {l})", f.name)), |l, n| l.map(|l| format!("rt::at({:?}, {l})", n.0)));
            // `none` is written as JSON, because a NULL would clear the column.
            let v = ps.push(format!("rt::save::<{}>(cx, {})", rust(&f.ty), within(column, &f.ty, limit, v)));
            let path: Vec<_> = p.names[1..].iter().map(|n| format!("\"{}\"", n.0)).collect();
            let old = parts.iter().position(|p| p.0 == column);
            let now = || ours(self.p, t, &self.col(t, column).map_or(Ty::Err, |c| c.ty.clone()), format!("\"{}\"", t.column(column)));
            let now = old.map_or_else(now, |n| parts.remove(n).1);
            parts.push((column, format!("jsonb_set({now}, '{{{}}}', ${v}::jsonb)", path.join(","))));
        }
        sets.extend(parts);
        if update {
            self.unwatched(t, q);
        }
        // There, a column can have a type of its own that only a value on its own
        // takes over. So the condition looks at the steps, and not the new value.
        let by_type = t.theirs && away.is_none();
        let mut real_days = None;
        // The query up to its `where`, and what comes after that.
        let (mut sql, mut end) = (String::new(), String::new());
        let (mut result, mut to) = (row.clone(), t);
        // What each field of a group is filled with.
        let mut fields = vec![];
        if group {
            let Some((filled, cols, keys)) = self.fill(op, t, q, &mut ps, s) else { return bad };
            fields.clone_from(&cols);
            // Named, so that ORDER BY can use them.
            let cols: Vec<_> = cols.iter().zip(&filled.cols).map(|(c, to)| format!("{c} AS \"{}\"", to.name)).collect();
            sql = format!("SELECT {} FROM {from}", cols.join(", "));
            if !keys.is_empty() {
                end = format!(" GROUP BY {}", keys.join(", "));
            }
            (result, to) = (Ty::Row(filled.name.clone()), filled);
        } else if q.into.is_some() {
            let Some((filled, cols, _)) = self.fill(op, t, q, &mut ps, s) else { return bad };
            sql = format!("SELECT {} FROM {from}", if cols.is_empty() { "true".into() } else { cols.join(", ") });
            (result, to) = (Ty::Row(filled.name.clone()), filled);
        } else if total {
            let mut c;
            (result, c) = self.total(t, op, q.of.as_ref().unwrap(), &mut ps, false);
            // The first one and the last one are at the ends of an index, but only as they are.
            let of = c.strip_prefix(op).and_then(|c| c.strip_prefix('(')?.strip_suffix(')'));
            let real = of.filter(|_| away.is_some()).and_then(|c| with_zeros(&result, c)).map(|(column, zeros)| (format!("{op}({column})"), format!("{column} > {zeros}")));
            if let Some((all, test)) = real {
                c = all;
                real_days = Some(test);
            }
            sql = format!("SELECT {c} FROM {from}");
        } else if insert {
            if t.key.kind == Kind::None && away.is_some() && !unused && known_by(t).is_none() {
                self.not_there("give a new row back that has no id", s, if t.can_clash() {
                    "Take what is `unique` out of the table here, and only write `db.insert(...)`. If there is one like it already, the visitor gets 409."
                } else {
                    "Only write `db.insert(...)`. What is in the row is what this puts there."
                });
            }
            if t.key.kind == Kind::Text && !q.fields.iter().any(|f| f.0 == "id") {
                self.err("OP109", "`id` is missing.", s).help = Some(format!("The ids of {} are texts, so whoever adds a row gives it one.", t.name));
            }
            for c in &t.cols {
                let optional = c.default.is_some() || matches!(c.ty, Ty::Opt(_));
                if !optional && !q.fields.iter().any(|f| f.0 == c.name) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
            }
            // The database may still have a default from an older program.
            let rest = t.cols.iter().filter(|c| !q.fields.iter().any(|f| f.0 == c.name));
            sets.extend(rest.filter_map(|c| Some((&c.name, filled(self.p, t, bare(&c.ty), c.default.as_ref()?)?))));
            // Many programs make these themselves, and then the database there does not.
            static ID: LazyLock<String> = LazyLock::new(|| "id".into());
            if t.theirs && t.key.kind == Kind::Uuid {
                sets.push((&ID, if away.is_some() { ps.add(&Ty::Id(t.name.clone()), "rt::new_uuid()?") } else { "gen_random_uuid()".into() }));
            }
        } else if update {
            let all: Vec<_> = sets.iter().map(|(n, v)| match moves.iter().find(|s| s.0 == *n) {
                Some((_, Step { test, no })) if !by_type => format!("\"{}\" = CASE WHEN {test} THEN {v} ELSE {no}{} END", t.column(n), if away.is_some() { "" } else { "::text" }),
                // The text of a choice that was worked out, or that another column has. With
                // a row of this table, the database turns it into the type that this one has.
                _ if by_type && !is_param(v) && self.col(t, n).is_some_and(|c| matches!(bare(&c.ty), Ty::Enum(_))) => {
                    let c = t.column(n);
                    format!("\"{c}\" = (jsonb_populate_record({name}.*, jsonb_build_object({}, {v}))).\"{c}\"", text(c))
                }
                _ => format!("\"{}\" = {}", t.column(n), self.col(t, n).map_or(v.clone(), |c| linked(self.p, t, c, v))),
            }).collect();
            sql = format!("UPDATE {name} SET {}", all.join(", "));
        } else if delete {
            sql = format!("DELETE FROM {name}");
        } else {
            sql = format!("SELECT {} FROM {from}", if count { "count(*)" } else { cols });
        }
        // A calculation that goes wrong would say something about a row that whoever
        // asks may not see. So it waits until the database knows that they may.
        let (late, first): (Vec<&Expr>, Vec<&Expr>) = match &q.filter {
            Some(f) if ps.splits || calculates(f) => crate::walk::row(Op::And, f).into_iter().partition(|e| calculates(e)),
            f => (vec![], f.iter().collect()),
        };
        let late: Vec<String> = late.into_iter().map(|e| self.condition(t, e, &mut ps)).collect();
        let tests: Vec<String> = first.into_iter().map(|e| self.condition(t, e, &mut ps)).collect::<Vec<_>>().into_iter().chain(real_days).collect();
        for (i, (e, desc)) in q.order.iter().enumerate() {
            let (ty, col, none) = match &e.k {
                E::Col(n) if group && n == "id" && !to.cols.iter().any(|c| c.name == "id") => {
                    self.err("OP401", format!("{} has no field `id`.", to.name), e.s);
                    continue;
                }
                E::Col(n) if group && to.cols.iter().any(|c| c.name == *n) => {
                    let ty = self.column(to, n, e.s);
                    self.sortable(&ty, e.s);
                    // Inside of a calculation, the name can be that of a column.
                    let with = to.cols.iter().position(|c| c.name == *n).and_then(|i| fields.get(i));
                    (ty, format!("\"{n}\""), with.cloned())
                }
                E::Col(_) | E::Field(..) if group => {
                    let same = steps(e).and_then(|s| q.fields.iter().find(|f| steps(&f.2).is_some_and(|x| x.iter().map(|x| x.0).eq(s.iter().map(|s| s.0)))));
                    let d = self.err("OP401", format!("The rows of `db.group` are sorted by a field of {}.", to.name), e.s);
                    d.help = Some(same.map_or("Give it a field with this, and sort by that.".into(), |f| format!("Sort by the field that has this: `.{}`.", f.0)));
                    d.edit = same.map(|f| (e.s, format!(".{}", f.0)));
                    continue;
                }
                // A field of the type is what it was filled with.
                E::Col(n) if q.into.is_some() && n != "id" && self.col(t, n).is_none() && q.fields.iter().any(|f| f.0 == *n) => {
                    let with = q.fields.iter().find(|f| f.0 == *n).map(|f| &f.2);
                    let text = with.map_or(String::new(), |e| one_line(self.src, &self.p.comments, e.s));
                    let d = self.err("OP401", format!("`.{n}` is a field of {}, and this sorts the rows of {}.", to.name, t.name), e.s);
                    d.help = Some(if with.is_some_and(|e| steps(e).is_some()) { format!("Sort by what it is filled with: `{text}`.") } else { "Sort by a column, like `.created`.".into() });
                    d.edit = with.filter(|e| steps(e).is_some()).map(|_| (e.s, text));
                    continue;
                }
                _ => {
                    let Some((_, ty, raw)) = self.reached(t, e, &mut ps) else { continue };
                    self.sortable(&ty, e.s);
                    // There, anything but 0 is true, and the numbers themselves have another order.
                    let raw = if away.is_some() && *bare(&ty) == Ty::Bool { format!("({raw} <> 0)") } else { raw };
                    if self.leaves_out_none(q, e) {
                        (ty, raw, None)
                    } else {
                        let col = if away.is_some() { no_zeros(&ty, raw) } else { raw };
                        (ty, col.clone(), Some(col))
                    }
                }
            };
            let desc = if *desc { " DESC" } else { "" };
            end.push_str(if i == 0 { " ORDER BY " } else { ", " });
            // By itself, that database has `none` before everything else.
            if let (Some(none), Some(_), Ty::Opt(_)) = (none, away, &ty) {
                _ = write!(end, "{none} IS NULL{desc}, ");
            }
            _ = write!(end, "{col}{desc}");
            // It would sort all rows by the rest, although nothing is left to sort.
            if away.is_some() && !group && matches!(&e.k, E::Col(c) if self.unlike(t, c)) {
                break;
            }
        }
        if one {
            end.push_str(" LIMIT 1");
        }
        // Written in place, so that Postgres knows it when it makes a plan.
        if let Some(E::Int(n)) = q.limit.as_ref().map(|e| &e.k) {
            _ = write!(end, " LIMIT {}", n.min(&MAX_LIMIT));
        } else if let Some(e) = &q.limit {
            let v = self.want(e, &Ty::Int);
            _ = match away {
                None => write!(end, " LIMIT least(greatest({}, 0), {MAX_LIMIT})", ps.add(&Ty::Int, &v)),
                Some(_) => write!(end, " LIMIT {}", ps.add(&Ty::Int, &format!("i64::clamp({v}, 0, {MAX_LIMIT})"))),
            };
        }
        // Too far is after the end of the list, and the database is not asked.
        let mut reach = None;
        if let Some(E::Int(n)) = q.offset.as_ref().map(|e| &e.k) {
            _ = write!(end, " OFFSET {n}");
        } else if let Some(e) = &q.offset {
            let skip = self.want(e, &Ty::Int);
            let v = if q.reach.is_some() { "skip" } else { &skip };
            _ = match away {
                None => write!(end, " OFFSET greatest({}, 0)", ps.add(&Ty::Int, v)),
                Some(_) => write!(end, " OFFSET {}", ps.add(&Ty::Int, &format!("i64::max({v}, 0)"))),
            };
            reach = q.reach.as_ref().map(|r| (skip, &r.0));
        }
        if q.lock.is_some() && away.is_some() {
            end.push_str(" FOR UPDATE");
        } else if q.lock.is_some() {
            // Not `FOR UPDATE`. That also waits for everyone who has just added a
            // row that points at this one, and they would wait for each other.
            end.push_str(" FOR NO KEY UPDATE");
            if far {
                _ = write!(end, " OF {}", t.short());
            }
        }
        // A new password signs that person out everywhere. Tokens went to the old
        // address, or were for the old password.
        let changes = |ty: Ty| update && t.name == "User" && t.cols.iter().any(|c| *bare(&c.ty) == ty && q.fields.iter().any(|f| f.0 == c.name));
        let password = changes(Ty::Password);
        let tokens = self.tokens && (password || changes(Ty::Email));
        let new: Vec<(&String, String)> = sets.iter().map(|(n, v)| (*n, self.col(t, n).map_or(v.clone(), |c| ps.typed(&c.ty, v)))).collect();
        let sight: Vec<_> = t.cols.iter().filter(|c| (one || all) && !hidden(bare(&c.ty))).filter_map(|c| Some((c.name.as_str(), self.sight(t, q, Some(&c.name))?))).collect();
        if one || all || group || total {
            self.gives(t, q);
        }
        // The query for whoever asks, and the Rust that runs it.
        let mut call = |g: &mut Self, ps: &mut Params<'p>| {
            // What has to be true for them.
            let may = asks.as_ref().and_then(|a| g.right(t, q, a, &new, ps).test());
            let mut sql = sql.clone();
            if insert {
                let mut sets = sets.clone();
                if let (Some(_), [], Some(c)) = (&may, &sets[..], t.cols.first()) {
                    sets.push((&c.name, format!("NULL{}", ps.says(&c.ty))));
                }
                let names: Vec<_> = sets.iter().map(|s| format!("\"{}\"", t.column(s.0))).collect();
                let values = sets.iter().map(|(n, v)| g.col(t, n).map_or(v.clone(), |c| linked(g.p, t, c, v))).collect::<Vec<_>>().join(", ");
                sql = match &may {
                    Some(may) => format!("INSERT INTO {name} ({}) SELECT {values}{} WHERE {may}", names.join(", "), if away.is_some() { " FROM DUAL" } else { "" }),
                    None if names.is_empty() && away.is_none() => format!("INSERT INTO {name} DEFAULT VALUES"),
                    None => format!("INSERT INTO {name} ({}) VALUES ({values})", names.join(", ")),
                };
                if t.can_clash() && away.is_none() {
                    sql.push_str(" ON CONFLICT DO NOTHING");
                }
                if !unused && away.is_none() {
                    _ = write!(sql, " RETURNING {cols}");
                }
            }
            let mut tests = tests.clone();
            // Without `for`, a query on such a table says itself that the rows are theirs.
            let theirs = may.is_some() || asks.is_none() && q.any_owner.is_none() && (g.guarded(t) || t.name == "User");
            tests.extend(may.iter().filter(|_| !insert).cloned());
            if !late.is_empty() {
                let late = late.join(" AND ");
                let first = if tests.is_empty() { "true".into() } else { tests.join(" AND ") };
                tests.push(if theirs { format!("CASE WHEN {first} THEN {late} ELSE false END") } else { late });
            }
            if by_type && !moves.is_empty() {
                // Only for a row that all the rest fits.
                let first = if tests.is_empty() { "true".into() } else { tests.join(" AND ") };
                let all: Vec<_> = moves.iter().map(|(_, Step { test, no })| format!("CASE WHEN {test} THEN true ELSE {no} > 0 END")).collect();
                tests.push(format!("CASE WHEN {first} THEN {} ELSE false END", all.join(" AND ")));
            }
            if !tests.is_empty() {
                _ = write!(sql, " WHERE {}", tests.join(" AND "));
            }
            sql.push_str(&end);
            sql = g.with_sides(sql, t, q, ps);
            sql = g.with_joined(sql, ps);
            // Every table that is not the one it is about has a name like this.
            if away.is_some() && (update || delete) && sql.contains(&format!("{name} op_")) {
                let (whom, open) = if asks.is_some() { (format!(" for {}{}", g.signed_in().0, if update { " to change" } else { " to delete" }), format!(" with `{} any_owner`", t.name)) } else { Default::default() };
                g.not_there(&format!("change rows of {} while it looks at others of that table", t.name), s,
                    &format!("Load the row first, and then change that one: `let row = db.one({}{whom} where ... lock)?`, and then `where .id == row.id`{open}.", t.name));
            }
            if password || tokens {
                let gone = |from: &str| format!(", {from}s AS (DELETE FROM {from} WHERE user_id IN (SELECT id FROM changed))");
                let gone = [(password, "op_session"), (tokens, "op_token")].map(|(yes, from)| if yes { gone(from) } else { String::new() }).concat();
                let id = if t.theirs { format!("\"{}\"::{} AS id", t.key.name, pg_key(t.key.kind)) } else { "id".into() };
                sql = format!("WITH changed AS ({sql} RETURNING {id}){gone} SELECT count(*) FROM changed");
            }
            let mut used: Vec<usize> = (1..=ps.all.len()).collect();
            if asks.is_some() || ps.spare {
                // A right can turn out not to need a value.
                (sql, used) = on_its_own(&sql);
            }
            let before = if far { format!("{}.", t.short()) } else { String::new() };
            let id = if sql.contains(COLUMNS) { g.rows_of(sql, t, &before) } else { g.query_in(away, sql) };
            g.saw(id, &sight);
            // Which database it is for, and how that wants the values.
            let (cx, by) = away.map_or(("cx".into(), "&"), |n| (format!("cx.on({n})"), ""));
            let given = |used: &[usize]| used.iter().map(|n| format!("{by}p{n}")).collect::<Vec<_>>().join(", ");
            let refs = given(&used);
            let run = |f: &str| format!("{cx}.{f}(&Q{id}, &[{refs}]).await?");
            // Nothing was added, because they may not, or because there is one like it.
            let refused = may.filter(|_| insert && t.can_clash()).map(|may| {
                let (test, used) = on_its_own(&may);
                let id = g.query_in(away, format!("SELECT count(*){} WHERE {test}", if away.is_some() { " FROM DUAL" } else { "" }));
                format!("{cx}.count(&Q{id}, &[{}]).await? == 0", given(&used))
            });
            let read = match (&q.into, away) {
                (Some(_), None) => format!("row_{}", to.name),
                (Some(_), Some(_)) => format!("far_{}", to.name),
                _ => format!("R{id}"),
            };
            let rows = |f: &str| format!("{cx}.{f}(&Q{id}, &[{refs}], {read}).await?");
            match op {
                "all" | "group" => rows("all"),
                "one" => rows("one"),
                "insert" if away.is_some() => {
                    let added = format!("{cx}.insert(&Q{id}, &[{refs}], {}).await?", t.can_clash());
                    let why = if asks.is_some() && !t.can_clash() { "NotFound" } else { "Conflict" };
                    if unused {
                        let why = refused.map_or(format!("Stop::{why}"), |r| format!("if {r} {{ Stop::NotFound }} else {{ Stop::Conflict }}"));
                        return format!("if {added}.is_none() {{ return Err({why}); }}");
                    }
                    // It does not give the new row back, so that is another query. An id
                    // that it did not make itself is one of the values, and so is what
                    // finds a row without one.
                    let value = |name: &str| sets.iter().find(|s| s.0 == name).map(|s| s.1.clone());
                    let by = known_by(t).filter(|_| t.key.kind == Kind::None);
                    let same = |c: &Column| format!("\"{}\" = {}", c.called(), value(&c.name).unwrap_or_default());
                    let test = match (&by, value("id")) {
                        (Some(by), _) => by.iter().map(|c| same(c)).collect::<Vec<_>>().join(" AND "),
                        (None, Some(id)) => format!("\"{}\" = {id}", t.key.name),
                        (None, None) => format!("\"{}\" = $1", t.key.name),
                    };
                    let (sql, used) = on_its_own(&format!("SELECT {cols} FROM {name} WHERE {test}"));
                    let load = g.rows_of(sql, t, "");
                    let given = if by.is_none() && value("id").is_none() { "rt::give::<i64>(cx, id)".into() } else { given(&used) };
                    let load = format!("Some(id) => Some(rt::added({cx}.one(&Q{load}, &[{given}], R{load}).await?)?)");
                    match refused {
                        Some(refused) => format!("match {added} {{ {load}, None if {refused} => return Err(Stop::NotFound), None => None }}"),
                        None if t.can_clash() => format!("match {added} {{ {load}, None => None }}"),
                        None => format!("(match {added} {{ {load}, None => None }}).ok_or(Stop::{why})?"),
                    }
                }
                "insert" => match (unused, refused) {
                    (true, Some(refused)) => format!("if {} == 0 {{ return Err(if {refused} {{ Stop::NotFound }} else {{ Stop::Conflict }}); }}", run("exec")),
                    (false, Some(refused)) => format!("match {} {{ None if {refused} => return Err(Stop::NotFound), row => row }}", rows("one")),
                    (true, None) => format!("if {} == 0 {{ return Err(Stop::{}); }}", run("exec"), if asks.is_some() && !t.can_clash() { "NotFound" } else { "Conflict" }),
                    (false, None) if t.can_clash() => rows("one"),
                    (false, None) => format!("{}.ok_or(Stop::{})?", rows("one"), if asks.is_some() { "NotFound" } else { "Conflict" }),
                },
                "count" => run("count"),
                _ if total && away.is_some() => format!("{cx}.one(&Q{id}, &[{refs}], |a, r| rt::far::<{}>(a, r, 0, \"a total\")).await?.ok_or(Stop::Conflict)?", rust(&result)),
                _ if total => format!("{{ let rows = {}; let (a, r) = (cx.arena, &rows[0]); {} }}", run("rows"), value(&result, 0)),
                _ if password || tokens => run("count"),
                _ => run("exec"),
            }
        };
        let code = self.each_role(&mut ps, s, &mut call);
        let ty = match op {
            "all" | "group" => list(result),
            "one" => opt(result),
            "insert" if t.can_clash() => opt(row),
            "insert" => row,
            _ if total => result,
            _ => Ty::Int,
        };
        let lets: String = ps.all.iter().enumerate().map(|(i, p)| format!("let p{} = {p}; ", i + 1)).collect();
        if let Some((skip, most)) = reach {
            return (ty, format!("{{ let skip: i64 = {skip}; {lets}if skip <= {most} {{ {code} }} else {{ &[] }} }}"));
        }
        (ty, format!("{{ {lets}{code} }}"))
    }
    /// The Rust for a query that is another one for some accounts, like those of the
    /// staff, who may see everything. Each way to be one of them is looked at once.
    fn each_role(&mut self, ps: &mut Params<'p>, s: Span, call: &mut dyn FnMut(&mut Self, &mut Params<'p>) -> String) -> String {
        let tables = ps.tables;
        let plain = call(self, ps);
        if ps.tables > MOST_ASKED {
            self.err("OP301", format!("To know who may do this, the database would look at more than {MOST_ASKED} rows of other tables."), s).help =
                Some("Let the lines in the tables go by fewer steps, or by fewer other tables.".into());
        }
        if ps.roles.len() > MOST_ROLES {
            self.err("OP301", format!("Who may do this depends on more than {MOST_ROLES} things about an account."), s).help =
                Some("Let the lines that say `by User where ...` have fewer conditions that differ, like one column with a role.".into());
            return plain;
        }
        self.with_role(ps, 0, tables, plain, call)
    }
    /// `code` is the Rust for whoever is none of these from `i` on.
    fn with_role(&mut self, ps: &mut Params<'p>, i: usize, tables: usize, code: String, call: &mut dyn FnMut(&mut Self, &mut Params<'p>) -> String) -> String {
        if i == ps.roles.len() {
            return code;
        }
        let no = self.with_role(ps, i + 1, tables, code, call);
        (ps.roles[i].is, ps.tables) = (true, tables);
        let yes = call(self, ps);
        let yes = self.with_role(ps, i + 1, tables, yes, call);
        ps.roles[i].is = false;
        if yes == no { no } else { format!("if {} {{ {yes} }} else {{ {no} }}", ps.roles[i].test) }
    }
}
