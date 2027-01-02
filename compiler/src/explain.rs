//! `oplang explain`: what a program can do, in plain English. And `oplang changes`:
//! what it can do now that another version could not, and the other way around.
use crate::check::steps::in_records;
use crate::check::{bare, env_name, people, show, Picks, Public};
use crate::syntax::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{Display, Write};

/// Around a place, like ` (shop.opl:12)`, and what else can be different while a
/// program still does the same.
const ASIDE: char = '\u{1}';
fn aside(text: impl Display) -> String {
    format!("{ASIDE} ({text}){ASIDE}")
}
/// Without that.
fn plain(text: &str) -> String {
    text.split(ASIDE).step_by(2).collect()
}

/// What a program can do, in parts that can be compared with those of another version.
pub struct Said {
    parts: Vec<Section>,
    /// All that it is made of, like `function price`: where that is, and its code.
    code: Vec<(String, String, String)>,
}
struct Section {
    title: &'static str,
    /// What is there if there is nothing else. Without this, it is left out then.
    empty: Option<&'static str>,
    /// Most entries that are shown.
    most: usize,
    entries: Vec<Entry>,
}
/// One thing that a program has or does.
#[derive(Clone)]
struct Entry {
    /// What it is, which another version calls the same.
    name: String,
    /// What else is on that line.
    rest: String,
    lines: Vec<String>,
}
impl Said {
    fn part(&mut self, title: &'static str, empty: Option<&'static str>) {
        self.parts.push(Section { title, empty, most: usize::MAX, entries: vec![] });
    }
    fn entry(&mut self, name: impl Into<String>, rest: impl Into<String>) {
        self.parts.last_mut().unwrap().entries.push(Entry { name: name.into(), rest: rest.into(), lines: vec![] });
    }
    fn line(&mut self, line: impl Into<String>) {
        self.parts.last_mut().unwrap().entries.last_mut().unwrap().lines.push(line.into());
    }
}
impl Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut out = String::new();
        for p in self.parts.iter().filter(|p| p.empty.is_some() || !p.entries.is_empty()) {
            _ = writeln!(out, "{}{}", if out.is_empty() { "" } else { "\n" }, p.title);
            for e in p.entries.iter().take(p.most) {
                _ = writeln!(out, "  {}{}", e.name, e.rest);
                e.lines.iter().for_each(|l| _ = writeln!(out, "    {l}"));
            }
            match p.empty {
                Some(empty) if p.entries.is_empty() && !empty.is_empty() => _ = writeln!(out, "  {empty}"),
                _ if p.entries.len() > p.most => _ = writeln!(out, "  and {} more", p.entries.len() - p.most),
                _ => {}
            }
        }
        f.write_str(&out.replace(ASIDE, ""))
    }
}

/// The entries of a part, each name once.
fn together(p: &Section) -> Vec<Entry> {
    let (mut all, mut known): (Vec<Entry>, HashMap<String, usize>) = (vec![], HashMap::new());
    for e in &p.entries {
        let mut e = e.clone();
        // Only its place. Then that goes with the line, because there can be several.
        if let (true, Some(first)) = (plain(&e.rest).is_empty(), e.lines.first_mut()) {
            first.insert_str(first.find('\n').unwrap_or(first.len()), &std::mem::take(&mut e.rest));
        }
        match known.get(&e.name) {
            Some(at) => all[*at].lines.extend(e.lines),
            None => {
                known.insert(e.name.clone(), all.len());
                all.push(e);
            }
        }
    }
    all
}
/// The `who` of `who:   anyone`. An entry has one line with that.
fn label(line: &str) -> Option<&str> {
    let (label, _) = line.split_once(':')?;
    label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_').then_some(label)
}
/// What is different in the lines of an entry.
fn lines(old: &[String], new: &[String]) -> String {
    let (mut out, mut more) = (String::new(), vec![]);
    let mut gone: Vec<String> = old.iter().map(|l| plain(l)).collect();
    for l in new {
        match gone.iter().position(|o| *o == plain(l)) {
            Some(i) => _ = gone.remove(i),
            None => more.push(l),
        }
    }
    for l in more {
        let was = label(l).and_then(|n| gone.iter().position(|o| label(o) == Some(n))).map(|i| gone.remove(i));
        _ = match was {
            Some(o) => writeln!(out, "    {l}\n      was: {}", o.split_once(':').map_or("", |o| o.1).trim_start()),
            None => writeln!(out, "    new: {l}"),
        };
    }
    gone.iter().for_each(|o| _ = writeln!(out, "    gone: {o}"));
    out
}
/// What `new` can do that `old` could not, and the other way around.
pub fn changes(old: &Said, new: &Said) -> String {
    let (mut out, mut told) = (String::new(), HashSet::new());
    // Both have the same parts.
    for (o, n) in old.parts.iter().zip(&new.parts) {
        let (was, now, mut said) = (together(o), together(n), String::new());
        for e in &now {
            match was.iter().find(|o| o.name == e.name) {
                None => {
                    _ = writeln!(said, "  new: {}{}", e.name, e.rest);
                    e.lines.iter().for_each(|l| _ = writeln!(said, "    {l}"));
                }
                Some(o) => {
                    let (lines, same) = (lines(&o.lines, &e.lines), plain(&o.rest) == plain(&e.rest));
                    if lines.is_empty() && same {
                        continue;
                    }
                    _ = writeln!(said, "  changed: {}{}", e.name, e.rest);
                    if !same {
                        _ = writeln!(said, "    was: {}{}", o.name, plain(&o.rest));
                    }
                    said += &lines;
                }
            }
            told.insert(e.name.clone());
        }
        for o in was.into_iter().filter(|o| !now.iter().any(|e| e.name == o.name)) {
            _ = writeln!(said, "  gone: {}{}", o.name, plain(&o.rest));
            told.insert(o.name);
        }
        if !said.is_empty() {
            _ = writeln!(out, "{}{}\n{said}", if out.is_empty() { "" } else { "\n" }, n.title);
            out.pop();
        }
    }
    let nothing = out.is_empty();
    // Whoever reads this has to know where else to look.
    let mut rest = String::new();
    let had: HashMap<&str, &str> = old.code.iter().map(|c| (c.0.as_str(), c.2.as_str())).collect();
    let has: HashSet<&str> = new.code.iter().map(|c| c.0.as_str()).collect();
    // `table Note` is `Note` in the parts above, and settings are there one by one.
    let known = |n: &str| told.contains(n) || match n.split_once(' ') {
        Some(("table" | "type" | "service" | "program" | "guest" | "job", n)) => told.contains(n),
        _ => n == "settings" && told.iter().any(|t| t.starts_with("APP_")),
    };
    for (name, place, code) in &new.code {
        match had.get(name.as_str()) {
            Some(had) if had == code => {}
            // What is said above does not have to be all that is different in there.
            Some(_) => _ = writeln!(rest, "  changed: {name}{place}{}", if known(name) { ", see also above" } else { "" }),
            None if known(name) => {}
            None => _ = writeln!(rest, "  new: {name}{place}"),
        }
    }
    old.code.iter().filter(|c| !has.contains(c.0.as_str()) && !known(&c.0)).for_each(|c| _ = writeln!(rest, "  gone: {}", c.0));
    match (nothing, rest.is_empty()) {
        (true, true) => return "Nothing is different.\n".into(),
        (true, false) => out += "Nothing that `explain` says is different, only code.\n\n",
        (false, false) => out.push('\n'),
        (false, true) => {}
    }
    if !rest.is_empty() {
        _ = write!(out, "OTHER CODE\n{rest}");
    }
    out.replace(ASIDE, "")
}
/// Everything that a program is made of, by its first words.
fn code_of(p: &Program, src: &str, files: &[Public], place: &dyn Fn(usize) -> String) -> Vec<(String, String, String)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut all: Vec<_> = p.items.iter().map(|s| {
        let code = one_line(src, &p.comments, *s);
        let (kind, rest) = code.split_once(' ').unwrap_or((&code, ""));
        // Up to the end of the first text, or of the first name.
        let text = || rest.match_indices('"').nth(1).map_or(rest, |(at, _)| &rest[..=at]);
        let word = |t: &str| t.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("").to_string();
        let name = match kind {
            "route" => text().replace('"', ""),
            "table" | "type" | "enum" | "service" | "program" | "database" | "guest" | "job" => format!("{kind} {}", word(rest)),
            "fn" => format!("function {}", word(rest)),
            "test" => format!("test {}", text()),
            "drop" => format!("drop {rest}"),
            kind => word(kind),
        };
        // Nothing says that a name is there once, like for `style`.
        let n = seen.entry(name.clone()).or_default();
        *n += 1;
        (if *n > 1 { format!("{name} {n}") } else { name }, aside(place(s.0)), code)
    }).collect();
    all.extend(files.iter().map(|f| (format!("file {}", f.path), String::new(), f.version.clone())));
    all
}

pub fn effect(e: &str) -> &str {
    match e {
        "auth" => "handles passwords or sessions",
        "secrets" => "uses secret keys",
        "clock" => "reads the time",
        "random" => "makes random tokens",
        "log" => "writes to the log",
        "request" => "reads what the browser says",
        "cookies" => "sets cookies",
        "http.read" => "asks other services",
        "http.write" => "sends to other services",
        "programs" => "starts or stops programs of the server",
        e => e,
    }
}

