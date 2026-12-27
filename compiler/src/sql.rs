//! Database queries. SQL text is assembled here from names the compiler has
//! checked. Every value becomes a numbered parameter.

use crate::check::rights::At;
use crate::check::{also, bare, common, fixed, from_json, limit, list, maybe, opt, plain, result, rust, show, table_name, written, Gen};
use crate::parse;
use crate::syntax::*;
use std::collections::HashSet;
use std::fmt::Write;

/// The type of a column, written the way Postgres does.
fn pg(t: &Ty) -> String {
    match t {
        Ty::Int | Ty::Id(_) | Ty::File => "bigint".into(),
        Ty::Float => "double precision".into(),
        Ty::Decimal(n) => format!("numeric({DIGITS},{n})"),
        Ty::Bool => "boolean".into(),
        Ty::Time => "timestamp with time zone".into(),
        Ty::Date => "date".into(),
        Ty::TimeOfDay => "time without time zone".into(),
        Ty::Opt(t) => pg(t),
        t if is_json(t) => "jsonb".into(),
        Ty::List(t) => pg(t) + "[]",
        _ => "text".into(),
    }
}
/// Most digits a Decimal can have, before and after the point together.
const DIGITS: u32 = 38;

/// The type of a parameter. A Decimal keeps the decimals that it has.
pub fn cast(t: &Ty) -> String {
    match bare(t) {
        Ty::Decimal(_) => "numeric".into(),
        Ty::List(t) if matches!(**t, Ty::Decimal(_)) => "numeric[]".into(),
        t => pg(t),
    }
}

/// Follows the second of two columns that are compared. Each can sort text in
/// its own way, and then Postgres does not know which one to use.
fn order(t: &Ty) -> &'static str {
    if pg(t).starts_with("text") { " COLLATE \"C\"" } else { "" }
}

/// Whether a column keeps this as JSON.
pub fn is_json(t: &Ty) -> bool {
    match bare(t) {
        Ty::Row(_) => true,
        Ty::List(t) => is_json(t),
        _ => false,
    }
}

/// Rust that reads column `i` of a row.
fn value(t: &Ty, i: usize) -> String {
    format!("rt::col::<{}>(a, r, {i})", rust(t))
}
pub fn read(c: &Column, i: usize) -> String {
    if !is_json(&c.ty) {
        return value(&c.ty, i);
    }
    let all = format!("rt::col_json(a, r, {i}, {})", from_json(&c.ty, &c.limits));
    if let Ty::Opt(_) = c.ty { all } else { all + ".unwrap()" }
}

/// Turns a value into something the driver can send.
fn bind(t: &Ty, c: &str) -> String {
    match t {
        t if !is_json(t) => format!("rt::bind::<{}>(cx, {c})", rust(t)),
        Ty::Opt(t) => format!("rt::save_opt::<{}>(cx, {c})", rust(t)),
        t => format!("rt::save::<{}>(cx, {c})", rust(t)),
    }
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
            [Part::Lit(s)] => Some(parse::small(s).collect::<String>()).filter(|s| parse::email(s)).map(|s| format!("'{}'", s.replace('\'', "''")))?,
            _ => return None,
        },
        (E::Call(f, args), Ty::Date | Ty::TimeOfDay | Ty::Zone | Ty::Language) => match &f.k {
            E::Name(n) => fixed(n, args).ok().filter(|f| f.ty == *t)?.sql,
            _ => return None,
        },
        (E::Field(b, v, _), Ty::Enum(n)) => match &b.k {
            E::Name(m) if m == n && p.has_choice(n, v) => format!("'{v}'"),
            _ => return None,
        },
        _ => return None,
    })
}

