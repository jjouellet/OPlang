//! A second look at the finished program, before anything runs. It trusts nothing that the
//! compiler has worked out about rights: it only gets the text of the Rust that was made, and
//! what the tables say. For each query that reads, changes or deletes rows of a table where
//! that matters, it looks for a condition that says for whom these are:
//!
//! - a column that is compared with whoever is signed in, or with a row that was loaded before,
//! - a code that is long enough that nobody can guess it,
//! - or a condition of a line in that table, like `read by everyone where .is_public`: with
//!   the same column, compared in the same way with the same value.
//!
//! In an `and`, one side has to be like that, and in an `or`, all of them. A query without one
//! is only fine where the program itself says that it is meant for everyone: with `any_owner`,
//! or with a line without a condition about every column that the query reads or changes.
//! It is small on purpose. What a line says exactly is for `check/rights.rs`, and this only
//! notices when nothing of that arrives in the query. It does not look at the rights to rows
//! of other tables that a query brings along, like `.author.name`.
use crate::syntax::*;
use std::collections::{HashMap, HashSet};

/// Finds the queries that do not ask for whom they are, with what they are in.
pub fn check(rust: &str, p: &Program) -> Vec<(Span, String)> {
    let mut found = vec![];
    let sql: HashMap<&str, String> = rust.lines().filter_map(query).collect();
    let (near, open) = (lines(p), open(p));
    let guarded = |t: &&Table| t.name == "User" || !t.rules.is_empty() || t.owner.is_some();
    let tables: HashMap<String, &Table> = p.tables.iter().filter(|t| t.stored).filter(guarded).map(|t| (t.sql(), t)).collect();
    let picks = picks(p);
    // Each function begins on a line of its own. What is between them has no queries.
    for code in rust.split("\nasync fn ").skip(1) {
        let name = code.split('<').next().unwrap_or_default();
        let (s, mut who, body) = if let Some(r) = name.strip_prefix("r_").and_then(|n| p.routes.get(n.parse::<usize>().ok()?)) {
            (r.s, HashSet::new(), &r.body)
        } else if let Some(f) = name.strip_prefix("f_").or_else(|| name.strip_prefix("j_")).and_then(|n| p.funcs.iter().find(|f| f.name == n)) {
            let people = f.params.iter().filter(|a| f.job.is_none() && signed_in(&a.2)).map(|a| a.0.as_str());
            (f.s, people.collect(), &f.body)
        } else {
            continue;
        };
        // Who is signed in comes from the session, from a token or from whoever started the job,
        // and from nowhere else.
        for line in code.lines().filter(|l| ["cx.session(", "cx.redeem(", "cx.person("].iter().any(|c| l.contains(c))) {
            who.extend(line.split("let v_").skip(1).filter_map(|l| l.split(':').next()));
            who.extend(line.split("Some(v_").skip(1).filter_map(|l| l.split(')').next()));
        }
        let (sent, meant) = (sent(code), meant(body, p));
        for (at, _) in code.match_indices("(&Q") {
            let Some((id, rest)) = code[at + 2..].split_once(", ") else { continue };
            let (Some(sql), Some(given)) = (sql.get(id), rest.strip_prefix("&[").and_then(|r| r.split(']').next())) else { continue };
            let Some((q, t)) = about(sql).and_then(|q| Some((tables.get(q.table)?, q))).map(|(t, q)| (q, *t)) else { continue };
            let values = given.split(", ").map(|v| bound(&code[..at], v.trim_start_matches('&'))).collect();
            let look = Look { values, who: &who, sent: &sent, near: &near };
            // From MySQL, a row that this request has just added is loaded by its id.
            let added = code[..at].rsplit("cx.on(").next().is_some_and(|c| c.ends_with(").one")) && code[..at].rsplit_once("cx.on(").is_some_and(|c| c.0.ends_with("rt::added("));
            let everyone = || {
                let here: Vec<&Open> = open.iter().filter(|o| o.table == t.name && (o.anyone || !who.is_empty())).collect();
                lets(&here, &q, t)
            };
            let theirs = picks.get(t.name.as_str()).is_some_and(|picks| chosen(&code[..at], &who, picks));
            if meant.iter().any(|m| m.is(&q, t)) || added || everyone() || look.asks(q.cond, &[], &[q.table]) || theirs {
                continue;
            }
            found.push((s, format!("a query on {} does not ask for whom it is: {sql}", t.name)));
        }
    }
    found
}
fn signed_in(t: &Ty) -> bool {
    match t {
        Ty::Opt(t) => signed_in(t),
        t => *t == Ty::SignedIn,
    }
}
/// The number of a query, and its text. In one for MySQL, the values stand between the parts.
fn query(line: &str) -> Option<(&str, String)> {
    let (id, rest) = line.strip_prefix("static ")?.split_once(": ")?;
    if let Some(sql) = rest.split_once(", sql: \"").map(|r| r.1) {
        return Some((id, sql.split("\", reads: ").next()?.replace("\\\"", "\"").replace("\\\\", "\\")));
    }
    let mut out = String::new();
    for part in rest.split_once("parts: &[")?.1.split("Part::").skip(1) {
        if let Some(sql) = part.strip_prefix("Sql(\"") {
            out += &sql[..sql.rfind("\")")?].replace("\\\"", "\"").replace("\\\\", "\\");
        } else {
            let n: usize = part.split_once('(')?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
            out += &format!("${}", n + 1);
        }
    }
    Some((id, out))
}
/// What a condition of a line says about one column: how it is compared, and with what.
struct Says {
    /// The table and the column, as the database calls them.
    on: (String, String),
    how: &'static str,
    /// The values, as they stand in the Rust. None if that is not only a value.
    with: Option<Vec<String>>,
}
/// The opposite of a comparison.
fn not(how: &'static str) -> &'static str {
    match how {
        "=" => "<>",
        "<>" => "=",
        "<" => ">=",
        ">=" => "<",
        ">" => "<=",
        _ => ">",
    }
}
/// The same comparison, with its sides the other way around.
fn turned(how: &'static str) -> &'static str {
    match how {
        "<" => ">",
        ">" => "<",
        "<=" => ">=",
        ">=" => "<=",
        _ => how,
    }
}
/// What the lines of all tables say about columns.
fn lines(p: &Program) -> Vec<Says> {
    let mut out = vec![];
    for t in &p.tables {
        // What is after `by User where` is about an account.
        for e in t.rules.iter().filter(|r| !matches!(r.by, By::Account(_))).filter_map(|r| r.when.as_ref()) {
            says(t, e, false, &mut out);
        }
    }
    out
}
fn says(t: &Table, e: &Expr, no: bool, out: &mut Vec<Says>) {
    let mut add = |c: &str, how, with: Option<Vec<String>>| {
        // `.a == false` is the same as `not .a`.
        let (no, with) = if with.as_ref().is_some_and(|v| v[..] == ["false"]) { (!no, Some(vec!["true".into()])) } else { (no, with) };
        out.push(Says { on: (t.sql(), t.column(c).to_owned()), how: if no { not(how) } else { how }, with });
    };
    match &e.k {
        E::Not(e) => says(t, e, !no, out),
        E::Bin(Op::And | Op::Or, a, b) => {
            says(t, a, no, out);
            says(t, b, no, out);
        }
        E::Col(c) => add(c, "=", Some(vec!["true".into()])),
        E::Bin(op, a, b) => {
            let how = match op {
                Op::Eq | Op::In => "=",
                Op::Ne => "<>",
                Op::Lt => "<",
                Op::Le => "<=",
                Op::Gt => ">",
                Op::Ge => ">=",
                _ => return,
            };
            match (&a.k, &b.k) {
                (E::Col(c), _) => add(c, how, value(b)),
                (_, E::Col(c)) => add(c, turned(how), value(a)),
                // Something that is calculated from columns.
                _ => columns(e).into_iter().for_each(|c| add(c, "", None)),
            }
        }
        _ => columns(e).into_iter().for_each(|c| add(c, "", None)),
    }
}
/// The columns that an expression looks at.
fn columns(e: &Expr) -> Vec<&str> {
    let mut out = vec![];
    crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { out.push(c.as_str()) });
    out
}
/// A value that is written in the program, as it stands in the Rust.
fn value(e: &Expr) -> Option<Vec<String>> {
    Some(match &e.k {
        E::Int(n) => vec![format!("{n}i64")],
        E::Bool(b) => vec![b.to_string()],
        E::None => vec!["none".into()],
        E::Str(parts) => match &parts[..] {
            [] => vec!["\"\"".into()],
            [Part::Lit(s)] => vec![format!("{s:?}")],
            _ => return None,
        },
        E::Field(_, choice, _) => vec![format!("::V_{choice}")],
        E::List(all) => all.iter().map(value).collect::<Option<Vec<_>>>()?.concat(),
        _ => return None,
    })
}
/// What a line without a condition lets everyone do, or everyone with an account.
struct Open<'p> {
    table: &'p str,
    anyone: bool,
    rule: &'p Rule,
}
/// Whether such lines let everyone do all that a query does. Each column can be in another one.
fn lets(open: &[&Open], q: &About, t: &Table) -> bool {
    let named = |r: &Rule, c: &Column| {
        let cols = if q.does == May::Read { &r.reads } else { &r.cols };
        cols.is_empty() || cols.iter().any(|n| n.0 == c.name)
    };
    // Whoever may do something else with a row may see it, unless lines say what.
    let may: Vec<&Rule> = open.iter().map(|o| o.rule).filter(|r| q.does == May::Read || r.may.contains(&q.does)).collect();
    let mut cols = t.cols.iter().filter(|c| c.name != t.key.name && q.does != May::Delete && q.cols.contains(&t.column(&c.name)));
    !may.is_empty() && cols.all(|c| may.iter().any(|r| named(r, c)))
}
/// The lines that let everyone in, or whoever may do that with the row that one points to,
/// if that is everyone too.
fn open(p: &Program) -> Vec<Open<'_>> {
    let mut out: Vec<Open> = vec![];
    loop {
        let before = out.len();
        for t in &p.tables {
            for rule in t.rules.iter().filter(|r| r.when.is_none()) {
                let anyone = match &rule.by {
                    By::Everyone => Some(true),
                    By::SignedIn => Some(false),
                    // In a column with a person, it is that person.
                    By::Column(c, _) => t.cols.iter().find(|x| x.name == *c).and_then(|x| if let Ty::Id(to) = bare(&x.ty) { Some(to) } else { None }).filter(|to| *to != "User").and_then(|to| {
                        let enough = |o: &&Open| o.table == to && rule.takes.as_ref().map_or(o.rule.reads.is_empty(), |n| n.may == May::Read || o.rule.may.contains(&n.may));
                        out.iter().filter(enough).map(|o| o.anyone).max()
                    }),
                    _ => None,
                };
                if let Some(anyone) = anyone.filter(|a| !out.iter().any(|o| std::ptr::eq(o.rule, rule) && o.anyone >= *a)) {
                    out.push(Open { table: &t.name, anyone, rule });
                }
            }
        }
        if out.len() == before {
            return out;
        }
    }
}
fn bare(t: &Ty) -> &Ty {
    if let Ty::Opt(t) = t { t } else { t }
}
/// What a query does with which columns of which table, and its condition.
#[derive(Debug, PartialEq)]
struct About<'q> {
    table: &'q str,
    does: May,
    cols: Vec<&'q str>,
    cond: &'q str,
}
/// Not for one that only adds a row.
fn about(sql: &str) -> Option<About<'_>> {
    // A new password ends the sessions in the same query, and a total can be of a few rows only.
    if let Some(inside) = sql.strip_prefix("WITH changed AS (") {
        return about(&inside[..end(inside)]);
    }
    let (does, head, rest) = if let Some(rest) = sql.strip_prefix("UPDATE ") {
        let at = top(rest, " SET ")?;
        let set = &rest[at + 5..];
        (May::Change, &set[..top(set, " WHERE ").unwrap_or(set.len())], rest)
    } else {
        let does = if sql.starts_with("SELECT ") { May::Read } else if sql.starts_with("DELETE ") { May::Delete } else { return None };
        let at = top(sql, " FROM ")?;
        (does, &sql[..at], &sql[at + 6..])
    };
    if let Some(inside) = rest.strip_prefix('(') {
        return about(&inside[..end(inside)]);
    }
    let table = &rest[..rest.find([' ', ')']).unwrap_or(rest.len())];
    // `op_1."name"` is a column of another one.
    let mut cols = vec![];
    let mut parts = head.split('"');
    let mut before = parts.next().unwrap_or_default();
    while let (Some(name), Some(after)) = (parts.next(), parts.next()) {
        // Of `"paper"."title"`, only the last one is a column.
        if !after.starts_with('.') && !(before.ends_with('.') && before.rsplit([' ', '(', ',']).next().is_some_and(|b| b.starts_with("op_"))) {
            cols.push(name);
        }
        before = after;
    }
    let cond = top(rest, " WHERE ").map_or("", |at| {
        let cond = &rest[at + 7..];
        let end = [" ORDER BY ", " GROUP BY ", " LIMIT ", " RETURNING ", " FOR ", " OFFSET "].iter().filter_map(|w| top(cond, w)).min();
        &cond[..end.unwrap_or(cond.len())]
    });
    Some(About { table, does, cols, cond })
}
/// Where a word stands for the first time, outside of all parentheses and quotes.
fn top(sql: &str, word: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0, None);
    for (i, c) in sql.char_indices() {
        match (quote, c) {
            (None, '\'' | '"' | '`') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            _ if depth == 0 && sql[i..].starts_with(word) => return Some(i),
            _ => {}
        }
    }
    None
}
/// What a value of a query was given: `let p1 = rt::bind::<K_User<'a>>(cx, v_user.c_id);`.
fn bound<'r>(before: &'r str, value: &str) -> &'r str {
    let Some(at) = before.rfind(&format!("let {value} = ")) else { return "" };
    let text = &before[at..];
    // Next to a column of another program, a text goes without its type: `let p3 = rt::loose(cx, p2);`.
    if let Some(of) = text.strip_prefix(&format!("let {value} = rt::loose(cx, p")).and_then(|t| t.split(')').next()).filter(|n| n.bytes().all(|b| b.is_ascii_digit())) {
        return bound(&before[..at], &format!("p{of}"));
    }
    text.split_once(">(cx, ").map_or("", |t| t.1.split("); ").next().unwrap_or_default())
}
/// The columns of an account that the lines of a table go by, like `read by User where .is_staff`,
/// each with whether it may not be met. That is only for a yes or no: what else a line compares
/// can be written in many ways. A line `by .folder` goes by those of the folder too.
fn picks(p: &Program) -> HashMap<&str, HashSet<(&str, bool)>> {
    fn asked<'p>(e: &'p Expr, no: bool, out: &mut HashSet<(&'p str, bool)>) {
        match &e.k {
            E::Not(e) => asked(e, !no, out),
            E::Bin(Op::And | Op::Or, a, b) => [a, b].into_iter().for_each(|e| asked(e, no, out)),
            E::Col(c) => _ = out.insert((c, no)),
            E::Bin(op @ (Op::Eq | Op::Ne), a, b) if [a, b].iter().any(|e| matches!(e.k, E::Bool(_))) => {
                let other = (*op == Op::Ne) != [a, b].iter().any(|e| matches!(e.k, E::Bool(false)));
                out.extend(columns(e).into_iter().map(|c| (c, no != other)));
            }
            _ => out.extend(columns(e).into_iter().flat_map(|c| [(c, false), (c, true)])),
        }
    }
    let mut out: HashMap<&str, HashSet<(&str, bool)>> = HashMap::new();
    for t in &p.tables {
        let all = out.entry(&t.name).or_default();
        t.rules.iter().filter(|r| matches!(r.by, By::Account(_))).flat_map(|r| &r.when).for_each(|e| asked(e, false, all));
    }
    loop {
        let before: usize = out.values().map(HashSet::len).sum();
        for t in &p.tables {
            for c in t.rules.iter().filter_map(|r| if let By::Column(c, _) = &r.by { t.cols.iter().find(|x| x.name == *c) } else { None }) {
                let Ty::Id(to) = bare(&c.ty) else { continue };
                let more = out.get(to.as_str()).cloned().unwrap_or_default();
                out.entry(&t.name).or_default().extend(more);
            }
        }
        if out.values().map(HashSet::len).sum::<usize>() == before {
            return out;
        }
    }
}
/// Whether the column at this place of a condition may not be met there: `!(v_user.c_is_staff)`.
fn refused(asks: &str, at: usize) -> bool {
    // Without the name, or the function, that stands right after the `!`.
    fn first(before: &str) -> &str {
        before.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == '.')
    }
    let turned = |before: &str| first(before).ends_with('!');
    let (mut no, mut open) = (turned(&asks[..at]), 0);
    for (i, c) in asks[..at].char_indices().rev() {
        match c {
            ')' => open += 1,
            '(' if open > 0 => open -= 1,
            '(' => no ^= turned(&asks[..i]),
            _ => {}
        }
    }
    let after = asks[at..].trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
    // The other value can also stand before it.
    let before = first(&asks[..at]);
    let other = after.starts_with(" != ") || before.ends_with(" != ");
    no ^ other ^ ([" == false", " != false"].iter().any(|w| after.starts_with(w)) || ["false == ", "false != "].iter().any(|w| before.ends_with(w)))
}
/// Whether a line picks this query by who asks: `if v_user.c_is_staff { ... }`, for
/// `read by User where .is_staff`.
fn chosen(before: &str, who: &HashSet<&str>, picks: &HashSet<(&str, bool)>) -> bool {
    let (mut depth, mut end) = (0, before.len());
    while let Some(at) = before[..end].rfind(['{', '}']) {
        depth += if before[at..].starts_with('}') { 1 } else { -1 };
        end = at;
        if depth < 0 {
            depth = 0;
            let asks = &before[before[..at].rfind("if ").map_or(at, |i| i + 3)..at];
            let theirs = |w: &&str| asks.contains(&format!("v_{w}.c_")) || asks.contains(&format!("v_{w}.is_some_and("));
            if !asks.contains(['{', '}', ';']) && who.iter().any(theirs) && words(asks).any(|w| w.strip_prefix("c_").is_some_and(|c| picks.contains(&(c, refused(asks, w.as_ptr() as usize - asks.as_ptr() as usize))))) {
                return true;
            }
        }
    }
    false
}
/// A query of which the route or function says itself that it goes to more people.
struct Meant<'p> {
    table: &'p str,
    does: May,
    /// Its own columns that it asks for, as the database calls them.
    cols: Vec<&'p str>,
}
impl Meant<'_> {
    /// Whether this can be the one. One that changes rows can have to load them first.
    fn is(&self, q: &About, t: &Table) -> bool {
        self.table == t.name && (q.does == May::Read || q.does == self.does) && self.cols.iter().all(|c| q.cond.contains(c))
    }
}
fn meant<'p>(body: &'p [Stmt], p: &'p Program) -> Vec<Meant<'p>> {
    let mut out = vec![];
    for s in body {
        crate::walk::stmt(s, &mut |e| if let E::Db(op, q) = &e.k {
            let Some(t) = p.tables.iter().find(|t| t.name == q.table && q.any_owner.is_some()) else { return };
            let does = match op.as_str() {
                "update" => May::Change,
                "delete" => May::Delete,
                _ => May::Read,
            };
            // One that leads to another row, like `.author.name`, is not in the condition itself.
            let (mut cols, mut links) = (vec![], vec![]);
            q.filter.iter().for_each(|f| crate::walk::expr(f, &mut |e| match &e.k {
                E::Col(c) => cols.push((c, e.s)),
                E::Field(of, ..) if matches!(of.k, E::Col(_)) => links.push(of.s),
                _ => {}
            }));
            out.push(Meant { table: &t.name, does, cols: cols.into_iter().filter(|(c, s)| **c != t.key.name && !links.contains(s)).map(|(c, _)| t.column(c)).collect() });
        });
    }
    out
}
/// The names of what someone sent, also after `let input = form`, or `for item in form.items`.
fn sent(code: &str) -> HashSet<&str> {
    let mut out = HashSet::from(["form", "query", "body"]);
    for line in code.lines() {
        for (start, then) in [("let v_", " = "), ("let Some(v_", " = "), ("for v_", " in ")] {
            for (at, _) in line.match_indices(start) {
                let rest = &line[at + start.len()..];
                let name = &rest[..rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len())];
                let from = rest.split_once(then).map(|r| r.1.trim_start_matches(['(', '&', '*'])).and_then(|r| r.strip_prefix("v_"));
                if from.is_some_and(|f| out.contains(&f[..f.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(f.len())])) {
                    out.insert(name);
                }
            }
        }
    }
    out
}
/// The words of a piece of Rust, without what is in quotes.
fn words(rust: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    rust.split(move |c: char| {
        let was = quoted;
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ => {}
        }
        was || quoted || !c.is_alphanumeric() && c != '_'
    }).filter(|w| !w.is_empty())
}
struct Look<'a> {
    /// What stands for `$1`, `$2` and so on.
    values: Vec<&'a str>,
    who: &'a HashSet<&'a str>,
    sent: &'a HashSet<&'a str>,
    near: &'a [Says],
}
impl Look<'_> {
    /// `same` has the columns that have to be equal to a value here, like `"code" = $1`, and
    /// `of` the tables that this can be about.
    fn asks(&self, cond: &str, same: &[(&str, &str)], of: &[&str]) -> bool {
        let cond = plain(cond);
        for (word, all) in [(" OR ", true), (" AND ", false)] {
            let parts = split(cond, word);
            if parts.len() > 1 {
                if all {
                    return parts.iter().all(|c| self.asks(c, same, of));
                }
                let mut more = same.to_vec();
                equals(cond, &mut more);
                return parts.iter().any(|c| self.asks(c, &more, of));
            }
        }
        // `EXISTS (SELECT ... WHERE ...)` and `id = ANY(ARRAY(SELECT ... WHERE ...))` ask in there.
        if let (Some(at), false) = (cond.find("(SELECT "), cond.starts_with("NOT ")) {
            let inside = &cond[at + 1..];
            let inside = &inside[..end(inside)];
            let table = top(inside, " FROM ").and_then(|at| inside[at + 6..].split(' ').next());
            let of: Vec<_> = of.iter().copied().chain(table).collect();
            return top(inside, " WHERE ").is_some_and(|w| self.asks(&inside[w + 7..], &[], &of));
        }
        // Nobody gets anything.
        if cond == "false" {
            return true;
        }
        // A code that has to be the one that was sent, and is long enough.
        if let Some(code) = cond.strip_prefix("char_length(").and_then(|c| c.strip_suffix(") >= 16")) {
            return same.iter().any(|s| Some(s.0) == last(code));
        }
        // A condition of a line, with nothing in it that someone sent. Where a column has to be
        // equal to a value, the compiler puts that value in its place.
        let near = |c: &str| self.near.iter().any(|s| s.on.1 == c && of.contains(&s.on.0.as_str()));
        if !cond.contains('"') && same.iter().any(|(c, v)| near(c) && [":", " IS "].iter().any(|w| cond.starts_with(&format!("{v}{w}"))) && cond.contains(" IS ")) {
            return true;
        }
        if self.line(cond, of) {
            return true;
        }
        if cond.starts_with("NOT ") {
            return false;
        }
        let Some((a, b)) = cond.split_once(" = ").or_else(|| cond.split_once(" <=> ")) else { return false };
        if a.starts_with('$') && b.starts_with('$') {
            return [a, b].iter().any(|v| self.given(v).and_then(field).is_some_and(|f| self.who.contains(f.0)));
        }
        let (column, value) = if a.starts_with('$') { (b, a) } else { (a, b) };
        (column.contains('"') || column.ends_with(".id")) && self.given(value).is_some_and(|v| self.one_of_ours(v))
    }
    /// Whether a line of one of these tables says that.
    fn line(&self, cond: &str, of: &[&str]) -> bool {
        let (mut cond, mut no) = (cond, false);
        while let Some(rest) = cond.strip_prefix("NOT ") {
            (cond, no) = (plain(rest), !no);
            // What is not known counts as false: `NOT COALESCE(("a"."until" < $1), false)`.
            cond = cond.strip_prefix("COALESCE(").and_then(|c| c.strip_suffix(", false)")).map_or(cond, plain);
        }
        // MySQL compares a text letter by letter as well, with the same column and the same value:
        // `"a"."t" = $1 AND CAST(CONVERT("a"."t" USING utf8mb4) AS BINARY) <=> $1`.
        if let Some((first, (c, v))) = cond.split_once(" AND CAST(CONVERT(").and_then(|(first, exact)| Some((first, exact.split_once(" USING utf8mb4) AS BINARY) <=> ")?))) {
            let value = v.strip_prefix('$').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if value && alone(c).is_some() && [" = ", " <=> "].iter().any(|w| first == format!("{c}{w}{v}")) {
                cond = first;
            }
        }
        // And no day is one without a value, or one of zeros: `"a"."day" IS NULL OR "a"."day" = '0000-00-00'`.
        if let Some((c, _)) = cond.split_once(" IS NULL OR ").filter(|(c, zeros)| alone(c).is_some() && ZEROS.iter().any(|z| *zeros == format!("{c} = {z}"))) {
            cond = &cond[..c.len() + " IS NULL".len()];
        }
        if !cond.split('$').skip(1).all(|v| self.fixed(&format!("${v}"))) {
            return false;
        }
        let is = |s: &Says, c: &str| s.on.1 == c && of.contains(&s.on.0.as_str());
        let forms = [(" IS NOT NULL", "<>"), (" IS NULL", "="), (" IS NOT DISTINCT FROM ", "="), (" IS DISTINCT FROM ", "<>"), (" <=> ", "="), (" IN ", "="), (" <> ", "<>"), (" <= ", "<="), (" >= ", ">="), (" = ", "="), (" < ", "<"), (" > ", ">")];
        let found = forms.iter().find_map(|(form, how)| top(cond, form).map(|at| (&cond[..at], *how, &cond[at + form.len()..])));
        let (column, how, with) = found.unwrap_or((cond, "=", "true"));
        let (column, with) = (known(column), known(with));
        // MySQL has days of zeros, which are none: `"a"."day" > '0000-00-00'` is `.day != none`.
        let (how, with) = match (how, ZEROS.contains(&with)) {
            (">", true) => ("<>", ""),
            ("=", true) => ("=", ""),
            _ => (how, with),
        };
        // `where 2 != .n` has the value first.
        let (column, how, with) = if !column.contains('"') && last(with).is_some() { (with, turned(how), column) } else { (column, how, with) };
        let given: Vec<&str> = with.split('$').skip(1).filter_map(|v| self.given(&format!("${v}"))).collect();
        // MySQL has 0 and 1 for these.
        let is_true = match (with, &given[..]) {
            ("true" | "1", _) | (_, ["true"]) => Some(true),
            ("false" | "0", _) | (_, ["false"]) => Some(false),
            _ => None,
        };
        let how = if no != (is_true == Some(false)) { not(how) } else { how };
        // `("a"."flag" <> 0) = $1`
        // Not for `(...) OR (...)`, which has none around it, and would stay as it is.
        let inside = plain(column);
        if let (true, Some(_), "=" | "<>") = (inside != column, is_true, how) {
            return self.line(&if how == "=" { inside.to_owned() } else { format!("NOT ({inside})") }, of);
        }
        if let Some(c) = alone(column) {
            let same = |v: &String| match v.as_str() {
                "none" => with.is_empty() || given.iter().any(|g| g.contains("None")),
                "true" => is_true.is_some(),
                v => given.iter().any(|g| g.contains(v)),
            };
            return self.near.iter().filter(|s| is(s, c)).any(|s| match &s.with {
                None => s.how.is_empty() || s.how == how,
                Some(v) => s.how == how && v.iter().all(same),
            });
        }
        // Something that is calculated from columns.
        cond.split('"').skip(1).step_by(2).any(|c| self.near.iter().any(|s| s.with.is_none() && is(s, c)))
    }
    /// What this value of the query was given.
    fn given(&self, value: &str) -> Option<&str> {
        let n: usize = value.strip_prefix('$')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        self.values.get(n.checked_sub(1)?).copied().filter(|v| !v.is_empty())
    }
    /// Whether that is written in the program, as in `read by everyone where .status == Status.Open`.
    fn fixed(&self, value: &str) -> bool {
        self.given(value).is_some_and(|v| words(&v.replace("cx.arena.", "")).all(|w| w != "cx" && !w.starts_with("v_")))
    }
    fn one_of_ours(&self, given: &str) -> bool {
        let Some((name, column)) = field(given) else { return false };
        // A field of what someone sent is none, and all other rows were loaded by a query
        // that this has looked at.
        self.who.contains(name) || column.starts_with("c_") && !self.sent.contains(name)
    }
}
/// A condition without the parentheses around all of it.
fn plain(cond: &str) -> &str {
    let mut cond = cond.trim();
    while cond.starts_with('(') && closes(cond) {
        cond = cond[1..cond.len() - 1].trim();
    }
    cond
}
/// `"a"."code" = $1::text` as `code` and `$1`.
fn equal(cond: &str) -> Option<(&str, &str)> {
    let (column, value) = cond.split_once(" = ")?;
    let value = value.split("::").next()?;
    (value.strip_prefix('$')?.bytes().all(|b| b.is_ascii_digit())).then_some((alone(column)?, value))
}
/// The columns that have to be equal to a value for this to be true, also in an `and` inside
/// an `and`: `(("a"."code" = $1) AND "a"."open") AND ...`.
fn equals<'c>(cond: &'c str, out: &mut Vec<(&'c str, &'c str)>) {
    let cond = plain(cond);
    if split(cond, " OR ").len() == 1 {
        match &split(cond, " AND ")[..] {
            [one] => out.extend(equal(one)),
            parts => parts.iter().for_each(|c| equals(c, out)),
        }
    }
}
/// How MySQL writes that there is no day, or no moment.
const ZEROS: [&str; 2] = ["'0000-00-00'", "'0000-00-00 00:00:00'"];
/// A column as the program knows it. One of another program is read as the type that the
/// program gives it, like `"a"."day"::date`, and one in MySQL without its days of zeros:
/// `CASE WHEN "a"."day" > '0000-00-00' THEN "a"."day" END`.
fn known(column: &str) -> &str {
    let types = ["bigint", "uuid", "text", "boolean", "date", "numeric", "double precision", "timestamp with time zone", "time without time zone"];
    if let Some(c) = types.iter().find_map(|t| column.strip_suffix(t)?.strip_suffix("::")).filter(|c| c.ends_with('"')) {
        return c;
    }
    let real = |z: &&str| column.strip_prefix("CASE WHEN ")?.strip_suffix(" END")?.split_once(&format!(" > {z} THEN ")).filter(|(a, b)| a == b).map(|c| c.0);
    ZEROS.iter().find_map(real).unwrap_or(column)
}
/// The name of a column, if this is one column and nothing else. Between its quotes, a name
/// can have a space: `"a"."edit code"`.
fn alone(column: &str) -> Option<&str> {
    last(column).filter(|_| column.split('"').step_by(2).all(|s| !s.contains([' ', '('])))
}
/// The name of a column, without that of its table.
fn last(column: &str) -> Option<&str> {
    column.strip_suffix('"')?.rsplit('"').next()
}
/// `v_user.c_id` in its two parts.
fn field(given: &str) -> Option<(&str, &str)> {
    given.trim_start_matches('(').strip_prefix("v_")?.split_once('.')
}
/// Whether the first parenthesis is closed by the last one.
fn closes(cond: &str) -> bool {
    end(&cond[1..]) == cond.len() - 2
}
/// Where the parenthesis ends that this is in.
fn end(inside: &str) -> usize {
    let (mut depth, mut quote) = (0, None);
    for (i, c) in inside.char_indices() {
        match (quote, c) {
            (None, '\'' | '"' | '`') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '(') => depth += 1,
            (None, ')') if depth == 0 => return i,
            (None, ')') => depth -= 1,
            _ => {}
        }
    }
    inside.len()
}
fn split<'c>(cond: &'c str, word: &str) -> Vec<&'c str> {
    let (mut out, mut rest) = (vec![], cond);
    while let Some(at) = top(rest, word) {
        out.push(&rest[..at]);
        rest = &rest[at + word.len()..];
    }
    out.push(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze, Source};

    const PROGRAM: &str = r#"