/// A name that can be any text. In quotes if it could pass for something else,
/// and with the number of each letter that can look like one from a to z.
fn name(n: &str) -> String {
    let plain = !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_-.[]".contains(c));
    if plain { n.into() } else { format!("\"{}\"", n.escape_default()) }
}
/// The same, always in quotes.
fn quoted(n: &str) -> String {
    format!("\"{}\"", n.escape_default())
}
/// What a field holds, with its limits.
fn field(c: &Column, stored: bool, code: &dyn Fn(&Expr) -> String) -> String {
    let mut all = notes(c);
    all.extend(c.default.as_ref().map(|e| format!("{} unless given", code(e))));
    all.extend(c.other.as_ref().map(|o| match stored {
        true => format!("called {} in the database", quoted(&o.0)),
        false => format!("sent as {}", if name(&o.0) == o.0 { format!("`{}`", o.0) } else { name(&o.0) }),
    }));
    format!("{}: {}", c.name, all.join(", "))
}
fn notes(c: &Column) -> Vec<String> {
    let mut notes = vec![show(&c.ty)];
    for (limits, each) in [(&c.limits, ""), (&c.items, "each ")] {
        limits.min.iter().for_each(|m| notes.push(format!("{each}at least {m}")));
        limits.max.iter().for_each(|m| notes.push(format!("{each}at most {m}")));
    }
    if c.unique {
        notes.push("no duplicates".into());
    }
    if c.cascade {
        notes.push("deleted together".into());
    }
    notes
}

/// Adds the records that these fields hold, and those inside them.
fn inside<'p>(p: &'p Program, cols: &'p [Column], found: &mut Vec<&'p Table>) {
    for c in cols {
        let mut t = &c.ty;
        while let Ty::Opt(inner) | Ty::List(inner) = t {
            t = inner;
        }
        let part = p.tables.iter().find(|x| matches!(t, Ty::Row(n) if *n == x.name));
        if let Some(part) = part.filter(|x| found.iter().all(|f| f.name != x.name)) {
            found.push(part);
            inside(p, &part.cols, found);
        }
    }
}

/// What puts the first rows in a new database, as `each` calls it.
const FIRST: &str = "first_rows";
/// Every value in the program that `find` picks: what it is in, and its place.
fn each<'p>(p: &'p Program, find: &dyn Fn(&'p Expr) -> bool) -> Vec<(String, &'p Expr)> {
    let mut out = vec![];
    let bodies = p.routes.iter().map(|r| (format!("{} {}", r.method, r.path), &r.body)).chain(p.funcs.iter().map(|f| (format!("{} {}", f.kind(), f.name), &f.body)));
    for (s, _) in p.first.iter().flat_map(|f| &f.1) {
        crate::walk::stmt(s, &mut |e| if find(e) { out.push((FIRST.into(), e)) });
    }
    for (name, body) in bodies {
        for s in body {
            crate::walk::stmt(s, &mut |e| if find(e) { out.push((name.clone(), e)) });
        }
    }
    out
}

/// `a`, `a and b`, or `a, b and c`.
fn listed(all: &[String]) -> String {
    match all {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        all => all.concat(),
    }
}
/// The columns of `t` that lead to what a list is for, straight or over other rows.
fn roads<'p>(p: &'p Program, t: &'p Table, list: &str) -> Vec<&'p str> {
    let find = |n: &str| p.tables.iter().find(|t| t.stored && t.name == n);
    let to = |c: &'p Column| if let Ty::Id(to) = bare(&c.ty) { Some(to.as_str()).filter(|to| *to != "User") } else { None };
    let end = find(list).and_then(|l| l.cols.iter().find(|c| l.owner.as_ref().is_some_and(|o| o.0 == c.name))).and_then(to);
    let Some(end) = end.filter(|end| *end != t.name) else { return vec![] };
    let leads = |from: &'p str| {
        let mut seen = vec![from];
        let mut i = 0;
        while let Some(at) = seen.get(i).copied() {
            let more: Vec<&str> = find(at).into_iter().flat_map(|t| &t.cols).filter_map(to).filter(|n| !seen.contains(n)).collect();
            seen.extend(more);
            i += 1;
        }
        seen.contains(&end)
    };
    t.cols.iter().filter(|c| to(c).is_some_and(leads)).map(|c| c.name.as_str()).collect()
}