/// The names of an enum's choices, as SQL.
fn choices(p: &Program, name: &str) -> String {
    let all: Vec<_> = p.choices(name).unwrap_or_default().iter().map(|v| format!("'{}'", v.0)).collect();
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

/// What the database checks for a column, also when others write to it.
/// `None` if that is too much, `Some(None)` if there is nothing.
pub fn check(p: &Program, c: &Column) -> Option<Option<String>> {
    let (base, q) = (bare(&c.ty), format!("\"{}\"", c.name));
    let (min, max) = (c.limits.min.iter(), c.limits.max.iter());
    if is_json(base) {
        let (mut path, mut names) = (String::new(), vec![]);
        shape(p, base, "@", "$", &mut path, &mut names)?;
        min.for_each(|n| _ = write!(path, " && @.size() >= {n}"));
        max.for_each(|n| _ = write!(path, " && @.size() <= {n}"));
        let empty = if let Ty::Opt(_) = c.ty { format!("{q} IS NULL OR ") } else { String::new() };
        let names: String = names.iter().map(|(zones, at)| format!(" AND {}(jsonb_path_query_array({q}, 'lax {at}'))", parse::known(*zones).0)).collect();
        return Some(Some(format!("{empty}({q} @? 'strict $ ? ({path})') IS TRUE{names}")));
    }
    let size = match base {
        Ty::Text => format!("char_length({q})"),
        Ty::List(_) => format!("cardinality({q})"),
        _ => q.clone(),
    };
    let mut checks: Vec<String> = min.map(|n| format!("{size} >= {n}")).chain(max.map(|n| format!("{size} <= {n}"))).collect();
    checks.extend(unusual(base).iter().map(|test| format!("{test} {q}")));
    match base {
        Ty::Enum(n) => checks.push(format!("{q} IN ({})", choices(p, n))),
        Ty::Zone | Ty::Language => checks.push(format!("{}({q})", parse::known(*base == Ty::Zone).0)),
        Ty::List(t) => {
            checks.push(format!("array_position({q}, NULL) IS NULL"));
            checks.extend(unusual(t).iter().map(|test| format!("{test} ALL({q})")));
            match &**t {
                Ty::Enum(n) => checks.push(format!("{q} <@ ARRAY[{}]::text[]", choices(p, n))),
                Ty::Zone | Ty::Language => checks.push(format!("{}({q})", parse::known(**t == Ty::Zone).0)),
                Ty::Int | Ty::Float | Ty::Decimal(_) => {
                    checks.extend(c.items.min.iter().map(|n| format!("{n} <= ALL({q})")));
                    checks.extend(c.items.max.iter().map(|n| format!("{n} >= ALL({q})")));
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
/// can read. `at` is the value it is about. Every part is true or false, never
/// unknown, because the kind of a value is tested before what is in it. `names`
/// gets the places of time zones and languages, which are looked up apart from
/// this, and `whole` is where `at` is in all of the column.
///
/// No method follows parentheses, as in `(@ * 100).floor()`. Postgres leaves them
/// out when it writes the rule into a backup, which then cannot be read again.
fn shape(p: &Program, t: &Ty, at: &str, whole: &str, out: &mut String, names: &mut Vec<(bool, String)>) -> Option<()> {
    if out.len() > MAX_SHAPE {
        return None;
    }
    let kind = match t {
        Ty::Row(_) => "object",
        Ty::List(_) => "array",
        Ty::Int | Ty::Float | Ty::Time => "number",
        Ty::Bool => "boolean",
        Ty::Decimal(n) => {
            // Our own are text, but others may have written a number.
            let (unit, part) = (format!("1{}", "0".repeat(*n as usize)), if *n > 0 { format!("([.][0-9]{{1,{n}}})?") } else { String::new() });
            let number = format!("{at}.type() == \"number\" && {at} * {unit} % 1 == 0 && {at}.abs() < 1{}", "0".repeat((DIGITS - n) as usize));
            _ = write!(out, "({number} || {at}.type() == \"string\" && {at} like_regex \"^-?[0-9]{{1,{}}}{part}$\")", DIGITS - n);
            return Some(());
        }
        _ => "string",
    };
    _ = write!(out, "{at}.type() == \"{kind}\"");
    match t {
        Ty::Row(n) => {
            let mut others = String::new();
            for c in p.tables.iter().filter(|t| t.name == *n).flat_map(|t| &t.cols) {
                let field = format!("{at}.\"{}\"", c.name);
                let missing = format!("({field}.type() == \"\") is unknown");
                match &c.ty {
                    Ty::Opt(_) => _ = write!(out, " && ({missing} || {field}.type() == \"null\" || "),
                    _ => _ = write!(out, " && !({missing}) && ("),
                }
                shape(p, bare(&c.ty), &field, &format!("{whole}.\"{}\"", c.name), out, names)?;
                out.push(')');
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
            _ = write!(out, " && !(exists({at}.*{deep}) && exists({at}.keyvalue(){others}.value{deep}))");
        }
        Ty::List(t) => {
            _ = write!(out, " && !exists({at}[*] ? (!(");
            shape(p, t, "@", &format!("{whole}[*]"), out, names)?;
            out.push_str(")))");
        }
        Ty::Int => _ = write!(out, " && {at}.floor() == {at} && {at} >= {} && {at} <= {}", i64::MIN, i64::MAX),
        // The years 1 to 9999, in microseconds.
        Ty::Time => _ = write!(out, " && {at} * 1000000 % 1 == 0 && {at} >= -62135596800 && {at} < 253402300800"),
        Ty::Float => _ = write!(out, " && {at}.abs() <= {:e}", f64::MAX),
        Ty::Date => _ = write!(out, " && {at} like_regex \"^[0-9]{{4}}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$\" && !({at} starts with \"0000\") && exists({at} ? (@.datetime().type() == \"date\"))"),
        Ty::TimeOfDay => _ = write!(out, " && {at} like_regex \"^([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9]([.][0-9]{{1,6}})?)?$\""),
        Ty::Zone | Ty::Language => names.push((*t == Ty::Zone, whole.into())),
        Ty::Enum(n) => {
            let all: Vec<_> = p.choices(n).unwrap_or_default().iter().map(|v| format!("{at} == \"{}\"", v.0)).collect();
            _ = write!(out, " && ({})", all.join(" || "));
        }
        _ => {}
    }
    Some(())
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

pub fn schema(p: &Program) -> String {
    let mut out = String::new();
    // The tables that the program adds rows to.
    let mut added = HashSet::new();
    for s in p.routes.iter().flat_map(|r| &r.body).chain(p.funcs.iter().flat_map(|f| &f.body)) {
        crate::walk::stmt(s, &mut |e| if let E::Db(op, q) = &e.k {
            if op == "insert" {
                added.insert(q.table.as_str());
            }
        });
    }
    for t in p.tables.iter().filter(|t| t.stored) {
        _ = writeln!(out, "Table {{ name: {:?}, columns: &[", table_name(&t.name));
        for c in &t.cols {
            let base = bare(&c.ty);
            let refs = match base {
                Ty::Id(n) => format!("Some(({:?}, {}))", table_name(n), c.cascade),
                Ty::File => "Some((\"op_file\", false))".into(),
                _ => "None".into(),
            };
            let def = c.default.as_ref().and_then(|e| default(p, base, e));
            let email = *base == Ty::Email || matches!(base, Ty::List(t) if **t == Ty::Email);
            _ = writeln!(out, "Column {{ name: {:?}, sql: {:?}, email: {email}, null: {}, unique: {}, default: {def:?}, check: {:?}, refs: {refs} }},",
                c.name, pg(&c.ty), matches!(c.ty, Ty::Opt(_)), c.unique, check(p, c).flatten());
        }
        let lists: HashSet<&str> = t.cols.iter().filter(|c| matches!(c.ty, Ty::List(_))).map(|c| c.name.as_str()).collect();
        let indexes: Vec<_> = t.indexes.iter().map(|i| format!("{}({})", if i.iter().any(|c| lists.contains(c.0.as_str())) { "USING gin " } else { "" }, sorted(i))).collect();
        let uniques: Vec<_> = t.uniques.iter().map(sorted).collect();
        _ = writeln!(out, "], indexes: &{indexes:?}, uniques: &{uniques:?}, inserts: {} }},", added.contains(t.name.as_str()));
    }
    out
}

/// Columns as SQL, for an index or ORDER BY.
fn sorted(cols: &Index) -> String {
    let cols: Vec<_> = cols.iter().map(|(n, _, desc)| format!("\"{n}\"{}", if *desc { " DESC" } else { "" })).collect();
    cols.join(", ")
}

/// Most rows one query may load.
const MAX_LIMIT: i64 = 10_000;
/// Most rows that it may pass over. The database reads all of those too.
const MAX_OFFSET: i64 = 100_000;
/// How to get further than that.
const FURTHER: &str = "To go through all of a long list, start where the last page ended: `where .id < last order .id desc limit 50`.";

/// Parameters collected while a query is built, and how many tables have a name
/// of their own in it.
#[derive(Default)]
pub struct Params(Vec<String>, usize);
impl Params {
    /// Adds a value, and gives the SQL that stands for it.
    pub fn add(&mut self, t: &Ty, code: &str) -> String {
        self.0.push(bind(t, code));
        format!("${}::{}", self.0.len(), cast(t))
    }
    /// The SQL for a value that the query has already.
    pub fn find(&self, t: &Ty, code: &str) -> Option<String> {
        let code = bind(t, code);
        self.0.iter().position(|p| *p == code).map(|n| format!("${}::{}", n + 1, cast(t)))
    }
    /// Adds a value, unless it has that.
    pub fn again(&mut self, t: &Ty, code: &str) -> String {
        self.find(t, code).unwrap_or_else(|| self.add(t, code))
    }
    /// A name for a table in the query, that no table of a program can have.
    pub fn alias(&mut self) -> String {
        self.1 += 1;
        format!("op_{}", self.1)
    }
    /// How many of those there are.
    pub fn tables(&self) -> usize {
        self.1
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
        E::Bin(Op::In, a, b) if it(a) && matches!(b.k, E::Col(_)) => Some((&**b, true)),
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
        if n == "id" {
            return Ty::Id(t.name.clone());
        }
        match self.col(t, n) {
            Some(c) => c.ty.clone(),
            None => {
                let mut known = self.others(t.cols.iter().map(|c| &c.name));
                known.push("id".into());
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
    fn sql(&mut self, t: &'p Table, e: &'p Expr, want: Option<&Ty>, ps: &mut Params, not: bool) -> (Ty, String) {
        if !self.has_col(e) {
            return self.param(e, want, ps);
        }
        match &e.k {
            E::Name(n) => match self.turns.iter().find(|t| t.0 == n) {
                Some((_, ty, code)) => (ty.clone(), code.clone()),
                None => (Ty::Err, String::new()),
            },
            E::Holds(all, c) => (Ty::Bool, self.for_each(t, *all, c, ps, not, e.s)),
            E::Col(n) => (self.column(t, n, e.s), self.place.as_ref().map_or_else(|| format!("\"{n}\""), |p| p.col(n))),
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
                let (x, y) = (self.truth(t, a, ps, not), self.truth(t, b, ps, not));
                (Ty::Bool, format!("({x} {} {y})", if *op == Op::And { "AND" } else { "OR" }))
            }
            E::Bin(op, a, b) => self.compare(t, *op, a, b, ps, not, e.s),
            E::Call(f, args) if matches!(&f.k, E::Field(_, m, _) if ["date", "date_in", "round", "has_any", "has_all"].contains(&m.as_str())) => {
                let E::Field(x, m, _) = &f.k else { unreachable!() };
                self.computed(t, x, m, args, ps, e.s)
            }
            _ => {
                let changes = matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(_, m, _) if m == "concat" || m == "without"));
                let w = self.turns.iter().find(|t| has(e, false, &|n| n == t.0)).map(|t| t.0);
                self.err("OP401", "This cannot run inside a query.", e.s).help = Some(match w {
                    _ if changes => "In `set`, a list can change itself, with values from outside of the query: `.tags = .tags.concat([tag])` or `.tags = .tags.without(tag)`.".into(),
                    Some(w) => format!("Make a list of these before the query, like `let ready = [{w}.trim() for {w} in list]`, and go through that."),
                    None => "Compare a column with a value, like `.title == name`.".into(),
                });
                (Ty::Err, String::new())
            }
        }
    }
    /// `all(.title contains w for w in words)`: the database goes through the list
    /// for each row, or finds the rows with an index where that can be.
    fn for_each(&mut self, t: &'p Table, all: bool, c: &'p Comp, ps: &mut Params, not: bool, s: Span) -> String {
        let ([l], [(w, ws)]) = (&c.turns[..], &c.turns[0].names[..]) else {
            self.err("OP401", "In a query, this goes through one list.", s).help = Some("Make that list before the query, with a name of its own.".into());
            return String::new();
        };
        let parts = if all { vec![&c.value] } else { crate::walk::row(Op::Or, &c.value) };
        let listed = |x: &Expr| matches!(&x.k, E::Col(n) if t.cols.iter().any(|c| c.name == *n && matches!(c.ty, Ty::List(_))));
        let parts: Option<Vec<_>> = parts.into_iter().map(|e| at_once(e, w).filter(|(x, many)| c.cond.is_none() && if *many { listed(x) } else { !all && self.has_col(x) })).collect();
        if let Some(parts) = parts {
            // The names are checked as in any other loop.
            self.scoped(|g| _ = g.declare(w, *ws, Ty::Err, false));
            let mut is = vec![];
            for (x, many) in parts {
                is.push(if many {
                    self.computed(t, x, if all { "has_all" } else { "has_any" }, std::slice::from_ref(&l.over), ps, s).1
                } else {
                    self.compare(t, Op::In, x, &l.over, ps, not, s).1
                });
            }
            return format!("({})", is.join(" OR "));
        }
        let (list, code) = if self.has_col(&l.over) { self.sql(t, &l.over, None, ps, false) } else { self.param(&l.over, None, ps) };
        let of = match list {
            Ty::Err => Ty::Err,
            Ty::List(of) if plain(&of) || *of == Ty::Time => *of,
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
            g.turns.push((w, of, format!("{name}.\"V\"")));
            let cond = c.cond.as_ref().map_or(String::new(), |e| g.truth(t, e, ps, false) + " AND ");
            let is = g.truth(t, &c.value, ps, false);
            g.turns.pop();
            let from = format!("EXISTS (SELECT FROM unnest({code}) AS {name}(\"V\") WHERE {cond}{is}");
            if all { format!("(NOT {from} IS NOT TRUE))") } else { format!("({from}))") }
        })
    }
    /// `.nick ?? .name`: the second one where the first is empty.
    fn instead(&mut self, t: &'p Table, a: &'p Expr, b: &'p Expr, ps: &mut Params) -> (Ty, String) {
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
        let order = if self.has_col(a) && self.has_col(b) { order(of) } else { "" };
        (if let Ty::Opt(_) = tb { opt(both) } else { both }, format!("COALESCE({x}, {y}{order})"))
    }
    /// The methods that the database can run.
    fn computed(&mut self, t: &'p Table, x: &'p Expr, m: &str, args: &'p [Expr], ps: &mut Params, s: Span) -> (Ty, String) {
        let (ty, c) = self.sql(t, x, None, ps, false);
        let (to, code) = match (m, bare(&ty), args) {
            (_, Ty::Err, _) => return (Ty::Err, c),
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
                let (other, l) = self.sql(t, l, Some(&ty), ps, false);
                if !also(&other, &ty) && other != Ty::Err {
                    self.err("OP105", format!("Expected {}, found {}.", show(&ty), show(&other)), s);
                }
                let order = if self.has_col(&args[0]) { order(&ty) } else { "" };
                (Ty::Bool, format!("({c} {} {l}{order})", if m == "has_any" { "&&" } else { "@>" }))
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
    fn member(&mut self, t: &'p Table, a: &'p Expr, b: &'p Expr, ps: &mut Params, s: Span) -> (Ty, String) {
        let (list, y) = self.sql(t, b, None, ps, false);
        let item = match &list {
            Ty::Err => Ty::Err,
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
            x + order(&item)
        } else {
            self.param(a, Some(&item), ps).1
        };
        (Ty::Bool, format!("({y} @> ARRAY[{x}])"))
    }
    pub fn truth(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params, not: bool) -> String {
        let (ty, c) = self.sql(t, e, Some(&Ty::Bool), ps, not);
        if !matches!(ty, Ty::Bool | Ty::Err) {
            self.err("OP105", format!("Expected Bool, found {}.", show(&ty)), e.s);
        }
        c
    }

    #[allow(clippy::too_many_arguments)]
    fn compare(&mut self, t: &'p Table, op: Op, a: &'p Expr, b: &'p Expr, ps: &mut Params, not: bool, s: Span) -> (Ty, String) {
        let (in_a, in_b) = (self.has_col(a), self.has_col(b));
        if op == Op::In && in_b {
            return self.member(t, a, b, ps, s);
        }
        let sorts = matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge);
        // What an Email contains, or comes before, is any text.
        let beside = |t: &Ty| if *t == Ty::Email && (sorts || op == Op::Contains) { Ty::Text } else { t.clone() };
        // Work out the type from whichever side is a column.
        let (ta, x, tb, y);
        // Either side can be a comparison itself, and then it has to be true or
        // false: `.tag == "x"` is false when there is no tag.
        if in_a {
            (ta, x) = self.sql(t, a, None, ps, true);
            let base = bare(&ta).clone();
            if matches!(b.k, E::None) && matches!(op, Op::Eq | Op::Ne) {
                if !matches!(ta, Ty::Opt(_) | Ty::Err) {
                    self.err("OP105", "This column is never `none`.", s);
                }
                return (Ty::Bool, format!("({x} IS {}NULL)", if op == Op::Ne { "NOT " } else { "" }));
            }
            (tb, y) = match op {
                _ if in_b => self.sql(t, b, None, ps, true),
                _ if base == Ty::Err => self.param(b, None, ps),
                Op::In => self.param(b, Some(&list(base.clone())), ps),
                // A value that may be `none` has to match an empty column.
                Op::Eq | Op::Ne if matches!(ta, Ty::Opt(_)) && self.is_optional(b) => self.param(b, Some(&ta), ps),
                _ => self.value(b, &beside(&base), op, ps),
            };
            if in_b {
                let bb = bare(&tb);
                let ok = also(bb, &base) || also(&base, bb) || matches!((bb, &base), (Ty::Decimal(_), Ty::Decimal(_))) || result(op, &base, bb).is_some();
                if !ok && base != Ty::Err && *bb != Ty::Err {
                    self.err("OP105", format!("Cannot combine {} with {}.", show(&ta), show(&tb)), s);
                }
            }
        } else {
            (tb, y) = self.sql(t, b, None, ps, true);
            // Parameters are numbered, so building the right side first is fine.
            (ta, x) = match bare(&tb).clone() {
                Ty::Err => self.param(a, None, ps),
                base => self.value(a, &beside(&base), op, ps),
            };
        }
        let base = bare(&ta);
        if *base == Ty::Password {
            self.err("OP302", "Secrets cannot be compared.", s).help = Some("Use `auth.login(email, password)`.".into());
        }
        let nullable = matches!(ta, Ty::Opt(_)) || matches!(tb, Ty::Opt(_));
        // Plain `=` can use an index, so keep it unless both sides can be empty.
        let word = match op {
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
                let c = format!("({x} = ANY({y}))");
                return (Ty::Bool, if not && nullable { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Contains => {
                if !matches!(base, Ty::Text | Ty::Email | Ty::Err) {
                    self.err("OP105", "`contains` searches in text.", s);
                }
                // Not in the order of the column, which only knows the letters a to z.
                let c = format!("(position(lower({y} COLLATE \"default\") in lower({x} COLLATE \"default\")) > 0)");
                return (Ty::Bool, if not && nullable { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem => {
                let o = match op {
                    Op::Add => "+",
                    Op::Sub => "-",
                    Op::Mul => "*",
                    Op::Rem => "%",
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
        let order = if in_a && in_b { order(base) } else { "" };
        let mut c = format!("({x} {word} {y}{order})");
        if word == "IS NOT DISTINCT FROM" && !not {
            // That cannot use an index. Where unknown is as good as false, this
            // says the same and can.
            c = format!("(({x} = {y}{order}) OR ({x} IS NULL AND {y} IS NULL))");
        }
        let coalesce = not && nullable && word != "IS NOT DISTINCT FROM" && op != Op::Ne;
        (Ty::Bool, if coalesce { format!("COALESCE({c}, false)") } else { c })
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
    fn total(&mut self, t: &'p Table, f: &str, e: &'p Expr, ps: &mut Params, rows: bool) -> (Ty, String) {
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
            "sum" if number => (base.clone(), format!("coalesce(sum({c}), 0)::{}", pg(base))),
            "avg" if number => (maybe(Ty::Float), format!("avg({c})::double precision")),
            "min" | "max" if number || matches!(base, Ty::Time | Ty::Date | Ty::TimeOfDay | Ty::Text | Ty::Email) => (maybe(base.clone()), format!("{f}({c})")),
            _ => {
                let code = if *base == Ty::Password { "OP302" } else { "OP105" };
                self.err(code, format!("`{f}` does not work on {}.", show(&ty)), e.s);
                (Ty::Err, c)
            }
        }
    }

    /// The columns of `db.group`, in the order the type declares them, and
    /// which of them are what the rows are grouped by.
    fn group(&mut self, t: &'p Table, q: &'p Query, ps: &mut Params, s: Span) -> Option<(&'p Table, Vec<String>, Vec<String>)> {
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
        let is_total = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(f.k, E::Name(_)));
        let keyed = q.fields.iter().any(|f| !is_total(&f.2));
        let (mut cols, mut keys) = (vec![], vec![]);
        for c in &to.cols {
            let base = bare(&c.ty);
            // What a column never holds, and what is too much for one total.
            if matches!(base, Ty::List(_) | Ty::Map(..) | Ty::Row(_) | Ty::Url | Ty::Html | Ty::Xml | Ty::Reply | Ty::Secret | Ty::Password | Ty::Upload | Ty::Image | Ty::HttpAnswer) {
                self.err("OP105", format!("`db.group` cannot fill `{}`, which is {}.", c.name, show(&c.ty)), *ns);
                continue;
            }
            let Some((_, fs, e)) = q.fields.iter().find(|f| f.0 == c.name) else {
                if !matches!(c.ty, Ty::Opt(_)) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
                cols.push(format!("NULL::{}", pg(&c.ty)));
                continue;
            };
            let (ty, code) = match &e.k {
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
                E::Col(_) | E::Call(..) if has_col(e) => {
                    keys.push((cols.len() + 1).to_string());
                    self.sql(t, e, None, ps, false)
                }
                _ => {
                    self.err("OP401", "This cannot be grouped by.", e.s).help =
                        Some("Use a column like `.status`, a day like `.created.date_in(zone)`, or a total like `count()`.".into());
                    (Ty::Err, String::new())
                }
            };
            if !takes(&c.ty, &ty) {
                let d = self.err("OP105", format!("`{}` is {}, this is {}.", c.name, show(&c.ty), show(&ty)), *fs);
                if ty == opt(c.ty.clone()) {
                    d.help = Some(format!("It is `none` when there is nothing to work with. Declare `{}: {}`.", c.name, show(&ty)));
                }
            }
            cols.push(code);
        }
        self.grouped.insert(name.clone());
        Some((to, cols, keys))
    }

    /// `.tags.concat([x])` and `.tags.without(x)`, as the new value of `.tags`.
    /// The database changes the list that it has at that moment, so nothing gets
    /// lost that others add at the same time. `None` if it is something else.
    fn changed(&mut self, c: &'p Column, e: &'p Expr, ps: &mut Params) -> Option<String> {
        let (E::Call(f, args), Ty::List(item)) = (&e.k, &c.ty) else { return None };
        let (E::Field(on, m, _), [x]) = (&f.k, &args[..]) else { return None };
        if !(m == "concat" || m == "without") || has_col(x) {
            return None;
        }
        let old = match &on.k {
            E::Col(n) if *n == c.name => format!("\"{n}\""),
            _ => self.changed(c, on, ps)?,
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
        ps.0.push(format!("rt::save::<{}>(cx, {v})", rust(item)));
        let [x, v] = ["x".into(), format!("${}::jsonb", ps.0.len())].map(|x| format!("jsonb_strip_nulls({})", plainly(self.p, item, &x, 0)));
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

    pub fn db(&mut self, op: &str, q: &'p Query, s: Span) -> (Ty, String) {
        let bad = (Ty::Err, String::new());
        let unused = std::mem::take(&mut self.unused);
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
        need(!insert && !group && q.set.is_none() && !q.fields.is_empty(), "takes no values in braces", self);
        need(!all && !one && q.lock.is_some(), "has no `lock`", self);
        if let Some(s) = q.lock {
            // Others have to wait, which a page that anyone can link to must not cause.
            self.use_effect("db.write", s);
        }
        need(!group && q.into.is_some(), "has no `into`", self);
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
        let grouped = group && q.fields.iter().any(|f| !matches!(&f.2.k, E::Call(f, _) if matches!(f.k, E::Name(_))));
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
        let asks = self.asked(op, t, q, s);
        self.searches(op, t, q, s);
        let mut ps = Params::default();
        let name = format!("\"{}\"", table_name(&t.name));
        let cols: String = std::iter::once("id".to_string()).chain(t.cols.iter().map(|c| format!("\"{}\"", c.name))).collect::<Vec<_>>().join(", ");
        let row = Ty::Row(t.name.clone());
        if (!q.fields.is_empty() && !group) || insert {
            self.known_fields(t, &q.fields);
        }
        let mut sets = vec![];
        for (n, fs, e) in q.fields.iter().filter(|_| !group) {
            let Some(c) = self.col(t, n) else { continue };
            let changed = if update { self.changed(c, e, &mut ps) } else { None };
            let v = if let Some(v) = changed {
                v
            } else if update && has_col(e) {
                // Who may do this can depend on it, inside a query on another table.
                self.place = asks.as_ref().map(|_| At::table(t));
                let (ty, v) = self.sql(t, e, Some(&c.ty), &mut ps, true);
                self.place = None;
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
                v
            } else if *bare(&c.ty) == Ty::File {
                let v = self.saved(e, &c.ty);
                ps.add(&c.ty, &v)
            } else {
                let v = self.want(e, &c.ty);
                // A value that is too long gets a clear message instead of a database error.
                ps.add(&c.ty, &within(n, &c.ty, limit(&c.ty, &c.limits, &c.items, "v"), v))
            };
            sets.push((n, v));
        }
        let mut parts: Vec<(&String, String)> = vec![];
        for (i, p) in q.paths.iter().enumerate().filter(|_| update) {
            let (column, at) = &p.names[0];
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
            ps.0.push(format!("rt::save::<{}>(cx, {})", rust(&f.ty), within(column, &f.ty, limit, v)));
            let path: Vec<_> = p.names[1..].iter().map(|n| format!("\"{}\"", n.0)).collect();
            let old = parts.iter().position(|p| p.0 == column);
            let now = old.map_or(format!("\"{column}\""), |n| parts.remove(n).1);
            parts.push((column, format!("jsonb_set({now}, '{{{}}}', ${}::jsonb)", path.join(","), ps.0.len())));
        }
        sets.extend(parts);
        let mut sql;
        // What has to be true for whoever asks.
        let mut may = None;
        let (mut result, mut by) = (Ty::Err, String::new());
        let mut sort_by = t;
        if group {
            let Some((to, cols, keys)) = self.group(t, q, &mut ps, s) else { return bad };
            // Named, so that ORDER BY can use them.
            let cols: Vec<_> = cols.iter().zip(&to.cols).map(|(c, to)| format!("{c} AS \"{}\"", to.name)).collect();
            sql = format!("SELECT {} FROM {name}", cols.join(", "));
            if !keys.is_empty() {
                by = format!(" GROUP BY {}", keys.join(", "));
            }
            (result, sort_by) = (Ty::Row(to.name.clone()), to);
        } else if total {
            let c;
            (result, c) = self.total(t, op, q.of.as_ref().unwrap(), &mut ps, false);
            sql = format!("SELECT {c} FROM {name}");
        } else if insert {
            for c in &t.cols {
                let optional = c.default.is_some() || matches!(c.ty, Ty::Opt(_));
                if !optional && !q.fields.iter().any(|f| f.0 == c.name) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
            }
            // The database may still have a default from an older program.
            let rest = t.cols.iter().filter(|c| !q.fields.iter().any(|f| f.0 == c.name));
            sets.extend(rest.filter_map(|c| Some((&c.name, default(self.p, bare(&c.ty), c.default.as_ref()?)?))));
            may = asks.as_ref().and_then(|a| self.right(t, q, s, a, &sets, &mut ps).test());
            if let (Some(_), [], Some(c)) = (&may, &sets[..], t.cols.first()) {
                sets.push((&c.name, format!("NULL::{}", cast(&c.ty))));
            }
            let names: Vec<_> = sets.iter().map(|s| format!("\"{}\"", s.0)).collect();
            let values = sets.iter().map(|s| s.1.clone()).collect::<Vec<_>>().join(", ");
            sql = match &may {
                Some(may) => format!("INSERT INTO {name} ({}) SELECT {values} WHERE {may}", names.join(", ")),
                None if names.is_empty() => format!("INSERT INTO {name} DEFAULT VALUES"),
                None => format!("INSERT INTO {name} ({}) VALUES ({values})", names.join(", ")),
            };
            if t.can_clash() {
                sql.push_str(" ON CONFLICT DO NOTHING");
            }
            if !unused {
                _ = write!(sql, " RETURNING {cols}");
            }
        } else if update {
            let all: Vec<_> = sets.iter().map(|(n, v)| format!("\"{n}\" = {v}")).collect();
            sql = format!("UPDATE {name} SET {}", all.join(", "));
        } else if delete {
            sql = format!("DELETE FROM {name}");
        } else {
            sql = format!("SELECT {} FROM {name}", if count { "count(*)" } else { &cols });
        }
        // A calculation that goes wrong would say something about a row that whoever
        // asks may not see. So it waits until the database knows that they may.
        let (late, first): (Vec<&Expr>, Vec<&Expr>) = match &q.filter {
            Some(f) if calculates(f) => crate::walk::row(Op::And, f).into_iter().partition(|e| calculates(e)),
            f => (vec![], f.iter().collect()),
        };
        let [late, mut tests] = [late, first].map(|l| l.into_iter().map(|e| self.truth(t, e, &mut ps, false)).collect::<Vec<_>>());
        let test = asks.as_ref().filter(|_| !insert).and_then(|a| self.right(t, q, s, a, &sets, &mut ps).test());
        // Without `for`, a query on such a table says itself that the rows are theirs.
        let theirs = test.is_some() || asks.is_none() && q.any_owner.is_none() && (self.guarded(t) || t.name == "User");
        tests.extend(test);
        if !late.is_empty() {
            let late = late.join(" AND ");
            tests.push(if theirs { format!("CASE WHEN {} THEN {late} ELSE false END", tests.join(" AND ")) } else { late });
        }
        if !tests.is_empty() {
            _ = write!(sql, " WHERE {}", tests.join(" AND "));
        }
        sql.push_str(&by);
        for (n, s, _) in &q.order {
            if group && n == "id" && !sort_by.cols.iter().any(|c| c.name == "id") {
                self.err("OP401", format!("{} has no field `id`.", sort_by.name), *s);
            } else {
                let ty = self.column(sort_by, n, *s);
                self.sortable(&ty, *s);
            }
        }
        if !q.order.is_empty() {
            _ = write!(sql, " ORDER BY {}", sorted(&q.order));
        }
        if one {
            sql.push_str(" LIMIT 1");
        }
        // Written in place, so that Postgres knows it when it makes a plan.
        if let Some(E::Int(n)) = q.limit.as_ref().map(|e| &e.k) {
            _ = write!(sql, " LIMIT {}", n.min(&MAX_LIMIT));
        } else if let Some(e) = &q.limit {
            let v = self.param(e, Some(&Ty::Int), &mut ps).1;
            _ = write!(sql, " LIMIT least(greatest({v}, 0), {MAX_LIMIT})");
        }
        // Too far is after the end of the list, and the database is not asked.
        let mut reach = None;
        if let Some(E::Int(n)) = q.offset.as_ref().map(|e| &e.k) {
            _ = write!(sql, " OFFSET {n}");
        } else if let Some(e) = &q.offset {
            let skip = self.want(e, &Ty::Int);
            _ = write!(sql, " OFFSET greatest({}, 0)", ps.add(&Ty::Int, if q.reach.is_some() { "skip" } else { &skip }));
            reach = q.reach.as_ref().map(|r| (skip, &r.0));
        }
        if q.lock.is_some() {
            // Not `FOR UPDATE`. That also waits for everyone who has just added a
            // row that points at this one, and they would wait for each other.
            sql.push_str(" FOR NO KEY UPDATE");
        }
        // A new password signs that person out everywhere. Tokens went to the old
        // address, or were for the old password.
        let sets = |ty: Ty| update && t.name == "User" && t.cols.iter().any(|c| *bare(&c.ty) == ty && q.fields.iter().any(|f| f.0 == c.name));
        let password = sets(Ty::Password);
        let tokens = self.tokens && (password || sets(Ty::Email));
        if password || tokens {
            let gone = |from: &str| format!(", {from}s AS (DELETE FROM {from} WHERE user_id IN (SELECT id FROM changed))");
            let gone = [(password, "op_session"), (tokens, "op_token")].map(|(yes, from)| if yes { gone(from) } else { String::new() }).concat();
            sql = format!("WITH changed AS ({sql} RETURNING id){gone} SELECT count(*) FROM changed");
        }
        let mut used: Vec<usize> = (1..=ps.0.len()).collect();
        if asks.is_some() {
            // A right can turn out not to need a value.
            (sql, used) = on_its_own(&sql);
        }
        let id = self.query(sql);
        let lets: String = ps.0.iter().enumerate().map(|(i, p)| format!("let p{} = {p}; ", i + 1)).collect();
        let refs: Vec<_> = used.iter().map(|n| format!("&p{n}")).collect();
        let run = |f: &str| format!("cx.{f}(&Q{id}, &[{}]).await?", refs.join(", "));
        // Nothing was added, because they may not, or because there is one like it.
        let refused = may.filter(|_| t.can_clash()).map(|may| {
            let (test, used) = on_its_own(&may);
            let id = self.query(format!("SELECT count(*) WHERE {test}"));
            let refs: Vec<_> = used.iter().map(|n| format!("&p{n}")).collect();
            format!("cx.count(&Q{id}, &[{}]).await? == 0", refs.join(", "))
        });
        let asked = insert && asks.is_some();
        let (ty, call) = match op {
            "all" => (list(row), run(&format!("all::<T_{}>", t.name))),
            "one" => (opt(row), run(&format!("one::<T_{}>", t.name))),
            "insert" if unused && refused.is_some() => (opt(row), format!("if {} == 0 {{ return Err(if {} {{ Stop::NotFound }} else {{ Stop::Conflict }}); }}", run("exec"), refused.unwrap())),
            "insert" if refused.is_some() => (opt(row), format!("match {} {{ None if {} => return Err(Stop::NotFound), row => row }}", run(&format!("one::<T_{}>", t.name)), refused.unwrap())),
            "insert" if asked && !t.can_clash() => match unused {
                true => (row, format!("if {} == 0 {{ return Err(Stop::NotFound); }}", run("exec"))),
                false => (row, run(&format!("one::<T_{}>", t.name)) + ".ok_or(Stop::NotFound)?"),
            },
            "insert" if unused => (if t.can_clash() { opt(row) } else { row }, format!("if {} == 0 {{ return Err(Stop::Conflict); }}", run("exec"))),
            "insert" if t.can_clash() => (opt(row), run(&format!("one::<T_{}>", t.name))),
            "insert" => (row, run(&format!("one::<T_{}>", t.name)) + ".ok_or(Stop::Conflict)?"),
            "count" => (Ty::Int, run("count")),
            "group" => (list(result.clone()), run(&format!("all::<T_{}>", sort_by.name))),
            _ if total => {
                let read = value(&result, 0);
                (result, format!("{{ let rows = {}; let (a, r) = (cx.arena, &rows[0]); {read} }}", run("rows")))
            }
            _ if password || tokens => (Ty::Int, run("count")),
            _ => (Ty::Int, run("exec")),
        };
        if let Some((skip, most)) = reach {
            return (ty, format!("{{ let skip: i64 = {skip}; {lets}if skip <= {most} {{ {call} }} else {{ &[] }} }}"));
        }
        (ty, format!("{{ {lets}{call} }}"))
    }
}
