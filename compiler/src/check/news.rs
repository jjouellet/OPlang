//! What a query looks at and what it changes, for pages that change by themselves and for
//! answers that the server keeps: which columns of a table, whether it matters that rows
//! come and go, and whether it is only about the rows with one value in one column, like
//! the messages of one room. It is read from the SQL that is ready, so nothing that ends up
//! in there can be forgotten. What this does not know is everything in that table: better
//! one page too many that asks again than one that goes on showing what is gone.
use super::bare;
use crate::syntax::*;
use std::collections::{BTreeMap, BTreeSet};

/// Stands for rows that come and go. The rest are columns, and all from the 62nd on are one.
const ROWS: u64 = 1 << 63;
/// Stands for rows that go. Whoever only looks at a row that something points to is not told
/// of new ones, but of this.
const GONE: u64 = 1 << 62;
const ALL: u64 = u64::MAX;
/// So many columns of a table can say which rows a query is about.
pub(super) const KEYS: usize = 4;
/// In `keys`: the number of the row that this adds, which it gives back first.
const GIVEN: u8 = u8::MAX;

#[derive(Clone, Debug, PartialEq)]
struct Read {
    table: usize,
    cols: u64,
    /// The column, and which value of the query it has to have.
    key: Vec<(String, u8)>,
}
#[derive(Clone, Debug, PartialEq)]
struct Write {
    table: usize,
    cols: u64,
    /// The same for all rows that it changes, before and after that.
    keys: BTreeMap<String, u8>,
}
#[derive(Default)]
pub(super) struct News {
    reads: Vec<Read>,
    writes: Vec<Write>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok<'s> {
    /// `"title"`
    Name(&'s str),
    /// A word, a number or a sign.
    Word(&'s str),
    /// `$1`
    Value(u8),
    Text,
}
use Tok::*;
/// The parts of a query, and how many parentheses are open around each.
fn split(sql: &str) -> Vec<(Tok<'_>, usize)> {
    let (mut out, mut deep, mut rest) = (vec![], 0, sql);
    loop {
        rest = rest.trim_start();
        let Some(c) = rest.chars().next() else { return out };
        // Both kinds of quotes write one inside of them twice. That gives two parts in a
        // row, which no name and no table has.
        let quoted = |q: char| rest[1..].find(q).map_or(rest.len(), |n| n + 2);
        let end = match c {
            '"' | '\'' => quoted(c),
            '$' => 1 + rest[1..].find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len() - 1),
            c if c.is_ascii_alphanumeric() || c == '_' => rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len()),
            ':' if rest.starts_with("::") => 2,
            c => c.len_utf8(),
        };
        let word = &rest[..end];
        let tok = match c {
            '"' => Name(word[1..].trim_end_matches('"')),
            '\'' => Text,
            // One that has a larger number is not known here, and so stands for anything.
            '$' => word[1..].parse().ok().filter(|n| *n < GIVEN).map_or(Word("$"), Value),
            _ => Word(word),
        };
        if tok == Word(")") {
            deep = usize::saturating_sub(deep, 1);
        }
        out.push((tok, deep));
        if tok == Word("(") {
            deep += 1;
        }
        rest = &rest[end..];
    }
}

type Part<'a, 's> = &'a [(Tok<'s>, usize)];
/// Without the parentheses around all of it.
fn bare_part<'a, 's>(mut part: Part<'a, 's>) -> Part<'a, 's> {
    while let [(Word("("), d), inside @ .., (Word(")"), e)] = part {
        if d != e || inside.iter().any(|t| t.1 <= *d) {
            break;
        }
        part = inside;
    }
    part
}
/// What stands between these words, outside of parentheses.
fn between<'a, 's>(part: Part<'a, 's>, word: &str) -> Vec<Part<'a, 's>> {
    let deep = part.first().map_or(0, |t| t.1);
    part.split(|t| t.1 == deep && t.0 == Word(word)).collect()
}
/// All that has to be true for a row, each on its own.
fn conditions<'a, 's>(part: Part<'a, 's>, out: &mut Vec<Part<'a, 's>>) {
    let part = bare_part(part);
    let deep = part.first().map_or(0, |t| t.1);
    if part.iter().any(|t| t.1 == deep && matches!(t.0, Word("OR" | "CASE" | "NOT" | "BETWEEN"))) {
        return;
    }
    match &between(part, "AND")[..] {
        [one] => out.push(one),
        all => all.iter().for_each(|p| conditions(p, out)),
    }
}
/// A table where a query names it.
struct Place<'s> {
    at: usize,
    table: usize,
    /// What stands before its columns, if it has a name of its own there.
    alias: Option<&'s str>,
    /// `JOIN ... ON`
    joined: bool,
}