/// What the lines in a table say about others than the owner of a row, each with
/// where it is.
fn others<'p>(p: &'p Program, t: &'p Table, code: &dyn Fn(&Expr) -> String, picks: &Picks<'p>) -> Vec<(String, usize)> {
    // What a column points to, when that is no person.
    let thing = |c: &str| t.cols.iter().find(|x| x.name == c).and_then(|x| match bare(&x.ty) {
        Ty::Id(to) if to != "User" => p.tables.iter().find(|t| t.name == *to),
        _ => None,
    });
    let mut out = vec![];
    // What no two rows have the same of: a column, the key if whoever adds a row gives it, or
    // some columns together. Each with how it is called here.
    let mut alone: Vec<(Vec<&str>, String)> = t.cols.iter().filter(|c| c.unique).map(|c| (vec![&c.name[..]], format!("`{}`", c.name))).collect();
    alone.extend((t.key.kind == Kind::Text).then(|| (vec!["id"], "key `id`".to_string())));
    alone.extend(t.uniques.iter().map(|u| (u.iter().map(|c| &c.0[..]).collect(), u.iter().map(|c| format!("`{}`", c.0)).collect::<Vec<_>>().join(" with "))));
    // Nobody finds one by trying that nobody can guess.
    alone.retain(|(cols, _)| !cols.iter().any(|c| picks.is_code(t, c)));
    // With the column that says whose a row is, only rows of the same owner are in the way.
    let own = |cols: &[&str]| t.owner.as_ref().is_some_and(|o| cols.contains(&&o.0[..]));
    // What was said about them already.
    let mut found = HashSet::new();
    // Whether people get rights by being in this table.
    let list = p.tables.iter().flat_map(|o| &o.rules).any(|r| matches!(&r.by, By::Table { name, .. } if *name == t.name));
    // The columns that say who may do what, here or with what this is a list for.
    let mut decides: Vec<&str> = vec![];
    for (o, r) in p.tables.iter().flat_map(|o| o.rules.iter().map(move |r| (o, r))) {
        let about = match &r.by {
            By::Table { name, .. } => *name == t.name,
            By::Account(_) => t.name == "User",
            _ => o.name == t.name,
        };
        if let (true, By::Table { person: c, .. } | By::Column(c, _)) = (about, &r.by) {
            decides.push(c);
        }
        // A row goes by the list for what one of its columns leads to.
        if let (true, By::Table { name, .. }) = (o.name == t.name, &r.by) {
            decides.extend(roads(p, t, name));
        }
        if let (true, Some(e)) = (about, &r.when) {
            crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { decides.push(c) });
        }
    }
    for r in &t.rules {
        let does = |all: &[May]| {
            let [cols, reads] = [&r.cols, &r.reads].map(|all| listed(&all.iter().map(|c| format!("`{}`", c.0)).collect::<Vec<_>>()));
            listed(&all.iter().map(|m| match m {
                May::Read if r.reads.is_empty() => "read it".into(),
                May::Read => format!("read only its {reads}"),
                May::Change => format!("change its {cols}"),
                May::Add => "add one".into(),
                May::Delete => "delete it".into(),
            }).collect::<Vec<_>>())
        };
        // By a thing, reading takes less than the rest.
        let (reads, rest): (Vec<May>, Vec<May>) = r.may.iter().partition(|m| **m == May::Read);
        let who: Vec<(String, Vec<May>)> = match &r.by {
            By::Everyone => vec![("everyone, also without an account,".into(), r.may.clone())],
            By::SignedIn => vec![("everyone with an account".into(), r.may.clone())],
            By::Table { name, person, .. } => {
                // A list belongs to what it is for, and that can be this row, or
                // what one of its columns points to.
                let of = p.tables.iter().find(|l| l.name == *name).and_then(|l| l.cols.iter().find(|c| l.owner.as_ref().is_some_and(|o| o.0 == c.name)));
                let what = match of {
                    Some(c) if *name == t.name => format!("its `{}`", c.name),
                    Some(c) if *bare(&c.ty) != Ty::Id(t.name.clone()) => match t.cols.iter().find(|x| bare(&x.ty) == bare(&c.ty)) {
                        Some(x) => format!("its `{}`", x.name),
                        None => format!("the same `{}`", c.name),
                    },
                    _ => "it".into(),
                };
                vec![(format!("whoever is in `{name}.{person}` for {what}"), r.may.clone())]
            }
            By::Account(_) => {
                let anyone = r.when.as_ref().and_then(|e| picks.anyone_gets(e)).map_or(String::new(), |by| format!(", which anyone can get with {by},"));
                vec![(format!("whoever has an account with `{}`{anyone}", r.when.as_ref().map_or(String::new(), code)), r.may.clone())]
            }
            By::Column(c, _) if t.cols.iter().any(|x| x.name == *c && *bare(&x.ty) == Ty::Text) => {
                // Nobody here knows how that one makes them.
                let made = if t.theirs { ", which the other program may fill in" } else { "" };
                vec![(format!("whoever was given its `{c}`{made}, also without an account,"), r.may.clone())]
            }
            By::Column(c, _) => match (thing(c), &r.takes) {
                (Some(_), Some(x)) => {
                    let cols = listed(&x.cols.iter().map(|c| format!("`{}`", c.0)).collect::<Vec<_>>());
                    let what = match (&x.may, x.cols.is_empty()) {
                        (May::Read, true) => format!("read all of its `{c}`"),
                        (_, true) => format!("change something in its `{c}`"),
                        (m, false) => format!("{} the {cols} of its `{c}`", m.word()),
                    };
                    vec![(format!("whoever may {what}"), r.may.clone())]
                }
                (Some(to), None) => {
                    let all = if to.rules.iter().any(|r| !r.reads.is_empty()) { "all of " } else { "" };
                    vec![(format!("whoever may read {all}its `{c}`"), reads), (format!("whoever may change its `{c}`"), rest)]
                }
                (None, _) => vec![(format!("the person in its `{c}`"), r.may.clone())],
            },
        };
        let same = |o: &Rule| match (&r.by, &o.by) {
            (By::Everyone, By::Everyone) | (By::SignedIn, By::SignedIn) => true,
            (By::Account(_), By::Account(_)) => r.when.as_ref().map(code) == o.when.as_ref().map(code),
            (By::Column(a, _), By::Column(b, _)) => a == b && r.takes.is_none() && o.takes.is_none(),
            (By::Table { name: a, person: x, .. }, By::Table { name: b, person: y, .. }) => a == b && x == y,
            _ => false,
        };
        for (who, may) in who.into_iter().filter(|w| !w.1.is_empty()) {
            let there = if matches!(r.by, By::Table { .. }) { " there" } else { "" };
            let when = r.when.as_ref().filter(|_| !matches!(r.by, By::Account(_)));
            let when = when.map_or(String::new(), |e| format!(", if `{}`{there}", code(e)));
            // That is a part of it, and not said by another line.
            let sees = may.iter().any(|m| matches!(m, May::Change | May::Delete)) && !may.contains(&May::Read);
            let all = |o: &Rule| o.may.contains(&May::Read) && o.reads.is_empty() && (o.when.is_none() || matches!(o.by, By::Account(_)));
            let parted = t.name == "User" || t.rules.iter().any(|r| !r.reads.is_empty());
            let also = sees && !parted && !t.rules.iter().any(|o| all(o) && same(o));
            let sees = if also { ", and then also read it" } else { "" };
            let joins = list && may.contains(&May::Add) && !matches!(r.by, By::Table { .. } | By::Account(_)) && !matches!(&r.by, By::Column(c, _) if thing(c).is_some());
            let so = if joins {
                ". So people can let themselves in"
            } else if may.contains(&May::Change) && r.cols.iter().any(|c| decides.contains(&c.0.as_str())) {
                ". So they can change who may do what"
            } else {
                ""
            };
            // One that is taken is refused, and that says that it is there.
            // Whoever may read something of a row may know its `id`.
            let reads = |c: &str| t.rules.iter().any(|o| o.may.contains(&May::Read) && (same(o) || matches!(o.by, By::Everyone | By::SignedIn)) && (c == "id" || o.reads.is_empty() || o.reads.iter().any(|x| x.0 == c)));
            let sets = |c: &str| may.contains(&May::Add) || may.contains(&May::Change) && r.cols.iter().any(|x| x.0 == c);
            let owner = matches!((&r.by, &t.owner), (By::Column(c, _), Some(o)) if *c == o.0);
            let taken: Vec<_> = alone.iter().filter(|(cols, _)| !also && !(owner && own(cols)) && cols.iter().any(|c| sets(c)) && !cols.iter().all(|c| reads(c))).map(|x| x.1.clone()).collect();
            found.extend(taken.iter().cloned());
            let taken = if taken.is_empty() { String::new() } else { format!(". They can find out whether a {} is taken, and may not read it", listed(&taken)) };
            out.push((format!("{who} may {}{when}{sees}{so}{taken}", does(&may)), r.s.0));
        }
    }
    // Whoever a row belongs to adds it, and is told when one of someone else is in the way.
    let open = |c: &str| t.rules.iter().any(|o| o.may.contains(&May::Read) && matches!(o.by, By::Everyone | By::SignedIn) && o.when.is_none() && (c == "id" || o.reads.is_empty() || o.reads.iter().any(|x| x.0 == c)));
    let taken: Vec<_> = alone.iter().filter(|(cols, name)| t.owner.is_some() && !own(cols) && !found.contains(name) && !cols.iter().all(|c| open(c))).map(|x| x.1.clone()).collect();
    if !taken.is_empty() {
        out.push((format!("whoever adds one of their own can find out whether a {} is taken, and may not read it", listed(&taken)), t.s.0));
    }
    if t.owner.is_none() && t.name != "User" && t.rules.iter().all(|r| !r.may.contains(&May::Add)) {
        let hangs = t.rules.iter().any(|r| match &r.by {
            By::Column(c, _) => thing(c).is_some(),
            By::Table { name, person, .. } => !p.tables.iter().any(|l| l.name == *name && l.cols.iter().any(|c| c.name != *person && matches!(&c.ty, Ty::Id(to) if *to == t.name))),
            _ => false,
        });
        out.push((if hangs || !people(t).is_empty() { "nobody may add one" } else { "every route may add one" }.into(), t.s.0));
    }
    out
}

/// How someone gets a right: every place that sets a column of an account that an `access` or
/// a line of a table asks for. `opens` says who can open each route.
fn rights<'p>(p: &'p Program, said: &mut Said, picks: &Picks<'p>, opens: &[String], code: &dyn Fn(&Expr) -> String, at: &dyn Fn(usize) -> String) {
    let Some(user) = p.tables.iter().find(|t| t.stored && t.name == "User") else { return };
    // What asks for each of them.
    let mut asked: Vec<(&Column, Vec<String>)> = user.cols.iter().map(|c| (c, vec![])).collect();
    let mut ask = |e: &'p Expr, who: Option<&str>, by: String| {
        let mut all = BTreeSet::new();
        picks.looks_at(e, who, &mut all);
        for (c, by_all) in &mut asked {
            if all.contains(c.name.as_str()) && !by_all.contains(&by) {
                by_all.push(by.clone());
            }
        }
    };
    for r in &p.routes {
        if let Some(Access::SignedIn(who, _, Some(e))) = &r.access {
            ask(e, Some(who), format!("{} {}", r.method, r.path));
        }
    }
    for t in &p.tables {
        for r in &t.rules {
            if let (By::Account(_), Some(e)) = (&r.by, &r.when) {
                ask(e, None, format!("a line in {}", t.name));
            }
        }
    }
    let saves = each(p, &|e| matches!(&e.k, E::Db(op, q) if (op == "update" || op == "insert") && q.table == "User"));
    for (c, mut by) in asked.into_iter().filter(|a| !a.1.is_empty()) {
        let more = by.len().saturating_sub(3);
        if more > 1 {
            by.truncate(3);
            by.push(format!("{more} more"));
        }
        said.entry(format!("User.{}", c.name), format!(", which {} {} for", listed(&by), if by.len() == 1 { "asks" } else { "ask" }));
        if let Some(d) = &c.default {
            said.line(format!("a new account has `{}`", code(d)));
        }
        let mut set = false;
        for (who, e) in &saves {
            let E::Db(op, q) = &e.k else { continue };
            let new = op == "insert";
            let to = q.fields.iter().find(|f| f.0 == c.name).map(|f| code(&f.2));
            let part = q.paths.iter().any(|x| x.names[0].0 == c.name);
            let Some(to) = to.map(|to| format!(" {} `{to}`", if new { "adds one with" } else { "sets" })).or(part.then(|| " changes a part of it".into())) else { continue };
            let open = if who == FIRST { ", once, in a new database".into() } else { p.routes.iter().position(|r| *who == format!("{} {}", r.method, r.path)).map_or(String::new(), |i| format!(", for {}", opens[i])) };
            said.line(format!("{who}{}{to}{open}", at(e.s.0)));
            set = true;
        }
        if user.theirs {
            said.line("the other program can set it too");
        } else if !set {
            said.line("nothing in the program sets it, so only whoever can write in the database gives it to someone");
        }
    }
}

