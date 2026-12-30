//! A second look at the finished program, before anything runs. It trusts nothing that the
//! compiler has worked out about rights: it only gets the text of the Rust that was made, and
//! what the tables say. For each query that reads, changes or deletes rows of a table where
//! that matters, it looks for a condition that says for whom these are:
//!
//! - a column that is compared with whoever is signed in, or with a row that was loaded before,
//! - a code that is long enough that nobody can guess it,
//! - or a condition of a line in a table, like `read by everyone where .is_public`.
//!
//! In an `and`, one side has to be like that, and in an `or`, all of them. A query without one
//! is only fine where the program itself says that it is meant for everyone.
//! It is small on purpose. What a line says exactly is for `check/rights.rs`, and this only
//! notices when nothing of that arrives in the query.
use crate::syntax::*;
use std::collections::{HashMap, HashSet};

/// Finds the queries that do not ask for whom they are, with the route or function they are in.
pub fn check(rust: &str, p: &Program, text: &str) -> Vec<(Span, String)> {
    let mut found = vec![];
    let sql: HashMap<&str, String> = rust.lines().filter_map(query).collect();
    let (near, open) = (lines(p), open(p));
    let guarded = |t: &&Table| t.name == "User" || !t.rules.is_empty() || t.owner.is_some();
    let tables: HashMap<String, &Table> = p.tables.iter().filter(|t| t.stored).filter(guarded).map(|t| (t.sql(), t)).collect();
    // Each function begins on a line of its own, and ends with a `}` on one.
    for part in rust.split("\nasync fn ").skip(1) {
        let (code, name) = (part.split("\n}\n").next().unwrap_or(part), part.split('<').next().unwrap_or_default());
        let (s, mut who, own) = if let Some(r) = name.strip_prefix("r_").and_then(|n| p.routes.get(n.parse::<usize>().ok()?)) {
            (r.s, HashSet::new(), &text[r.s.0..r.end.1])
        } else if let Some(f) = name.strip_prefix("f_").and_then(|n| p.funcs.iter().find(|f| f.name == n)) {
            let people = f.params.iter().filter(|a| matches!(&a.2, Ty::SignedIn | Ty::Opt(_)) && signed_in(&a.2)).map(|a| a.0.as_str());
            (f.s, people.collect(), &text[f.s.0..f.end.1])
        } else {
            continue;
        };
        // Who is signed in comes from the session or from a token, and from nowhere else.
        for line in code.lines().filter(|l| l.contains("cx.session(") || l.contains("cx.redeem(")) {
            who.extend(line.split("let v_").skip(1).filter_map(|l| l.split(':').next()));
            who.extend(line.split("Some(v_").skip(1).filter_map(|l| l.split(')').next()));
        }
        for (at, _) in code.match_indices("(&Q") {
            let Some((id, rest)) = code[at + 2..].split_once(", ") else { continue };
            let (Some(sql), Some(given)) = (sql.get(id), rest.strip_prefix("&[").and_then(|r| r.split(']').next())) else { continue };
            let Some((t, cond)) = about(sql).and_then(|(t, c)| Some((tables.get(t)?, c))) else { continue };
            let values = given.split(", ").map(|v| bound(&code[..at], v.trim_start_matches('&'))).collect();
            let q = Query { values, who: &who, near: &near };
            // From MySQL, a row that this request has just added is loaded by its id.
            let added = code[..at].rsplit("cx.on(").next().is_some_and(|c| c.ends_with(").one")) && code[..at].rsplit_once("cx.on(").is_some_and(|c| c.0.ends_with("rt::added("));
            if open.contains(&t.name) || added || q.asks(cond, &[]) || chosen(&code[..at], &who) || meant(own, &t.name) {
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
/// The columns that the lines of all tables look at, as the database calls them.
fn lines(p: &Program) -> HashSet<String> {
    let mut out = HashSet::new();
    for t in &p.tables {
        for e in t.rules.iter().filter_map(|r| r.when.as_ref()) {
            crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k {
                out.insert(t.column(c).to_owned());
            });
        }
    }
    out
}
/// The tables with a line that lets everyone in, or whoever may do something in another
/// one like that.
fn open(p: &Program) -> HashSet<String> {
    let mut out = HashSet::new();
    loop {
        let before = out.len();
        for t in &p.tables {
            let leads = |c: &str| t.cols.iter().any(|x| x.name == c && matches!(bare(&x.ty), Ty::Id(to) if out.contains(to)));
            if t.rules.iter().any(|r| r.when.is_none() && match &r.by { By::Everyone | By::SignedIn => true, By::Column(c, _) => leads(c), _ => false }) {
                out.insert(t.name.clone());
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
/// Which table a query is about, and its condition. Not for one that only adds a row.
fn about(sql: &str) -> Option<(&str, &str)> {
    let from = ["SELECT ", "DELETE "].iter().any(|w| sql.starts_with(w)).then(|| top(sql, " FROM ")).flatten();
    let after = from.map(|at| at + 6).or_else(|| sql.starts_with("UPDATE ").then_some(7))?;
    let rest = &sql[after..];
    let table = &rest[..rest.find([' ', ')']).unwrap_or(rest.len())];
    let Some(at) = top(rest, " WHERE ") else { return Some((table, "")) };
    let cond = &rest[at + 7..];
    let end = [" ORDER BY ", " GROUP BY ", " LIMIT ", " RETURNING ", " FOR ", " OFFSET "].iter().filter_map(|w| top(cond, w)).min();
    Some((table, &cond[..end.unwrap_or(cond.len())]))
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
    text.split_once(">(cx, ").map_or("", |t| t.1.split("); ").next().unwrap_or_default())
}
/// Whether the program picks this query by who asks: `if v_user.c_is_staff { ... }`.
fn chosen(before: &str, who: &HashSet<&str>) -> bool {
    let (mut depth, mut end) = (0, before.len());
    while let Some(at) = before[..end].rfind(['{', '}']) {
        depth += if before[at..].starts_with('}') { 1 } else { -1 };
        end = at;
        if depth < 0 {
            depth = 0;
            let start = before[..at].rfind("if ").map_or(at, |i| i + 3);
            if !before[start..at].contains(['{', '}', ';']) && who.iter().any(|w| before[start..at].contains(&format!("v_{w}.c_")) || before[start..at].contains(&format!("v_{w}.is_some_and("))) {
                return true;
            }
        }
    }
    false
}
/// Whether the route or function says itself that this goes to more people.
fn meant(own: &str, table: &str) -> bool {
    own.match_indices(table).any(|(i, _)| own[i + table.len()..].trim_start().starts_with("any_owner"))
}
struct Query<'a> {
    /// What stands for `$1`, `$2` and so on.
    values: Vec<&'a str>,
    who: &'a HashSet<&'a str>,
    near: &'a HashSet<String>,
}
impl Query<'_> {
    /// `same` has the columns that have to be equal to a value here, like `"code" = $1`.
    fn asks(&self, cond: &str, same: &[(&str, &str)]) -> bool {
        let cond = plain(cond);
        for (word, all) in [(" OR ", true), (" AND ", false)] {
            let parts = split(cond, word);
            if parts.len() > 1 {
                if all {
                    return parts.iter().all(|c| self.asks(c, same));
                }
                let more: Vec<_> = same.iter().copied().chain(parts.iter().filter_map(|c| equal(plain(c)))).collect();
                return parts.iter().any(|c| self.asks(c, &more));
            }
        }
        // `EXISTS (SELECT ... WHERE ...)` and `id = ANY(ARRAY(SELECT ... WHERE ...))` ask in there.
        if let (Some(at), false) = (cond.find("(SELECT "), cond.starts_with("NOT ")) {
            let inside = &cond[at + 1..];
            let inside = &inside[..end(inside)];
            return top(inside, " WHERE ").is_some_and(|w| self.asks(&inside[w + 7..], &[]));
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
        if !cond.contains('"') && same.iter().any(|(c, v)| self.near.contains(*c) && [":", " IS "].iter().any(|w| cond.starts_with(&format!("{v}{w}"))) && cond.contains(" IS ")) {
            return true;
        }
        let mut named = cond.split('"').skip(1).step_by(2);
        if named.any(|c| self.near.contains(c)) && cond.split('$').skip(1).all(|v| self.fixed(&format!("${v}"))) {
            return true;
        }
        let Some((a, b)) = cond.split_once(" = ").or_else(|| cond.split_once(" <=> ")) else { return false };
        if a.starts_with('$') && b.starts_with('$') {
            return [a, b].iter().any(|v| self.given(v).and_then(field).is_some_and(|f| self.who.contains(f.0)));
        }
        let (column, value) = if a.starts_with('$') { (b, a) } else { (a, b) };
        (column.contains('"') || column.ends_with(".id")) && self.given(value).is_some_and(|v| self.one_of_ours(v))
    }
    /// What this value of the query was given.
    fn given(&self, value: &str) -> Option<&str> {
        let n: usize = value.strip_prefix('$')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        self.values.get(n.checked_sub(1)?).copied().filter(|v| !v.is_empty())
    }
    /// Whether that is written in the program, as in `read by everyone where .status == Status.Open`.
    fn fixed(&self, value: &str) -> bool {
        self.given(value).is_some_and(|v| !v.contains("v_") && !v.replace("cx.arena.", "").contains("cx."))
    }
    fn one_of_ours(&self, given: &str) -> bool {
        let Some((name, column)) = field(given) else { return false };
        // A field of what someone sent is none, and all other rows were loaded by a query
        // that this has looked at.
        self.who.contains(name) || column.starts_with("c_") && !["form", "query", "body"].contains(&name)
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
    (value.strip_prefix('$')?.bytes().all(|b| b.is_ascii_digit())).then_some((last(column)?, value))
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
    /// Takes a condition out of each query, and gives each somebody else's id, and this sees all of it.
    #[test]
    fn sees_what_is_missing() {
        let (p, rust) = made();
        assert_eq!(check(&rust, &p, PROGRAM), vec![]);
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
                assert_ne!(check(&rust.replace(line, &wrong), &p, PROGRAM), vec![], "{wrong}");
            }
        }
        assert!(tried >= 27, "{tried}");
        for (from, to) in [("(cx, v_user.c_id)", "(cx, v_form.c_id)"), ("(cx, v_visitor.map(|u| u.c_id))", "(cx, v_id)"), (">= 16", ">= 1"), ("cx.session(", "cx.anyone(")] {
            assert!(rust.contains(from), "{from}");
            assert_ne!(check(&rust.replace(from, to), &p, PROGRAM), vec![], "{from}");
        }
    }
    /// `and` binds before `or`, and quotes and parentheses are no words.
    #[test]
    fn reads_conditions() {
        assert_eq!(split("a AND (b AND c) AND 'x AND y'", " AND "), ["a", "(b AND c)", "'x AND y'"]);
        assert!(closes("((a) OR (b))") && !closes("(a) OR (b)"));
        assert_eq!(about("SELECT \"a FROM b\", (SELECT 1 FROM x) FROM \"t\" WHERE a = 1 ORDER BY b"), Some(("\"t\"", "a = 1")));
        assert_eq!(about("UPDATE \"s\".\"t\" SET a = 1"), Some(("\"s\".\"t\"", "")));
        assert_eq!(equal("\"a\".\"code\" = $12::text"), Some(("code", "$12")));
        assert_eq!(about("INSERT INTO \"t\" VALUES (1)"), None);
    }
}