/// `all` are the tables that matter.
pub(super) fn of(sql: &str, all: &[&Table]) -> News {
    let toks = split(sql);
    let tok = |i: usize| toks.get(i).map_or(Word(""), |t| t.0);
    let before = |i: usize, n: usize| if i >= n { tok(i - n) } else { Word("") };
    let mut news = News::default();
    // The names of tables of others can have a schema in front.
    let mut whole: BTreeSet<usize> = (0..all.len()).filter(|n| all[*n].theirs && sql.contains(&all[*n].sql())).collect();
    let named = |name: &str| (0..all.len()).find(|n| !all[*n].theirs && all[*n].called() == name);
    let mut places: Vec<Place> = vec![];
    for i in 0..toks.len() {
        let (Name(name), Word(lead)) = (tok(i), before(i, 1)) else { continue };
        if !["FROM", "JOIN", "UPDATE", "INTO"].contains(&lead) {
            continue;
        }
        let Some(table) = named(name) else { continue };
        let alias = match tok(i + 1) {
            Word(w) if w == "u" || w.starts_with("op_") => Some(w),
            _ => None,
        };
        places.push(Place { at: i, table, alias, joined: lead == "JOIN" });
    }
    let column = |t: usize, name: &str| all[t].cols.iter().position(|c| c.called() == name).map(|n| 1 << n.min(61));
    // The name of a table where none is expected is all of that table, unless it is a column.
    for i in 0..toks.len() {
        let Name(name) = tok(i) else { continue };
        let Some(table) = named(name) else { continue };
        let known = places.iter().any(|p| p.at == i) || tok(i + 1) == Word(".") || before(i, 1) == Word(".") || before(i, 1) == Word("OF");
        if !known && !places.iter().any(|p| column(p.table, name).is_some()) {
            whole.insert(table);
        }
    }
    // Every column that can be one of this place, wherever that is.
    let used = |p: &Place| {
        let mut cols = 0;
        for i in 0..toks.len() {
            let ours = match (before(i, 2), before(i, 1)) {
                (Word(a), Word(".")) => p.alias == Some(a),
                (Name(a), Word(".")) => p.alias.is_none() && a == all[p.table].called(),
                _ => true,
            };
            match tok(i) {
                Name(n) if ours => cols |= column(p.table, n).unwrap_or(0),
                // All columns at once, unless this counts rows or multiplies.
                Word("*") if ours && matches!(before(i, 1), Word("." | "SELECT" | "," | "RETURNING")) => return ALL,
                Word(a) if p.alias == Some(a) && i != p.at + 1 && tok(i + 1) != Word(".") => return ALL,
                _ => {}
            }
        }
        cols
    };
    // What follows this word there, up to what ends that.
    let after = |p: &Place, word: &str| {
        let deep = toks[p.at].1;
        let end = (p.at..toks.len()).find(|i| toks[*i].1 < deep).unwrap_or(toks.len());
        let from = (p.at..end).find(|i| toks[*i] == (Word(word), deep))? + 1;
        let ends = ["WHERE", "ORDER", "GROUP", "LIMIT", "OFFSET", "FOR", "RETURNING", "JOIN", "LEFT", "ON", "UNION", "HAVING"];
        let to = (from..end).find(|i| toks[*i].1 == deep && matches!(tok(*i), Word(w) if ends.contains(&w))).unwrap_or(end);
        Some(&toks[from..to])
    };
    // A number or a text that rows are found by, and that is compared as it is.
    let finds = |t: usize, name: &str| {
        if name == "id" {
            return Some("bigint");
        }
        let col = all[t].cols.iter().find(|c| c.called() == name)?;
        match bare(&col.ty) {
            Ty::Id(_) => Some("bigint"),
            Ty::Text if col.unique || all[t].uniques.iter().chain(&all[t].indexes).any(|i| i.first().is_some_and(|f| f.0 == col.name)) => Some("text"),
            _ => None,
        }
    };
    let keys = |p: &Place| {
        let mut found: Vec<(String, u8)> = vec![];
        let mut linked = false;
        let mut all_of = vec![];
        if let Some(part) = after(p, if p.joined { "ON" } else { "WHERE" }) {
            conditions(part, &mut all_of);
        }
        for part in all_of {
            let part: Vec<Tok> = bare_part(part).iter().map(|t| t.0).collect();
            let rest = match (&part[..], p.alias) {
                ([Word(a), Word("."), rest @ ..], Some(b)) if *a == b => rest,
                ([Name(a), Word("."), rest @ ..], None) if *a == all[p.table].called() => rest,
                (rest, None) => rest,
                _ => continue,
            };
            let name = match rest.first() {
                Some(Word("id") | Name("id")) => "id",
                Some(Name(n)) => n,
                _ => continue,
            };
            match rest.get(1..) {
                Some([Word("="), Value(n), Word("::"), Word(ty)]) if finds(p.table, name) == Some(*ty) => {
                    if !found.iter().any(|f| f.0 == name) {
                        found.push((name.into(), *n));
                    }
                }
                // The row that a column of another one points to is there for as long as that
                // one is. So a new row changes nothing for it.
                Some([Word("="), _, Word("."), Name(c)]) if name == "id" => linked |= all.iter().any(|t| !t.theirs && t.cols.iter().any(|x| x.called() == *c && *bare(&x.ty) == Ty::Id(all[p.table].name.clone())))
                    && !all.iter().any(|t| t.cols.iter().any(|x| x.called() == *c && *bare(&x.ty) != Ty::Id(all[p.table].name.clone()))),
                Some([Word("="), Word("s"), Word("."), Word("user_id")]) if name == "id" => linked = true,
                _ => {}
            }
        }
        (found, linked)
    };
    for p in &places {
        let (key, linked) = keys(p);
        let read = Read { table: p.table, cols: used(p) | GONE | if linked { 0 } else { ROWS }, key };
        if !news.reads.contains(&read) {
            news.reads.push(read);
        }
    }

    // ---- what it changes ----
    for p in &places {
        let lead = (before(p.at, 2), before(p.at, 1));
        let mut write = Write { table: p.table, cols: ALL, keys: BTreeMap::new() };
        match lead {
            (_, Word("UPDATE")) => {
                (write.keys, write.cols) = (keys(p).0.into_iter().collect(), 0);
                let set = after(p, "SET").unwrap_or_default();
                for part in between(set, ",") {
                    match part {
                        [(Name(n), _), (Word("="), _), ..] if column(p.table, n).is_some() => {
                            write.cols |= column(p.table, n).unwrap_or(0);
                            // Nobody knows what was in there before.
                            write.keys.remove(*n);
                        }
                        _ => (write.cols, write.keys) = (ALL, BTreeMap::new()),
                    }
                }
            }
            (Word("DELETE"), Word("FROM")) => write.keys = keys(p).0.into_iter().collect(),
            (_, Word("INTO")) => {
                write.cols = ROWS;
                // One that is there already can be anywhere.
                if sql.contains("ON CONFLICT") && !sql.contains("ON CONFLICT DO NOTHING") {
                    write.cols = ALL;
                } else if let Some(row) = added(&toks[p.at + 1..]) {
                    for (name, value) in row {
                        match value {
                            [(Value(n), _), (Word("::"), _), (Word(ty), _)] if finds(p.table, name) == Some(*ty) => _ = write.keys.insert(name.into(), *n),
                            _ => {}
                        }
                    }
                }
                if (p.at..toks.len()).any(|i| tok(i) == Word("RETURNING") && toks[i].1 == 0 && tok(i + 1) == Word("id") && matches!(tok(i + 2), Word("" | ","))) {
                    write.keys.insert("id".into(), GIVEN);
                }
            }
            _ => continue,
        }
        news.writes.push(write);
    }
    // A look that does not know what any of this means finds the same tables.
    let says = |t: usize, word: &str| sql.contains(&format!("{word}{}", all[t].sql()));
    for t in 0..all.len() {
        let changes = ["INSERT INTO ", "UPDATE ", "DELETE FROM "].iter().filter(|w| says(t, w)).count();
        if whole.contains(&t) || changes > news.writes.iter().filter(|w| w.table == t).count() {
            news.writes.retain(|w| w.table != t);
            if changes > 0 {
                news.writes.push(Write { table: t, cols: ALL, keys: BTreeMap::new() });
            }
        }
    }
    for t in whole {
        news.reads.retain(|r| r.table != t);
        news.reads.push(Read { table: t, cols: ALL, key: vec![] });
    }
    // Rows that belong to one that is deleted go too. In tables of other programs,
    // only the database knows whether they do.
    let mut gone: Vec<usize> = (0..all.len()).filter(|n| says(*n, "DELETE FROM ")).collect();
    let mut with = BTreeSet::new();
    while let Some(n) = gone.pop() {
        let points = |t: &Table| t.cols.iter().any(|c| (c.cascade || t.theirs) && *bare(&c.ty) == Ty::Id(all[n].name.clone()));
        gone.extend((0..all.len()).filter(|i| points(all[*i])).filter(|i| with.insert(*i)));
    }
    for t in with {
        news.writes.retain(|w| w.table != t);
        news.writes.push(Write { table: t, cols: ALL, keys: BTreeMap::new() });
    }
    news
}
/// The columns of a row that is added, each with its value.
fn added<'a, 's>(toks: Part<'a, 's>) -> Option<Vec<(&'s str, Part<'a, 's>)>> {
    let close = |from: usize| (from..toks.len()).find(|i| toks[*i].0 == Word(")") && toks[*i].1 == toks[from].1);
    let (Word("("), _) = toks.first()? else { return None };
    let end = close(0)?;
    let names = between(&toks[1..end], ",");
    let values = match toks.get(end + 1)?.0 {
        Word("VALUES") => {
            let to = close(end + 2)?;
            // More than one row.
            if toks.get(to + 1).is_some_and(|t| t.0 == Word(",")) {
                return None;
            }
            &toks[end + 3..to]
        }
        Word("SELECT") => {
            let deep = toks[end + 1].1;
            let to = (end + 2..toks.len()).find(|i| toks[*i].1 == deep && matches!(toks[*i].0, Word("WHERE" | "FROM" | "ON" | "RETURNING"))).unwrap_or(toks.len());
            &toks[end + 2..to]
        }
        _ => return None,
    };
    let values = between(values, ",");
    if values.len() != names.len() {
        return None;
    }
    names.iter().zip(values).map(|(n, v)| if let [(Name(n), _)] = n { Some((*n, v)) } else { None }).collect()
}