/// Which setting `e` is.
fn key_name(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Field(b, n, _) if matches!(&b.k, E::Name(s) if s == "settings") => Some(n),
        _ => None,
    }
}
/// The settings that go into the headers of a service.
fn keys(v: &Service) -> Vec<&str> {
    v.headers.iter().flat_map(|h| keys_in(&h.2)).collect()
}
fn keys_in(e: &Expr) -> Vec<&str> {
    let mut out = vec![];
    crate::walk::expr(e, &mut |e| out.extend(key_name(e)));
    out
}
fn minutes(n: i64) -> String {
    match (n / 60, n % 60) {
        (0, 1) => "1 minute".into(),
        (0, n) => format!("{n} minutes"),
        (1, 0) => "1 hour".into(),
        (n, 0) => format!("{n} hours"),
        _ => format!("{n} minutes"),
    }
}
/// The routes, and the jobs that run by themselves, that lead to one of these functions
/// or jobs, and who can open each.
fn causes(p: &Program, to: &BTreeSet<&str>, opens: &[String]) -> Vec<(String, String)> {
    let names = |body: &[Stmt]| {
        let mut all = HashSet::new();
        body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| all.extend(crate::walk::names(e).into_iter().map(|n| n.0.to_string()))));
        all
    };
    let calls: Vec<_> = p.funcs.iter().map(|f| (f, names(&f.body))).collect();
    let mut leads: HashSet<String> = p.funcs.iter().map(|f| f.name.clone()).filter(|n| to.iter().any(|t| t.split(' ').next_back() == Some(n))).collect();
    loop {
        let more: Vec<String> = calls.iter().filter(|(f, all)| !leads.contains(&f.name) && !all.is_disjoint(&leads)).map(|(f, _)| f.name.clone()).collect();
        if more.is_empty() {
            break;
        }
        leads.extend(more);
    }
    let own = p.funcs.iter().filter(|f| leads.contains(&f.name) && f.every().is_some()).map(|f| (format!("the job {}", f.name), "nobody in particular, because it runs by itself".to_string()));
    p.routes.iter().zip(opens).filter(|(r, _)| !names(&r.body).is_disjoint(&leads)).map(|(r, who)| (format!("{} {}", r.method, r.path), who.clone())).chain(own).collect()
}

/// How long a cookie stays, if `e` says after how many days it goes.
fn days(e: Option<&Expr>, code: &dyn Fn(&Expr) -> String) -> String {
    match e.map(|e| (&e.k, e)) {
        Some((E::Int(1), _)) => "for 1 day".into(),
        Some((E::Int(n), _)) => format!("for {n} days"),
        Some((_, e)) => format!("for as many days as `{}` says, at most 400", code(e)),
        None => "for as long as the program says".into(),
    }
}
/// How long someone stays signed in. `keep` is what they chose, if they can.
fn stays(keep: Option<&Expr>, code: &dyn Fn(&Expr) -> String) -> String {
    const SHORT: &str = "until the browser closes, and at most 16 hours";
    match keep.map(|e| (&e.k, e)) {
        None | Some((E::Bool(false), _)) => SHORT.into(),
        Some((E::Bool(true), _)) => "for 30 days, also for people who did not ask for that".into(),
        Some((_, e)) => format!("{SHORT}, or for 30 days if `{}`", code(e)),
    }
}
/// Where a cookie is set, the call that does it, and how long it stays then.
type Setting<'p> = (String, &'p Expr, String);
/// Every cookie, with the places that set it.
fn cookies<'p>(p: &'p Program, code: &dyn Fn(&Expr) -> String) -> Vec<(String, Vec<Setting<'p>>)> {
    let mut all: Vec<(String, Vec<_>)> = vec![];
    for (place, e) in each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if n == "cookie" || n == "auth")))) {
        let E::Call(f, a) = &e.k else { continue };
        let E::Field(b, m, _) = &f.k else { continue };
        let ours = matches!(&b.k, E::Name(n) if n == "auth");
        let long = match (ours, m.as_str()) {
            (true, "login") => stays(a.get(2), code),
            (true, "sign_in") => stays(a.get(1), code),
            (true, "logout") | (false, "remove") => "removes it".into(),
            (false, "set") => days(a.get(2), code),
            _ => continue,
        };
        let named = match a.first().map(|e| &e.k) {
            _ if ours => "session: who is signed in".into(),
            Some(E::Str(parts)) => parts.iter().map(|p| if let Part::Lit(l) = p { l.as_str() } else { "..." }).collect(),
            _ => "...".to_string(),
        };
        let named = format!("__Host-{named}");
        let at = all.iter().position(|c| c.0 == named).unwrap_or_else(|| {
            all.push((named, vec![]));
            all.len() - 1
        });
        all[at].1.push((place, e, long));
    }
    all
}

/// Most files that are listed by name.
const SHOWN: usize = 50;