settings { shop_db: SecretKey }
database far mysql settings.shop_db
enum Stage in any order { Draft, Out }
table User { email: Email unique password: Password staff: Bool = false }
table Paper owned by owner { owner: Id<User> cascade title: Text max 99 public: Bool = false stage: Stage = Stage.Draft code: Text max 60 unique folder: Id<Folder>? cascade
  read .owner, .title, .public, .folder by everyone where .public
  read .owner, .title, .public, .folder by everyone where .stage == Stage.Out
  read .owner, .title, .public, .folder by User where .staff
  read .owner by everyone where .folder == none
  read, change .title by .code
  read .owner, .title, .public, .folder by Share.person
  read .owner, .title, .public, .folder by .folder }
table Share owned by paper { paper: Id<Paper> cascade person: Id<User> cascade unique .paper, .person }
table Folder owned by owner { owner: Id<User> cascade name: Text max 40 }
table Order existing "orders" in far owned by who { who: Id<User> n: Int index .who index .n
  read by .who
  read by everyone where .n in [1, 2] }
route GET "/login" access public { return not_found() }
route GET "/a" access public(visitor) uses db.read { return json([p.title for p in db.all(Paper for visitor order .id limit 10)]) }
route GET "/b/{id: Id<Paper>}" access public(visitor) query { code: Text max 60 } uses db.read { return json(db.one(Paper for visitor with query.code where .id == id)?.title) }
route GET "/c" access signed_in(user) uses db.read { return json([o.n for o in db.all(Order where .who == user.id order .id limit 10)]) }
route POST "/e/{id: Id<Paper>}" access signed_in(user) uses db.read, db.write {
  let p = db.one(Paper for user to change where .id == id lock)?
  db.update(Paper for user where .id == p.id set .title = p.title.upper())
  return json(db.delete(Order for user where .n == 1))
}
fn count(user: SignedIn, f: Folder) -> Int uses db.read { return db.count(Paper for user where .folder == f.id) + db.count(Order for user) }
route POST "/n" access signed_in(user) form { t: Text max 99 } uses db.write, random { return json(db.insert(Paper { owner: user.id, title: form.t, code: random.token() }) != none) }
route GET "/f/{id: Id<Folder>}" access signed_in(user) uses db.read { let f = db.one(Folder for user where .id == id)? return json(count(user, f)) }
route GET "/g/{id: Id<Folder>}" access signed_in(user) uses db.read { let f = db.one(Folder where .owner == user.id and .id == id)? return json(f.name) }
"#;
    fn made() -> (Program, String) {
        let s = Source::new(PROGRAM.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, made, all) = analyze(&s);
        assert!(all.is_empty(), "{all:?}");
        (p, made.rust)
    }
    /// What a line of a table of another program looks like in a query, in Postgres and in MySQL.
    /// Each program is right, and is not any more once that condition says something else.
    #[test]
    fn reads_the_lines_of_tables_of_others() {
        let far = "settings { there_db: SecretKey }\ndatabase there mysql settings.there_db\n";
        let start = "table User { email: Email unique password: Password }\nenum S { Open, Hidden }\n";
        let paper = |there: &str, line: &str| format!("table Paper existing \"papers\"{there} owned by owner {{ owner: Id<User> title: Text max 120 public: Bool = false state: S name: Text max 9 as \"the name\" day: Date? at: Time?\n  read by everyone where {line} }}\nroute GET \"/p/{{id: Id<Paper>}}\" access public uses db.read {{ return json(db.one(Paper for everyone where .id == id)?.title) }}\n");
        let twin = |there: &str, line: &str| format!("table A existing \"a\"{there} {{ id: Int code: Text max 60 unique }}\ntable B existing \"b\"{there} {{ id: Int to_a: Id<A>? flag: Bool\n  delete by signed_in where .to_a {line} none }}\nroute POST \"/q\" access public(visitor) form {{ c: Id<A> }} uses db.write {{ return json(db.delete(B for visitor where .to_a == form.c and .flag)) }}\n");
        let (pg, my) = (|line: &str| format!("{start}{}", paper("", line)), |line: &str| format!("{far}{start}{}", paper(" in there", line)));
        for (text, wrong) in [
            (pg(".public"), &[(r#"\"papers\".\"public\"::boolean"#, r#"\"papers\".\"title\"::text"#), (r#"AND \"papers\".\"public\"::boolean"#, r#"AND NOT \"papers\".\"public\"::boolean"#), (r#"\"public\"::boolean"#, r#"\"public\"::boolean or true"#)][..]),
            (pg("not .public"), &[(r#"(NOT \"papers\".\"public\"::boolean)"#, r#"\"papers\".\"public\"::boolean"#)]),
            (pg(".day != none"), &[(r#"\"day\"::date IS NOT NULL"#, r#"\"day\"::date IS NULL"#), (r#"\"day\"::date IS NOT NULL"#, r#"\"day\"::date::text IS NOT NULL OR true"#)]),
            (pg(".at == none"), &[("IS NULL", "IS NOT NULL")]),
            (pg(".name != \"x\""), &[(r#"\"the name\" <> $2"#, r#"\"the name\" = $2"#), ("rt::loose(cx, p2)", "rt::loose(cx, p1)"), (r#"\"the name\" <> $2"#, r#"\"the name\" <> $1"#)]),
            (pg(".state == S.Open"), &[(r#"\"state\" = $2"#, r#"\"state\" <> $2"#), ("E_S::V_Open", "E_S::V_Hidden")]),
            (my(".day != none"), &[("> '0000-00-00'", ">= '0000-00-00'"), ("> '0000-00-00'", "> '0000-00-00' OR true"), (r#"\"day\" > '0000-00-00'"#, r#"\"at\" > '0000-00-00'"#)]),
            (my(".at == none"), &[("IS NULL OR", "IS NOT NULL OR"), ("= '0000-00-00 00:00:00'", "> '0000-00-00 00:00:00'"), ("= '0000-00-00 00:00:00'", "<> '0000-00-00 00:00:01'")]),
            (my("not (.day == none)"), &[("(NOT (", "((")]),
            (my(".state != S.Hidden"), &[(r#"(NOT (\"papers\".\"state\" = "#, r#"((\"papers\".\"state\" = "#), ("E_S::V_Hidden", "E_S::V_Open")]),
            (my(".name != \"x\""), &[(r#"(NOT (\"papers\".\"the name\" = "#, r#"((\"papers\".\"the name\" = "#), (r#"CONVERT(\"papers\".\"the name\" "#, r#"CONVERT(\"papers\".\"title\" "#), (r#"AS BINARY) <=> "), Part::Value(1)"#, r#"AS BINARY) <=> "), Part::Value(0)"#), (r#"(NOT (\"papers\".\"the name\" = "#, r#"(NOT (\"papers\".\"title\" = "#)]),
            (format!("{far}{start}{}", twin(" in there", "!=")), &[(r#"\"to_a\" = "#, r#"\"to_a\" <> "#), (r#"Part::Value(0), Part::Sql(" IS NOT NULL)")"#, r#"Part::Value(1), Part::Sql(" IS NOT NULL)")"#), (r#"(\"to_a\" = "), Part::Value(0), Part::Sql(") AND "#, r#"(\"to_a\" = "), Part::Value(0), Part::Sql(") OR "#)]),
            (format!("{start}{}", twin("", "==")), &[(r#"\"to_a\" = $1"#, r#"\"to_a\" <> $1"#), (r#"(\"to_a\" = $1::bigint) AND"#, r#"(\"to_a\" = $1::bigint) OR"#), ("($1::bigint::bigint IS NULL)", "($2::bigint IS NULL)")]),
        ] {
            let s = Source::new(text.clone(), vec![("a.opl".into(), 0)], ".".into());
            let (p, made, all) = analyze(&s);
            assert!(all.is_empty(), "{text}: {all:?}");
            for (from, to) in wrong {
                let line = made.rust.lines().find(|l| l.starts_with("static Q") && l.contains(from) || !l.starts_with("static ") && from.starts_with("rt::") && l.contains(from) || from.starts_with("E_S") && l.contains(from) && l.contains("let p")).unwrap_or_else(|| panic!("{from} is not in {}", made.rust.lines().filter(|l| l.starts_with("static Q") || l.contains("let p")).collect::<Vec<_>>().join("\n")));
                assert_ne!(check(&made.rust.replace(line, &line.replacen(from, to, 1)), &p), vec![], "{text}: {from} -> {to}");
            }
        }
    }
    /// The one who knows the code may do it, also when its column has a space in its name.
    #[test]
    fn a_name_can_have_a_space() {
        let text = "table User { email: Email unique password: Password }\ntable Sheet owned by who { who: Id<User> cascade title: Text max 90 edit: Text max 60 unique as \"edit code\"\n  read, delete by .edit }\nroute POST \"/s\" form { code: Text max 60 } access public uses db.write { db.delete(Sheet with form.code where .edit == form.code) return redirect(\"/s\") }\nroute GET \"/s\" access public { return plain_text(\"x\") }\nroute POST \"/new\" access signed_in(user) uses db.write, random { if let new = db.insert(Sheet { who: user.id, title: \"t\", edit: random.token() }) { return json(new.id) } return not_found() }\n";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, made, all) = analyze(&s);
        assert!(all.is_empty(), "{all:?}");
        assert_ne!(check(&made.rust.replace(r#"(\"edit code\" = $1"#, r#"(\"title\" = $1"#), &p), vec![]);
    }
    /// Takes a condition out of each query, and gives each somebody else's id, and this sees all of it.
    #[test]
    fn sees_what_is_missing() {
        let (p, rust) = made();
        assert_eq!(check(&rust, &p), vec![]);
        let mut tried = 0;
        for line in rust.lines().filter(|l| l.starts_with("static Q") && l.contains(" WHERE ") && !l.contains("op_session")) {
            // For someone from `User where .staff`, there is nothing to ask.
            let id = line["static ".len()..].split(':').next().unwrap();
            if rust.contains(&format!("if v_user.c_staff {{ cx.count(&{id},")) {
                continue;
            }
            // Without any condition, with one that says nothing, and with one that is only another way in.
            let (head, _) = line.split_once(" WHERE ").unwrap();
            let end = if line.contains("parts: &[") { "\"), ] };" } else { "\", reads: &[], writes: &[] };" };
            for wrong in [format!("{head}{end}"), format!("{head} WHERE (\\\"id\\\" > 0) AND \\\"title\\\" <> 'x AND public'{end}"), line.replacen(" WHERE ", " WHERE \\\"id\\\" > 0 OR ", 1)] {
                tried += 1;
                assert_ne!(check(&rust.replace(line, &wrong), &p), vec![], "{wrong}");
            }
        }
        assert!(tried >= 27, "{tried}");
        for (from, to) in [("(cx, v_user.c_id)", "(cx, v_form.c_id)"), ("(cx, v_visitor.map(|u| u.c_id))", "(cx, v_id)"), (">= 16", ">= 1"), ("cx.session(", "cx.anyone(")] {
            assert!(rust.contains(from), "{from}");
            assert_ne!(check(&rust.replace(from, to), &p), vec![], "{from}");
        }
    }
    /// Everything that once hid a query without a condition. Each program is right, and is not
    /// any more once the condition of its line is taken out of the finished query, or changed.
    #[test]
    fn nothing_hides_a_query() {
        let tables = r#"
table User { email: Email unique password: Password staff: Bool = false name: Text max 9 = "" read .name by signed_in }
table Paper { owner: Id<User> cascade title: Text max 99 state: Text max 20 = "draft" n: Int = 0
  index .state, .id index .title, .id
  read, change .title, delete by .owner
  read by everyone where 7 < .n
  read by everyone where .state == "rev_2 cx.a"
  read .state by signed_in }
table NewsPaper owned by owner { owner: Id<User> cascade title: Text max 99 read by everyone where .title == "x" }
type In { name: Text max 9 }
route GET "/login" access public { return not_found() }
"#;
        let all = "db.all(Paper for everyone order .id limit 10)";
        let named = |more: &str| all.replace(" order", &format!(" where {more} order"));
        let ends = "return json([p.title for p in all]) }";
        let get = |before: &str, query: &str| {
            let (takes, log) = (if before.contains("query.") { "query { x: Int min 0 max 3 }" } else { "" }, if before.contains("log.") { ", log" } else { "" });
            format!("route GET \"/a\" access public {takes} uses db.read{log} {{ {before} let all = {query} {ends}")
        };
        for (name, code) in [
            ("alone", get("", all)),
            ("after an if", get("if query.x == 1 { return not_found() }", all)),
            ("after a loop", get("for i in range(0, query.x) { log.info(\"{i}\") }", all)),
            ("in a job", format!("job tell(me: SignedIn) uses db.read, log {{ for p in {all} {{ log.info(p.title) }} }}\nroute POST \"/a\" access signed_in(user) uses jobs {{ jobs.start(tell(user)) return redirect(\"/login\") }}")),
            ("in a comment", get("// not Paper any_owner\n", all)),
            ("of another table", get("let news = db.all(NewsPaper any_owner order .id limit 9) log.info(\"{news.len()}\")", all)),
            ("in an if about something else", format!("route GET \"/a\" access signed_in(user) uses db.read {{ if user.name != \"x\" {{ let all = {all} {ends} return not_found() }}")),
            ("with another condition", get("", &named(".state != \"zzz\""))),
            ("with the same one the other way around", get("", &named("not (.state == \"rev_2 cx.a\")"))),
            ("with a condition of another table", get("", &named(".title == \"x\""))),
            ("with what was sent", format!("route POST \"/a\" access public form In uses db.read {{ let r = form let all = {} {ends}", named(".title == r.name"))),
            ("with everyone else", format!("route GET \"/a\" access signed_in(user) uses db.read {{ let all = {} {ends}", named("not (.owner == user.id)"))),
        ] {
            let text = format!("{tables}{code}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, made, all) = analyze(&s);
            assert!(all.is_empty(), "{name}: {all:?}");
            let line = made.rust.lines().find(|l| l.starts_with("static Q") && l.contains("FROM \\\"paper\\\" WHERE")).unwrap_or_else(|| panic!("{name}"));
            // The condition of the line, with the table before the column. Others are of the program.
            let at = line.find("(\\\"paper\\\".\\\"state\\\" = $").unwrap_or_else(|| panic!("{name}: {line}"));
            let end = at + line[at..].find(')').unwrap() + 1;
            for wrong in ["(true)".to_owned(), line[at..end].replace(" = ", " <> ")] {
                let damaged = format!("{}{wrong}{}", &line[..at], &line[end..]);
                assert_ne!(check(&made.rust.replace(line, &damaged), &p), vec![], "{name}: {damaged}");
            }
        }
    }
    /// A line without a condition is only about what it names, and only for who it names.
    #[test]
    fn an_open_line_is_not_the_whole_table() {
        for (line, open) in [("read .title by everyone", true), ("read .state by everyone read .title by everyone", true), ("read by everyone", true), ("read .state by everyone", false), ("change .title by everyone", true), ("read .title by signed_in", false)] {
            // Next to one that lets the owner read all of it, so the compiler asks for the owner.
            let text = format!("table User {{ email: Email unique password: Password }}\ntable Paper {{ owner: Id<User> cascade title: Text max 99 state: Text max 9 index .owner, .id\n read by .owner\n {line} }}\nroute GET \"/login\" access public {{ return not_found() }}\nroute GET \"/a\" access signed_in(user) uses db.read {{ return json([p.title for p in db.all(Paper where .owner == user.id order .id limit 9)]) }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, made, all) = analyze(&s);
            assert!(all.is_empty(), "{line}: {all:?}");
            let gone = made.rust.replace(" WHERE (\\\"owner\\\" = $1::bigint)", "").replace("cx.session(", "cx.anyone(");
            assert_ne!(gone, made.rust);
            assert_eq!(check(&gone, &p).is_empty(), open, "{line}");
        }
    }
    /// An `if` of the program, or an `any_owner` somewhere else, says nothing about a query.
    #[test]
    fn what_stands_around_it_does_not_excuse_it() {
        let tables = r#"
table User { email: Email unique password: Password staff: Bool = false }
table Folder { owner: Id<User> cascade name: Text max 9 read by .owner read by User where .staff }
table Paper { owner: Id<User> cascade title: Text max 99 folder: Id<Folder>? index .owner, .id read by .owner read by .folder }
table Diary { owner: Id<User> cascade title: Text max 99 index .owner, .id index .title read by .owner }
route GET "/login" access public { return not_found() }
"#;
        for (seen, table, cond, before) in [
            (true, "Diary", "user.id != user.id", ""),
            (true, "Diary", "user.staff", ""),
            (true, "Diary", "not user.staff", ""),
            (true, "Paper", "not user.staff", ""),
            (true, "Paper", "not (user.id == user.id and user.staff)", ""),
            (true, "Paper", "user.staff == false", ""),
            // There, a line lets them.
            (false, "Paper", "user.staff", ""),
            (false, "Paper", "not (not user.staff)", ""),
            (true, "Diary", "user.id == user.id", "if db.count(Diary any_owner where .title == \"x\") == 7 { return not_found() }"),
            (true, "Diary", "user.id == user.id", "db.delete(Paper any_owner where true)"),
        ] {
            let writes = if before.contains("delete") { ", db.write" } else { "" };
            let method = if writes.is_empty() { "GET" } else { "POST" };
            let text = format!("{tables}route {method} \"/a\" access signed_in(user) uses db.read{writes} {{ {before} if {cond} {{ return json([p.title for p in db.all({table} where .owner == user.id order .id limit 9)]) }} return not_found() }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, made, all) = analyze(&s);
            assert!(all.is_empty(), "{table}, {cond}: {all:?}");
            let gone = made.rust.replace(" WHERE (\\\"owner\\\" = $1::bigint)", "");
            assert_ne!(gone, made.rust, "{table}, {cond}");
            assert_eq!(!check(&gone, &p).is_empty(), seen, "{table}, {cond}, {before}");
        }
    }
    /// `and` binds before `or`, and quotes and parentheses are no words.
    #[test]
    fn reads_conditions() {
        assert_eq!(split("a AND (b AND c) AND 'x AND y'", " AND "), ["a", "(b AND c)", "'x AND y'"]);
        assert!(closes("((a) OR (b))") && !closes("(a) OR (b)"));
        assert_eq!(about("SELECT \"a FROM b\", (SELECT 1 FROM x), op_1.\"c\" FROM \"t\" WHERE a = 1 ORDER BY b"), Some(About { table: "\"t\"", does: May::Read, cols: vec!["a FROM b"], cond: "a = 1" }));
        assert_eq!(about("UPDATE \"s\".\"t\" SET \"a\" = 1"), Some(About { table: "\"s\".\"t\"", does: May::Change, cols: vec!["a"], cond: "" }));
        let new = about("WITH changed AS (UPDATE \"user\" SET \"password\" = $1 WHERE id = $2 RETURNING id), x AS (DELETE FROM y) SELECT count(*) FROM changed").unwrap();
        assert_eq!((new.table, new.cond), ("\"user\"", "id = $2"));
        assert_eq!(words(r#"f("cx.v_a \" v_b", v_c.d)"#).collect::<Vec<_>>(), ["f", "v_c", "d"]);
        assert_eq!(equal("\"a\".\"code\" = $12::text"), Some(("code", "$12")));
        assert_eq!(about("INSERT INTO \"t\" VALUES (1)"), None);
    }
}