impl News {
    /// As Rust. `keys` are the columns of each table that can say which rows.
    pub fn rust(&self, keys: &[Vec<String>]) -> String {
        let reads: Vec<String> = self.reads.iter().map(|r| {
            let place = |k: &(String, u8)| Some((keys[r.table].iter().position(|n| *n == k.0)?, k.1));
            let key = r.key.iter().filter_map(place).min().map_or("None".into(), |(n, v)| format!("Some(({n}, {v}))"));
            format!("Read {{ table: {}, cols: {:#x}, key: {key} }}", r.table, r.cols)
        }).collect();
        let writes: Vec<String> = self.writes.iter().map(|w| {
            let keys: Vec<String> = (0..KEYS).map(|n| keys[w.table].get(n).and_then(|k| w.keys.get(k)).map_or("0".into(), u8::to_string)).collect();
            format!("Write {{ table: {}, cols: {:#x}, keys: Keys({}) }}", w.table, w.cols, keys.join(", "))
        }).collect();
        format!("reads: &[{}], writes: &[{}]", reads.join(", "), writes.join(", "))
    }
}
/// For each table, by which columns queries look for rows. The ones that most of them use
/// come first, after the number of a row, because that says the most.
pub(super) fn keys(all: &[&News], tables: usize) -> Vec<Vec<String>> {
    let mut found: Vec<BTreeMap<&str, usize>> = vec![BTreeMap::new(); tables];
    for r in all.iter().flat_map(|n| &n.reads) {
        for (name, _) in &r.key {
            *found[r.table].entry(name).or_default() += 1;
        }
    }
    found.into_iter().map(|cols| {
        let mut cols: Vec<_> = cols.into_iter().map(|(n, times)| (n != "id", usize::MAX - times, n)).collect();
        cols.sort_unstable();
        cols.into_iter().take(KEYS).map(|c| c.2.into()).collect()
    }).collect()
}