/// What a program does with the rows of each table: reads, adds, changes or deletes.
/// And with a job: starts.
type Touched<'p> = BTreeSet<(usize, &'p str)>;
const TOUCHES: [&str; 5] = ["reads", "adds", "changes", "deletes", "starts"];
/// Whether something in here changes by itself.
fn moves(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Elem { attrs, kids, .. } => ["live", "id"].iter().all(|w| attrs.iter().any(|a| a.0 == *w)) || moves(kids),
        Node::For(_, kids) => moves(kids),
        Node::If(all, no) => all.iter().any(|(_, yes)| moves(yes)) || moves(no),
        Node::Text(_) | Node::Ex(_) => false,
    })
}
type Attrs = [(String, Span, Attr)];
/// Every element that a page of the program has, by its name.
fn elements(p: &Program, f: &mut dyn FnMut(&str, &Attrs)) {
    fn look(nodes: &[Node], f: &mut dyn FnMut(&str, &Attrs)) {
        for n in nodes {
            match n {
                Node::Elem { name, attrs, kids, .. } => {
                    f(name, attrs);
                    look(kids, f);
                }
                Node::For(_, kids) => look(kids, f),
                Node::If(all, no) => all.iter().map(|a| &a.1).chain([no]).for_each(|k| look(k, f)),
                Node::Text(_) | Node::Ex(_) => {}
            }
        }
    }
    for (_, e) in each(p, &|e| matches!(&e.k, E::Html(_))) {
        if let E::Html(nodes) = &e.k {
            look(nodes, f);
        }
    }
}
/// How the value of an attribute begins, if that is written in place.
fn begins<'a>(attrs: &'a Attrs, name: &str) -> Option<&'a str> {
    match &attrs.iter().find(|a| a.0 == name)?.2 {
        Attr::Str(parts) => if let Some(Part::Lit(l)) = parts.first() { Some(l) } else { None },
        _ => None,
    }
}
/// How the address of every frame begins that a page shows.
fn frames(p: &Program, f: &mut dyn FnMut(&str)) {
    elements(p, &mut |name, attrs| if name == "iframe" {
        begins(attrs, "src").into_iter().for_each(&mut *f);
    });
}
/// The site that an address is on, if that is another one: `https://a.example`.
fn other_site(address: &str) -> Option<&str> {
    let rest = ["https://", "http://", "//"].iter().find_map(|s| address.strip_prefix(s))?;
    let host = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&address[..address.len() - rest.len() + host])
}
/// What a browser loads from other sites by itself, next to frames: pictures, videos and
/// sound in a page, and what a `style` block names. Each with the site, or nothing for an
/// address from `url.parse`, which can be on any, and with where that is written.
fn loaded(p: &Program, src: &str, f: &mut dyn FnMut(Option<&str>, String)) {
    let names = |e: &Expr, m: &str| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(on, n, _) if n == m && matches!(&on.k, E::Name(n) if n == "url")));
    let parses = !each(p, &|e| names(e, "parse")).is_empty();
    elements(p, &mut |name, attrs| {
        for (n, _, v) in attrs.iter().filter(|a| name != "iframe" && ["src", "poster", "srcset"].contains(&a.0.as_str())) {
            let place = format!("<{name} {n}>");
            match v {
                Attr::Str(parts) => {
                    // A `srcset` has more than one address, and the others only begin where one is written.
                    let all = parts.iter().take(if n == "srcset" { parts.len() } else { 1 }).filter_map(|p| if let Part::Lit(l) = p { Some(l) } else { None });
                    for site in all.flat_map(|l| l.split([',', ' ', '\n']).take(if n == "srcset" { usize::MAX } else { 1 })).filter_map(other_site) {
                        // Without a name, the rest of it comes from data.
                        f(Some(site).filter(|s| !s.ends_with('/')), place.clone());
                    }
                }
                Attr::Ex(e) if parses && !names(e, "to") => f(None, place),
                _ => {}
            }
        }
    });
    for &(from, to) in &p.styles {
        // CSS makes no difference between large and small letters here.
        for (n, _) in src[from..to].to_ascii_lowercase().match_indices("url(") {
            let inner = src[from + n + 4..to].trim_start().trim_start_matches(['"', '\'']);
            if let Some(site) = other_site(&inner[..inner.find(['"', '\'', ')', ' ', '\n']).unwrap_or(inner.len())]) {
                f(Some(site), "`url(...)` in a style".into());
            }
        }
    }
}
/// In what is touched: a job that a program tells something.
const TOLD: usize = TOUCHES.len() + 1;
/// What these statements do with rows and jobs, and the functions that they call.
fn touched<'p>(p: &'p Program, body: &'p [Stmt]) -> (Touched<'p>, BTreeSet<&'p str>) {
    /// The type of a path in a query on `t`. On its way, that gets to rows of other tables.
    fn way<'p>(p: &'p Program, t: &'p Table, e: &'p Expr, all: &mut Touched<'p>) -> Option<&'p Ty> {
        let (on, n) = match &e.k {
            E::Col(c) => return t.cols.iter().find(|x| x.name == *c).map(|c| &c.ty),
            E::Field(on, n, _) => (way(p, t, on, all)?, n),
            _ => return None,
        };
        let Ty::Id(to) = bare(on) else { return None };
        let c = p.tables.iter().find(|t| t.stored && t.name == *to).and_then(|t| Some((t, t.cols.iter().find(|c| c.name == *n)?)));
        let (t, c) = c?;
        all.insert((0, &t.name));
        Some(&c.ty)
    }
    let (mut all, mut calls) = (Touched::new(), BTreeSet::new());
    for s in body {
        crate::walk::stmt(s, &mut |e| match &e.k {
            E::Db(op, q) => {
                all.insert((match op.as_str() { "insert" => 1, "update" => 2, "delete" => 3, _ => 0 }, &q.table));
                if let Some(t) = p.tables.iter().find(|t| t.stored && t.name == q.table) {
                    crate::walk::expr(e, &mut |e| _ = way(p, t, e, &mut all));
                }
            }
            E::Html(nodes) if moves(nodes) => _ = all.insert((TOUCHES.len(), "")),
            E::Call(f, _) => if let E::Name(n) = &f.k {
                // Nobody waits for what a job does, so that is said where the job is.
                match p.funcs.iter().find(|f| f.name == *n && f.job.is_some()) {
                    Some(_) => _ = all.insert((4, n)),
                    None => _ = calls.insert(n.as_str()),
                }
            } else {
                // The program tells these something, and that is said where they are too.
                all.extend(crate::walk::names(e).into_iter().map(|n| (TOLD, n.0)));
            },
            _ => {}
        });
    }
    (all, calls)
}
/// The same for a route or a job, with all that the functions do which it gets to. And
/// whether it leads to mail, from here or from a job.
fn touches<'p>(p: &'p Program, uses: &'p Uses, body: &'p [Stmt], funcs: &HashMap<&'p str, (Touched<'p>, BTreeSet<&'p str>)>) -> (Vec<String>, Option<&'static str>) {
    let (mut all, calls) = touched(p, body);
    let sends = |u: &Uses| u.names.iter().any(|n| n.0 == "mail");
    let (mut next, mut seen): (Vec<_>, HashSet<_>) = (calls.into_iter().collect(), HashSet::new());
    while let Some(f) = next.pop() {
        if let Some((more, calls)) = funcs.get(f).filter(|_| seen.insert(f)) {
            all.extend(more);
            next.extend(calls);
        }
    }
    let mut does: Vec<String> = (0..TOUCHES.len()).filter_map(|n| {
        let of: Vec<String> = all.iter().filter(|t| t.0 == n).map(|t| t.1.to_string()).collect();
        let what = match (n, of.len()) {
            (4, 1) => "the job ",
            (4, _) => "the jobs ",
            _ => "",
        };
        (!of.is_empty()).then(|| format!("{} {what}{}", TOUCHES[n], listed(&of)))
    }).collect();
    if all.contains(&(TOUCHES.len(), "")) {
        does.push("keeps parts of the page up to date".into());
    }
    // One job can start others, also through a program.
    let job = |t: &&(usize, &'p str)| t.0 == 4 || t.0 == TOLD;
    let (mut next, mut seen): (Vec<&str>, HashSet<_>) = (all.iter().filter(job).map(|t| t.1).collect(), HashSet::new());
    let mut later = false;
    while let Some(f) = next.pop() {
        if let Some((more, calls)) = funcs.get(f).filter(|_| seen.insert(f)) {
            later |= p.funcs.iter().any(|x| x.name == f && sends(&x.uses));
            next.extend(calls.iter().copied().chain(more.iter().filter(job).map(|t| t.1)));
        }
    }
    (does, if sends(uses) { Some("sends") } else { later.then_some("leads to") })
}
/// The services that a function calls, also through others.
fn services(p: &Program, f: &Func) -> Vec<String> {
    let (mut next, mut seen, mut found) = (vec![f], HashSet::new(), BTreeSet::new());
    while let Some(f) = next.pop() {
        if !seen.insert(&f.name) {
            continue;
        }
        f.body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| {
            next.extend(crate::walk::names(e).iter().filter_map(|n| p.funcs.iter().find(|f| f.name == n.0)));
            if let E::Call(c, _) = &e.k {
                if let E::Field(on, ..) = &c.k {
                    found.extend(p.services.iter().filter(|v| matches!(&on.k, E::Name(n) if *n == v.name)).map(|v| v.name.clone()));
                }
            }
        }));
    }
    found.into_iter().collect()
}
/// What a route or a job does besides that, with what there is to say about mail. If
/// only its jobs send that, this comes first, right after their names.
fn effects(u: &Uses, mut mail: Option<String>) -> Vec<String> {
    let here = u.names.iter().any(|n| n.0 == "mail");
    let mut all: Vec<_> = mail.take_if(|_| !here).into_iter().collect();
    all.extend(u.names.iter().filter_map(|e| match e.0.as_str() {
        "mail" => mail.take(),
        "jobs" | "db.read" | "db.write" => None,
        e => Some(effect(e).into()),
    }));
    all
}

/// Whether something from the database can be in what a route answers. It cannot when
/// all of its answers are made of fixed texts and of what the visitor sent.
fn gives(p: &Program, r: &Route) -> bool {
    fn answers<'p>(body: &'p [Stmt], out: &mut Vec<&'p Expr>, named: &mut HashSet<&'p str>) {
        for s in body {
            // What goes into a cookie goes to the visitor too.
            crate::walk::stmt(s, &mut |e| if let E::Call(f, args) = &e.k {
                if matches!(&f.k, E::Field(on, m, _) if m == "set" && matches!(&on.k, E::Name(n) if n == "cookie")) {
                    out.extend(args.get(1));
                }
            });
            match s {
                Stmt::Return(_, Some(e)) => out.push(e),
                Stmt::Let { name, .. } => _ = named.insert(name),
                Stmt::If(all, no) => {
                    for (c, yes) in all {
                        if let Cond::Let(n, ..) = c {
                            named.insert(n);
                        }
                        answers(yes, out, named);
                    }
                    answers(no, out, named);
                }
                Stmt::For(l, body) => {
                    named.extend(l.names.iter().map(|n| n.0.as_str()));
                    answers(body, out, named);
                }
                _ => {}
            }
        }
    }
    fn holds(p: &Program, r: &Route, named: &HashSet<&str>, e: &Expr) -> bool {
        let mut found = false;
        crate::walk::expr_if(e, &mut |e| {
            match &e.k {
                E::Db(..) => found = true,
                E::Name(n) => {
                    let sent = matches!(n.as_str(), "form" | "query" | "body" | "settings") || r.segs.iter().any(|s| matches!(s, Seg::Param(x) if x.name == *n));
                    found |= named.contains(n.as_str()) || !sent && p.find_enum(n).is_none();
                }
                E::Call(f, args) => if let E::Name(n) = &f.k {
                    // The name of a function is no value, but it can ask the database.
                    found |= p.funcs.iter().any(|f| f.name == *n && f.uses.names.iter().any(|u| u.0.starts_with("db.")));
                    found |= args.iter().any(|a| holds(p, r, named, a));
                    return false;
                },
                _ => {}
            }
            !found
        });
        found
    }
    // A row can have a name like `body` too.
    let (mut all, mut named) = (vec![], HashSet::new());
    answers(&r.body, &mut all, &mut named);
    all.into_iter().any(|e| holds(p, r, &named, e))
}
/// Where a choice of an enum changes, and what may follow what.
fn becomes<'p>(p: &'p Program, said: &mut Said, code: &dyn Fn(&Expr) -> String, at: &dyn Fn(usize) -> String) {
    let all = each(p, &|e| matches!(&e.k, E::Db(op, _) if op == "update" || op == "insert"));
    for t in p.tables.iter().filter(|t| t.stored) {
        for c in &t.cols {
            let Some(of) = (if let Ty::Enum(n) = bare(&c.ty) { p.find_enum(n) } else { None }) else { continue };
            // Which route, whether it is a new row, and what it gets.
            let sets: Vec<_> = all.iter().filter_map(|(who, e)| match &e.k {
                E::Db(op, q) if q.table == t.name => Some((who, *e, op == "insert", &q.fields.iter().find(|f| f.0 == c.name)?.2)),
                _ => None,
            }).collect();
            if sets.iter().all(|s| s.2) {
                continue;
            }
            let free = of.free.or(c.free).is_some();
            said.entry(format!("{}.{}", t.name, c.name), match of.has_steps() {
                _ if free => ", where each can become every other one (worth a human look)",
                true => "",
                false => ", where nothing says so",
            });
            for a in of.choices.iter().filter(|_| of.has_steps() && !free) {
                let then: Vec<_> = a.then.iter().map(|b| b.0.as_str()).collect();
                said.line(format!("{}: {}", a.name, if then.is_empty() { "stays that".into() } else { format!("can become {}", then.join(" or ")) }));
            }
            if let Some(d) = &c.default {
                said.line(format!("a new one has `{}`", code(d)));
            }
            for (who, e, new, value) in sets {
                said.line(format!("{who}{} {} `{}`", at(e.s.0), if new { "adds one with" } else { "sets" }, code(value)));
            }
        }
        // Nothing looks at the choices inside of a record, and `check` has made sure that
        // each of them says so.
        let mut inside: Vec<((&str, &str), Vec<String>)> = vec![];
        for (who, e) in &all {
            let E::Db(op, q) = &e.k else { continue };
            for (within, c, s) in in_records(p, t, q).into_iter().filter(|_| op == "update" && q.table == t.name) {
                let (name, by) = ((&within.name[..], &c.name[..]), format!("{who}{} changes it", at(s.0)));
                match inside.iter_mut().find(|i| i.0 == name) {
                    Some(i) => i.1.push(by),
                    None => inside.push((name, vec![by])),
                }
            }
        }
        for ((within, c), by) in inside {
            said.entry(format!("{within}.{c} inside of {}", t.name), ", where each can become every other one (worth a human look)");
            by.into_iter().for_each(|b| said.line(b));
        }
    }
}

pub fn explain(p: &Program, src: &str, files: &[Public], place: &dyn Fn(usize) -> String) -> Said {
    let code = |e: &Expr| one_line(src, &p.comments, e.s);
    let at = |n: usize| aside(place(n));
    let mut picks = None;
    let mut said = Said { parts: vec![], code: code_of(p, src, files, place) };
    said.part("DATA", Some(""));
    for t in p.tables.iter().filter(|t| t.stored) {
        let nobody = if t.nobody.is_some() { " (belongs to nobody)" } else { "" };
        let who = t.owner.as_ref().map_or(nobody.to_string(), |(o, _)| match t.cols.iter().find(|c| c.name == *o) {
            Some(Column { ty: Ty::Id(to), .. }) if to != "User" => format!(" (each belongs to whoever has its `{o}`)"),
            _ => format!(" (each belongs to its `{o}`)"),
        });
        let called = match (&t.other, t.theirs) {
            (_, true) => {
                let of = t.place.as_ref().map_or(String::new(), |(db, _)| format!(" in the database {db}"));
                format!(", the table {}{of} that another program takes care of", quoted(&t.called()))
            }
            (Some(o), _) => format!(", called {} in the database", quoted(&o.0)),
            _ => String::new(),
        };
        said.entry(&t.name, called + &who);
        let key = match t.key.kind {
            Kind::Number if t.key.name == "id" => None,
            Kind::Number => Some("a number that the database gives"),
            Kind::Uuid => Some("one that nobody can guess"),
            Kind::Text => Some("a text that whoever adds one gives"),
            Kind::None => None,
        };
        if let Some(key) = key {
            said.line(format!("id: {key}{}", if t.key.name == "id" { String::new() } else { format!(", called {} in the database", quoted(&t.key.name)) }));
        }
        t.cols.iter().for_each(|c| said.line(field(c, true, &code)));
        for u in &t.uniques {
            let names: Vec<_> = u.iter().map(|c| c.0.as_str()).collect();
            said.line(format!("no two with the same {}", names.join(" and ")));
        }
        for (c, _) in &t.gone {
            said.line(format!("{} goes, with all that is in it, once the new version runs", quoted(c)));
        }
    }
    for (t, _) in &p.gone {
        said.entry(format!("the table {}", quoted(t)), " goes, with all that is in it, once the new version runs");
    }
    let mut parts = vec![];
    p.tables.iter().filter(|t| t.stored).for_each(|t| inside(p, &t.cols, &mut parts));
    p.routes.iter().filter_map(|r| r.input.as_ref()).for_each(|i| inside(p, &i.cols, &mut parts));
    for t in parts {
        said.entry(&t.name, " (inside a column or a request)");
        t.cols.iter().for_each(|c| said.line(field(c, false, &code)));
    }
    said.part("WHAT CAN BECOME WHAT", None);
    becomes(p, &mut said, &code, &at);
    said.part("PAGES AND ACTIONS", Some(""));
    let funcs: HashMap<_, _> = p.funcs.iter().map(|f| (f.name.as_str(), touched(p, &f.body))).collect();
    // Who can open each, in words.
    let mut opens: Vec<String> = vec![];
    for (i, r) in p.routes.iter().enumerate() {
        let who = match &r.access {
            Some(Access::SignedIn(_, _, None)) => "signed-in users".into(),
            Some(Access::SignedIn(who, s, Some(e))) => {
                let by = picks.get_or_insert_with(|| Picks::new(p)).anyone_enters(who, *s, e);
                format!("signed-in users when {}{}", code(e), by.map_or(String::new(), |by| format!(", which anyone can get with {by}")))
            }
            Some(Access::SignedBy { how, header, time, key, .. }) => {
                let way = match how.as_str() {
                    _ if *header => format!("in the header {how}{}", time.as_ref().map_or(String::new(), |t| format!(", with the time in {t}"))),
                    "stripe" => "the way Stripe does".into(),
                    "slack" => "the way Slack does".into(),
                    _ => "the way standardwebhooks.com says".into(),
                };
                format!("whoever signs it with {}, {way}", key_name(key).map_or("a key".into(), env_name))
            }
            _ => "anyone".into(),
        };
        said.entry(format!("{} {}", r.method, r.path), "");
        opens.push(who.clone());
        let often = r.limit.as_ref().map_or(String::new(), |(n, per, _)| {
            let each = if matches!(r.access, Some(Access::SignedIn(..))) { "person" } else { "visitor" };
            format!(", at most {n} times for each {each} in a {}", per.word()).replace(" 1 times", " once").replace("a hour", "an hour")
        });
        said.line(format!("who:   {who}{}{often}", if r.work.is_some() { ", after a moment of work for their computer" } else { "" }));
        let trusted = match &r.access {
            Some(Access::SignedIn(who, s, Some(e))) => picks.get_or_insert_with(|| Picks::new(p)).picked(who, *s, e),
            by => matches!(by, Some(Access::SignedBy { .. })),
        };
        let (mut does, mail) = touches(p, &r.uses, &r.body, &funcs);
        does.extend(effects(&r.uses, mail.map(|m| match &r.access {
            _ if trusted => format!("{m} any number of mails"),
            Some(Access::Public(_)) | None => format!("{m} mail (at most 10 times for each visitor in 5 minutes, and 10 to each address)"),
            _ => format!("{m} mail (at most 100 for each person in 5 minutes, and 10 to each address)"),
        })));
        said.line(format!("does:  {}", if does.is_empty() { "only shows a page".into() } else { does.join(", ") }));
        if let Some(takes) = &r.input {
            let f: Vec<_> = takes.cols.iter().map(|c| format!("{} ({})", name(c.called()), show(&c.ty))).collect();
            said.line(format!("takes: {}", f.join(", ")));
        }
        match p.answers.get(i) {
            Some(Some(Ok(of))) if of.is_empty() => said.line("kept:  for everyone who asks the same, for some seconds"),
            Some(Some(Ok(of))) => said.line(format!("kept:  for everyone who asks the same, until something in {} changes", listed(of).replacen(" and ", " or ", 1))),
            Some(Some(Err(why))) => said.line(format!("kept:  no, because {why}")),
            _ => {}
        }
        let own = picks.get_or_insert_with(|| Picks::new(p)).chosen_in(&format!("{} {}", r.method, r.path));
        own.iter().chain(p.given.get(i).into_iter().flatten()).for_each(|l| said.line(format!("note:  {l}")));
    }
    let gives: Vec<bool> = p.routes.iter().map(|r| gives(p, r)).collect();
    // `when user.name != ""` keeps nobody out.
    let all: Vec<bool> = p.routes.iter().map(|r| match &r.access {
        Some(Access::SignedIn(who, s, Some(e))) => !picks.get_or_insert_with(|| Picks::new(p)).picked(who, *s, e),
        by => matches!(by, Some(Access::SignedIn(..))),
    }).collect();
    for (title, open) in [("ANYONE CAN SEE (without an account, worth a human look)", true), ("EVERY ACCOUNT CAN SEE (of tables that do not say whose their rows are, worth a human look)", false)] {
        said.part(title, None);
        let here = |s: &Seen| gives[s.route] && match &p.routes[s.route].access {
            Some(Access::Public(_)) | None => s.by.anyone,
            // What anyone can see has been said.
            Some(Access::SignedIn(..)) => !open && all[s.route] && s.by.loose,
            _ => false,
        };
        let known = |t: &str, c: &str| !open && p.seen.iter().any(|s| s.table == t && s.col == c && matches!(&p.routes[s.route].access, Some(Access::Public(_)) | None) && here(s));
        for t in p.tables.iter().filter(|t| t.stored) {
            let all: Vec<&Seen> = p.seen.iter().filter(|s| s.table == t.name && here(s) && !known(&t.name, &s.col)).collect();
            if all.is_empty() {
                continue;
            }
            said.entry(&t.name, "");
            for (i, r) in p.routes.iter().enumerate() {
                for code in [false, true] {
                    let has = |c: &&Column| all.iter().any(|s| s.route == i && s.col == c.name && s.by.code == code);
                    let cols: Vec<&str> = t.cols.iter().filter(has).map(|c| c.name.as_str()).collect();
                    if !cols.is_empty() {
                        said.line(format!("{} {}: {}{}", r.method, r.path, cols.join(", "), if code { ", for whoever has the code of a row" } else { "" }));
                    }
                }
            }
        }
    }
    said.part("JOBS (work that nobody waits for)", None);
    let starts = each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(on, m, _) if m == "start" && matches!(&on.k, E::Name(n) if n == "jobs"))));
    // Every place where a program of the server is started or stopped.
    let runs: Vec<(&crate::syntax::Runs, String, &Expr)> = p.programs.iter().flat_map(|v| {
        let of = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if *n == v.name)));
        each(p, &of).into_iter().map(move |(who, e)| (v, who, e))
    }).collect();
    for f in p.funcs.iter().filter(|f| f.job.is_some()) {
        said.entry(&f.name, "");
        let when = f.every().map(|e| one_line(src, &p.comments, e.s));
        let by: Vec<_> = starts.iter().filter_map(|(who, e)| {
            let E::Call(_, args) = &e.k else { return None };
            let this = matches!(&args.first()?.k, E::Call(c, _) if matches!(&c.k, E::Name(n) if *n == f.name));
            let from = args.get(1).map_or(String::new(), |e| format!(", not before `{}`", code(e)));
            this.then(|| format!("{who}{} starts it{from}", at(e.s.0)))
        }).chain(runs.iter().filter_map(|(v, who, e)| {
            let E::Call(_, args) = &e.k else { return None };
            // `again` has one more before that.
            let more = usize::from(matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(_, m, _) if m == "again")));
            let named = |i: usize| args.get(i + more).is_some_and(|a| matches!(&a.k, E::Name(n) if *n == f.name));
            let what = if named(2) { "gives it what comes out" } else if named(3) { "starts it at the end" } else { return None };
            Some(format!("the program {}, from {who}{}, {what}", v.name, at(e.s.0)))
        })).collect();
        match when {
            Some(when) => said.line(format!("when:  {when}")),
            None if by.is_empty() => said.line("when:  never, because nothing starts it"),
            None => {}
        }
        by.into_iter().for_each(|b| said.line(b));
        let (mut does, mail) = touches(p, &f.uses, &f.body, &funcs);
        // Whoever started it can be anyone, and what runs by itself has no limits.
        does.extend(effects(&f.uses, mail.map(|m| match f.every() {
            Some(_) => format!("{m} any number of mails"),
            None => format!("{m} mail, which counts for whoever started it"),
        })));
        said.line(format!("does:  {}", if does.is_empty() { "nothing that anyone sees".into() } else { does.join(", ") }));
        if !f.params.is_empty() {
            let all: Vec<_> = f.params.iter().map(|(n, _, t)| format!("{n} ({})", if *t == Ty::SignedIn { "whoever started it".into() } else { show(t) })).collect();
            said.line(format!("takes: {}", all.join(", ")));
        }
    }
    said.part("FIRST ROWS (what `migrate` adds, once, if these tables are empty)", None);
    for (_, s) in p.first.iter().flat_map(|f| &f.1) {
        let line = one_line(src, &p.comments, *s);
        let cut = line.char_indices().nth(160).map_or(line.clone(), |(n, _)| format!("{}...", &line[..n]));
        said.entry(cut, at(s.0));
    }
    said.part("SETTINGS OF THE SERVER", None);
    for c in &p.settings {
        let mut notes = notes(c);
        match &c.default {
            Some(e) => notes.push(format!("{} if not set", code(e))),
            None if !matches!(c.ty, Ty::Opt(_)) => notes.push("required".into()),
            None => {}
        }
        said.entry(env_name(&c.name), format!(": {}", notes.join(", ")));
        if matches!(c.ty, Ty::SecretKey | Ty::PrivateKey) {
            let mut users: Vec<_> = each(p, &|e| matches!(&e.k, E::Field(b, n, _) if *n == c.name && matches!(&b.k, E::Name(s) if s == "settings"))).into_iter().map(|u| u.0).collect();
            for r in &p.routes {
                if matches!(&r.access, Some(Access::SignedBy { key, .. }) if key_name(key) == Some(&c.name)) {
                    users.push(format!("{} {}", r.method, r.path));
                }
            }
            for v in &p.services {
                if keys(v).contains(&c.name.as_str()) {
                    users.push(format!("service {}, which it is sent to", v.name));
                }
            }
            for v in &p.programs {
                if v.env.iter().any(|e| keys_in(&e.2).contains(&c.name.as_str())) {
                    users.push(format!("program {}, which can do with it what it likes", v.name));
                }
            }
            users.extend(p.databases.iter().filter(|d| d.setting.0 == c.name).map(|d| format!("database {}, as its address", d.name)));
            users.dedup();
            said.line(format!("used by {}", if users.is_empty() { "nothing".into() } else { users.join(", ") }));
        }
    }
    said.part("OTHER SERVICES", None);
    for v in &p.services {
        said.entry(&v.name, format!(": {}", key_name(&v.address).map_or_else(|| code(&v.address), env_name)));
        if !v.headers.is_empty() {
            let all: Vec<_> = v.headers.iter().map(|(n, _, e)| format!("{n}: {}", code(e))).collect();
            said.line(format!("every call says {}", all.join(", ")));
        }
        if let Some((to, _)) = &v.to {
            said.line(format!("sends messages to whoever `{to}` says, also with what lets them into an account"));
        }
        for (name, e) in each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if *n == v.name)))) {
            said.line(format!("{name}{}\n      {}", at(e.s.0), code(e)));
        }
    }
    said.part("STARTS PROGRAMS (on the server, where each can do all that its user there can)", None);
    for v in &p.programs {
        said.entry(&v.name, format!(": {}", key_name(&v.path).map_or_else(|| code(&v.path).trim_matches('"').to_string(), env_name)));
        said.line(format!("for at most {}, and {} without a word", minutes(v.most), minutes(v.silent)));
        let env: Vec<_> = v.env.iter().map(|(n, _, e)| match &e.k {
            E::Name(f) => format!("{n}: what `{f}` gives just before each start"),
            _ => format!("{n}: {}", code(e)),
        }).collect();
        said.line(if env.is_empty() { "gets nothing in its environment".into() } else { format!("gets in its environment {}", env.join(", ")) });
        for f in v.env.iter().filter_map(|(_, _, e)| if let E::Name(n) = &e.k { p.funcs.iter().find(|f| f.name == *n) } else { None }) {
            let (mut does, _) = touches(p, &f.uses, &f.body, &funcs);
            let asks = services(p, f);
            if !asks.is_empty() {
                does.insert(0, format!("asks {} for it", listed(&asks)));
            }
            said.line(format!("`{}` {}", f.name, if does.is_empty() { "asks no service for it".into() } else { does.join(", ") }));
        }
        if v.again > 0 {
            said.line(format!("when its server stops, a job can start it again, at most {} {}", v.again, if v.again == 1 { "time" } else { "times" }));
        }
        if v.terminal {
            said.line("has a terminal of its own");
        }
        let limits: Vec<_> = [(v.memory, "MB of memory"), (v.processors, "processors")].iter().filter(|l| l.0 > 0).map(|(n, what)| format!("{n} {what}")).collect();
        if !limits.is_empty() {
            said.line(format!("gets at most {}, where the server can see to that", limits.join(" and ")));
        }
        if !v.gives.is_empty() {
            said.line(format!("makes files that the database keeps: {}", v.gives.iter().map(|g| format!("{} (at most {} bytes)", g.0, g.2)).collect::<Vec<_>>().join(", ")));
        }
        let mut from = BTreeSet::new();
        for (_, who, e) in runs.iter().filter(|r| r.0.name == v.name) {
            said.line(format!("{who}{}\n      {}", at(e.s.0), code(e)));
            let more = usize::from(matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(_, m, _) if m == "again")));
            if more == 1 || matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(_, m, _) if m == "start")) {
                from.insert(who.as_str());
            }
            // Only the program knows which of its options take the next argument.
            if let E::Call(_, args) = &e.k {
                let all = args.get(1 + more).map_or(&[][..], |a| if let E::List(all) = &a.k { all } else { &[] });
                let before = all.windows(2).find(|w| crate::check::literal(&w[1]) == Some("--")).and_then(|w| crate::check::literal(&w[0]));
                if let Some(o) = before.filter(|o| o.starts_with('-') && !o.contains('=') && *o != "--") {
                    said.line(format!("note: if `{o}` takes a value, it takes the `--` after it, and what comes then can be an option"));
                }
            }
        }
        for (what, can) in causes(p, &from, &opens) {
            said.line(format!("{what} can get it started, for {can}"));
        }
    }
    said.part("SCRIPTS OF OTHERS (in a cage: they get at nothing else of the site or its visitors)", None);
    for g in &p.guests {
        said.entry(&g.name, format!(": {}", g.script.0));
        match &g.takes {
            Some((t, _)) if g.script.0.starts_with("/_op/") => said.line(format!("comes with OPlang, and gets {}", show(t))),
            Some((t, _)) => said.line(format!("gets {}, and so can whoever wrote it", show(t))),
            None => said.line("gets nothing"),
        }
        let mut field = false;
        elements(p, &mut |name, attrs| field |= name == "guest" && begins(attrs, "is") == Some(&g.name) && attrs.iter().any(|a| a.0 == "value"));
        if field {
            said.line("also gets what is in the field that it fills in");
        }
        if !g.reaches.is_empty() {
            said.line(format!("may reach {}", g.reaches.iter().map(|r| r.0.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if g.own {
            said.line("has an address of its own, where it can keep things in the browser of a visitor, open windows and send forms");
        }
    }
    if let Some((table, _, days)) = &p.visits {
        said.part("COUNTS VISITS (without cookies, and without anything about a visitor)", None);
        said.entry(table, format!(": how often each page is opened on a day, from which site and with what kind of device, for {days} days"));
    }
    said.part("SHOWS SOMETHING OF OTHER SITES (which then see who looks at it)", None);
    let mut shown = BTreeSet::new();
    frames(p, &mut |begins| shown.extend(crate::check::shown_by(begins)));
    shown.into_iter().for_each(|(begins, who)| said.entry(who, format!(": {begins}")));
    let mut loads: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    loaded(p, src, &mut |site, place| _ = loads.entry(site.unwrap_or("any site, with an address from `url.parse`").into()).or_default().insert(place));
    for (site, places) in loads {
        said.entry(site, format!(": {}", listed(&places.into_iter().collect::<Vec<_>>())));
    }
    said.part("FILES THAT ANYONE CAN OPEN", None);
    said.parts.last_mut().unwrap().most = SHOWN;
    files.iter().for_each(|f| said.entry(&f.path, aside(format_args!("{} KB", f.size.div_ceil(1024)))));
    // Each call, with the names for rows that are in it.
    let show = |said: &mut Said, all: Vec<(String, &Expr)>| {
        for (name, e) in all {
            let rows: String = match &e.k {
                E::Db(_, q) => q.named.iter().rev().map(|(n, s)| format!("\n    where {n} = {}", one_line(src, &p.comments, *s))).collect(),
                _ => String::new(),
            };
            said.entry(name, at(e.s.0));
            said.line(format!("{}{rows}", code(e)));
        }
    };
    said.part("COOKIES (kept in the browser of a visitor)", Some("none"));
    for (name, places) in cookies(p, &code) {
        said.entry(name.escape_debug().to_string(), "");
        for (who, e, long) in places {
            said.line(format!("{who}{}: {long}", at(e.s.0)));
        }
    }
    said.part("SENDS PEOPLE TO OTHER SITES", None);
    show(&mut said, each(p, &|e| match &e.k {
        E::Call(f, a) => match &f.k {
            E::Name(n) if n == "redirect_outside" => true,
            E::Name(n) if n == "moved" => matches!(a.first(), Some(Expr { k: E::Str(parts), .. }) if matches!(parts.first(), Some(Part::Lit(l)) if l.starts_with("http"))),
            _ => false,
        },
        _ => false,
    }));
    said.part("SENDS MAIL", None);
    show(&mut said, each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, m, _) if m == "send" && matches!(&b.k, E::Name(n) if n == "mail")))));
    said.part("LETS WHOEVER GETS A MESSAGE INTO AN ACCOUNT (worth a human look)", None);
    show(&mut said, each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, m, _) if m == "token" && matches!(&b.k, E::Name(n) if n == "auth")))));
    said.part("HOW SOMEONE GETS A RIGHT (every place that sets what an account is asked for, worth a human look)", None);
    rights(p, &mut said, picks.get_or_insert_with(|| Picks::new(p)), &opens, &code, &at);
    said.part("WHO ELSE MAY DO WHAT (worth a human look)", None);
    for t in p.tables.iter().filter(|t| t.stored) {
        let lines = if t.rules.is_empty() && !t.can_clash() { vec![] } else { others(p, t, &code, picks.get_or_insert_with(|| Picks::new(p))) };
        // A table without lines is only here for what its owners find out about each other.
        if !t.rules.is_empty() || lines.iter().any(|l| l.0.contains(" is taken")) {
            said.entry(&t.name, "");
            lines.into_iter().filter(|l| !t.rules.is_empty() || l.0.contains(" is taken")).for_each(|(line, n)| said.line(format!("{line}{}", at(n))));
        }
    }
    said.part("CROSSES ACCOUNTS (worth a human look)", Some("nothing"));
    for t in p.tables.iter().filter(|t| t.nobody.is_some()) {
        said.entry(&t.name, at(t.s.0));
        let with = match people(t) {
            who if !who.is_empty() => format!("a person with {who}"),
            _ => {
                let owned = |to: &str| p.tables.iter().any(|t| t.name == to && (t.owner.is_some() || !t.rules.is_empty()));
                let all: Vec<_> = t.cols.iter().filter(|c| matches!(bare(&c.ty), Ty::Id(to) if owned(to))).map(|c| format!("`{}`", c.name)).collect();
                format!("something that belongs to someone with {}", all.join(" and "))
            }
        };
        said.line(format!("points to {with}, but belongs to nobody, so each route decides who may see and change it"));
    }
    show(&mut said, each(p, &|e| matches!(&e.k, E::Db(_, q) if q.any_owner.is_some())));
    said
}

#[cfg(test)]
mod tests {
    const START: &str = "table User { email: Email unique password: Password }\nroute GET \"/login\" access public { return not_found() }\n";
    fn said(more: &str) -> String {
        let s = crate::Source::new(format!("{START}{more}"), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, all) = crate::analyze(&s);
        assert!(all.is_empty(), "{all:?}");
        s.explain(&p).to_string()
    }

    /// Not only a frame makes a browser ask another site for something.
    #[test]
    fn names_what_pages_load_from_other_sites() {
        let all = said(
            "style \"\"\" .a { background: url(\"https://css.example/x.png\") } \"\"\"
route GET \"/\" access public query { to: Text max 200 } {
  let u = url.parse(query.to)?
  return page(\"x\", <main><img src=\"https://track.example/p.gif\" alt=\"a\"/><img src={u} alt=\"b\"/><img src={url.to(\"/login\")} alt=\"c\"/>
    <video controls src=\"https://vid.example/a.mp4\" poster=\"https://vid.example/p.jpg\"></video>
    <iframe src=\"https://player.vimeo.com/video/1\" title=\"v\" width=\"5\" height=\"5\"/></main>)
}",
        );
        let want = "SHOWS SOMETHING OF OTHER SITES (which then see who looks at it)
  Vimeo: https://player.vimeo.com/video/
  any site, with an address from `url.parse`: <img src>
  https://css.example: `url(...)` in a style
  https://track.example: <img src>
  https://vid.example: <video poster> and <video src>\n\n";
        assert!(all.contains(want), "{all}");
        let none = said("route GET \"/\" access public { return page(\"x\", <main><img src={url.to(\"/login\")} alt=\"c\"/></main>) }");
        assert!(!none.contains("OTHER SITES"), "{none}");
    }

    /// A column that a route for everyone puts in a cookie is one that anyone can see.
    #[test]
    fn names_what_goes_out_in_a_cookie() {
        let all = said(
            "table Shop { name: Text max 50 phone: Text max 50 }
route POST \"/c\" access public form { id: Id<Shop> } uses db.read, cookies { let s = db.one(Shop where .id == form.id)?  cookie.set(\"shop\", s.phone, 3) return redirect(\"/login\") }
route POST \"/d\" access public form { id: Id<Shop> } uses cookies { cookie.set(\"seen\", \"{form.id}\", 3) return redirect(\"/login\") }",
        );
        assert!(all.contains("ANYONE CAN SEE (without an account, worth a human look)\n  Shop\n    POST /c: phone\n\n"), "{all}");
    }

    /// Whoever adds a row finds out that a value is taken, whatever makes it the only one.
    #[test]
    fn names_values_that_show_they_are_taken() {
        let all = said(
            "table Team { name: Text max 9 }
table Gate owned by who { who: Id<User> cascade team: Id<Team> cascade word: Text max 9 unique .team, .word
  read .team by signed_in
  add by .who }
table Code owned by who { id: Text min 1 max 9 who: Id<User> cascade }
table Slug owned by who { who: Id<User> cascade name: Text max 9 unique }
table Mine owned by who { who: Id<User> cascade name: Text max 9 unique .who, .name }
table Open owned by who { who: Id<User> cascade name: Text max 9 unique
  read by signed_in }
table Link owned by who { who: Id<User> cascade code: Text max 60 unique }
route POST \"/link\" access signed_in(user) uses db.write, random { return json(db.insert(Link { who: user.id, code: random.token() }) != none) }",
        );
        let lines = all.split_once("WHO ELSE MAY DO WHAT (worth a human look)\n").unwrap().1.split_once("\n\n").unwrap().0;
        let want = "  Gate
    everyone with an account may read only its `team` (a.opl:5)
    the person in its `who` may add one. They can find out whether a `team` with `word` is taken, and may not read it (a.opl:6)
  Code
    whoever adds one of their own can find out whether a key `id` is taken, and may not read it (a.opl:7)
  Slug
    whoever adds one of their own can find out whether a `name` is taken, and may not read it (a.opl:8)
  Open
    everyone with an account may read it (a.opl:11)";
        assert_eq!(lines, want, "{all}");
    }
}
