//! The queries of a program, and which columns each one loads: only those that a
//! route has a use for that gets to it. What a route uses is read from the Rust that
//! was made for it, so nothing that it needs can be left out by mistake.

use super::*;

/// Stands in a query for the columns of the rows that it gives.
pub(crate) const COLUMNS: &str = "\u{1}";

/// A query that a program asks.
pub(super) struct Asked<'p> {
    pub sql: String,
    /// Of which table it gives rows, and what stands before each of their columns.
    rows: Option<(&'p Table, String)>,
    /// Which of the other databases it is for, if it is not for ours.
    pub away: Option<usize>,
    /// Who gets which column of the rows, if not only people with a right to it.
    pub sight: Vec<(&'p str, Sight)>,
}
/// What the Rust for a route or a function has in it.
#[derive(Default)]
pub(super) struct Body {
    /// Fields of anything, by their names.
    fields: BTreeSet<String>,
    /// Records that go out as they are, or are compared as a whole.
    whole: BTreeSet<String>,
    calls: BTreeSet<String>,
    /// Queries that give rows.
    loads: BTreeSet<usize>,
    /// Columns that queries put in other types, or calculate with.
    pub given: BTreeSet<(String, String, Sight)>,
}
impl Body {
    fn read(rust: &str) -> Body {
        let mut body = Body::default();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let mut rest = rust;
        while let Some(at) = rest.find(word) {
            let end = rest[at..].find(|c| !word(c)).map_or(rest.len(), |n| at + n);
            let name = &rest[at..end];
            if let Some(field) = name.strip_prefix("c_").filter(|_| rest[..at].ends_with('.')) {
                body.fields.insert(field.into());
            } else if let Some(called) = name.strip_prefix("f_") {
                body.calls.insert(called.into());
            } else if let Some(n) = name.strip_prefix('R').and_then(|n| n.parse().ok()) {
                body.loads.insert(n);
            }
            rest = &rest[end..];
        }
        body
    }
    fn add(&mut self, other: &Body) {
        self.fields.extend(other.fields.iter().cloned());
        self.whole.extend(other.whole.iter().cloned());
        self.loads.extend(&other.loads);
        self.given.extend(other.given.iter().cloned());
    }
}
/// Where the Rust that comes next belongs.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Place {
    Route(usize),
    Func(String),
    Test(usize),
}

impl<'p> Gen<'p> {
    /// Adds a query for our database, and gives its number. The same one twice is one.
    pub fn query(&mut self, sql: String) -> usize {
        self.query_in(None, sql)
    }
    /// The same for one of the other databases.
    pub fn query_in(&mut self, away: Option<usize>, sql: String) -> usize {
        self.put_query(sql, None, away)
    }
    /// The same for one that gives rows of a table: `COLUMNS` stands for these, and
    /// `before` for what comes before each of them. In the Rust for it, `R5` reads
    /// the rows of query 5.
    pub fn rows_of(&mut self, sql: String, t: &'p Table, before: &str) -> usize {
        self.put_query(sql, Some((t, before.into())), self.p.away(t))
    }
    fn put_query(&mut self, sql: String, rows: Option<(&'p Table, String)>, away: Option<usize>) -> usize {
        // Two routes can need other columns of the same row.
        let by = rows.as_ref().and(self.here.clone());
        *self.numbers.entry((sql.clone(), by, away)).or_insert_with(|| {
            self.queries.push(Asked { sql, rows, away, sight: vec![] });
            self.queries.len() - 1
        })
    }

    pub fn saw(&mut self, id: usize, sight: &[(&'p str, Sight)]) {
        self.queries[id].sight.extend(sight);
    }

    /// Everything that a record of this type has in it, also deep inside.
    fn records(&self, t: &Ty) -> HashSet<String> {
        let mut found = HashSet::new();
        self.part(t, &mut found, &|_| None);
        found
    }
    /// Values of this type go out as JSON, or are compared, with all that is in them.
    pub(super) fn as_a_whole(&mut self, t: &Ty, json: bool) {
        let all = self.records(t);
        if let Some(body) = self.here.clone().map(|h| self.bodies.entry(h).or_default()) {
            body.whole.extend(all.iter().cloned());
        }
        if json { &mut self.sent } else { &mut self.compared }.extend(all);
    }
    /// Whether the Rust for this record says how to compare it, or how to write it as
    /// JSON. If there is a row of a table in it, only when something needs that:
    /// without it, Rust itself refuses what `as_a_whole` was not told about.
    pub(super) fn needs_whole(&self, name: &str, json: bool) -> bool {
        let rows = |n: &String| self.table(n).is_some_and(|t| t.stored);
        if json { &self.sent } else { &self.compared }.contains(name) || !self.records(&Ty::Row(name.into())).iter().any(rows)
    }

    /// Keeps what a route or a function uses, once its Rust is there.
    pub(super) fn done(&mut self, rust: &str) {
        let Some(here) = self.here.take() else { return };
        let body = self.bodies.entry(here).or_default();
        let (whole, given) = (std::mem::take(&mut body.whole), std::mem::take(&mut body.given));
        *body = Body { whole, given, ..Body::read(rust) };
    }

    /// The tables that pages which change by themselves can show, by their names. None
    /// if there is no such page.
    pub(super) fn watched(&self) -> Vec<&'p Table> {
        self.p.tables.iter().filter(|t| self.live && t.stored && t.place.is_none()).collect()
    }
    /// Which of those a query reads and changes, as Rust. Better one too many than one
    /// too few, or a page would go on showing what is gone.
    fn touches(&self, sql: &str, all: &[&'p Table]) -> String {
        let has = |t: &Table, before: &str| sql.contains(&format!("{before}{}", t.sql()));
        let mut writes: BTreeSet<usize> = (0..all.len()).filter(|n| ["INSERT INTO ", "UPDATE ", "DELETE FROM "].iter().any(|w| has(all[*n], w))).collect();
        // Rows that belong to one that is deleted go too. In tables of other programs,
        // only the database knows whether they do.
        let mut gone: Vec<usize> = (0..all.len()).filter(|n| has(all[*n], "DELETE FROM ")).collect();
        while let Some(n) = gone.pop() {
            let points = |t: &Table| t.cols.iter().any(|c| (c.cascade || t.theirs) && *bare(&c.ty) == Ty::Id(all[n].name.clone()));
            gone.extend((0..all.len()).filter(|i| points(all[*i])).filter(|i| writes.insert(*i)));
        }
        let reads: Vec<usize> = (0..all.len()).filter(|n| has(all[*n], "")).collect();
        format!("reads: &{reads:?}, writes: &{writes:?}").replace('{', "[").replace('}', "]")
    }

    /// Writes the queries, and what reads their rows. Gives what each route gets that
    /// is not only for some people.
    pub(super) fn loads(&mut self, out: &mut String) -> Vec<Seen> {
        let mut bodies = std::mem::take(&mut self.bodies);
        // What a function uses, with what the ones use that it calls. Those come first.
        let mut funcs: HashMap<&str, Body> = HashMap::new();
        let with = |mut body: Body, funcs: &HashMap<&str, Body>| {
            let calls = std::mem::take(&mut body.calls);
            calls.iter().filter_map(|c| funcs.get(c.as_str())).for_each(|f| body.add(f));
            body
        };
        // Nobody calls a job. It runs by itself, like a route.
        let mut jobs = vec![];
        for f in &self.ordered {
            if let Some(body) = bodies.remove(&Place::Func(f.name.clone())) {
                let body = with(body, &funcs);
                if f.job.is_some() { jobs.push(body) } else { _ = funcs.insert(&f.name, body) }
            }
        }
        let mut needs: HashMap<usize, (BTreeSet<String>, bool)> = HashMap::new();
        let mut seen: BTreeSet<(usize, String, String, Sight)> = BTreeSet::new();
        let routes = bodies.into_iter().map(|(at, b)| (if let Place::Route(i) = at { Some(i) } else { None }, with(b, &funcs)));
        for (route, body) in routes.chain(jobs.into_iter().map(|b| (None, b))) {
            if let Some(i) = route {
                seen.extend(body.given.iter().map(|(t, c, by)| (i, t.clone(), c.clone(), *by)));
            }
            for n in &body.loads {
                let Some((t, _)) = &self.queries[*n].rows else { continue };
                let need = needs.entry(*n).or_default();
                need.0.extend(t.cols.iter().filter(|c| body.fields.contains(&c.name)).map(|c| c.name.clone()));
                need.1 |= body.whole.contains(&t.name);
                if let Some(i) = route {
                    let used = self.queries[*n].sight.iter().filter(|(c, _)| body.whole.contains(&t.name) || body.fields.contains(*c));
                    seen.extend(used.map(|(c, by)| (i, t.name.clone(), c.to_string(), *by)));
                }
            }
        }
        // Where something has the same text, it is the same query for the database.
        let (mut first, mut readers) = (HashMap::new(), BTreeMap::new());
        let (none, watched) = ((BTreeSet::new(), false), self.watched());
        for (i, Asked { sql, rows, away, .. }) in self.queries.iter().enumerate() {
            let mut sql = sql.clone();
            if let Some((t, before)) = rows {
                let (some, all) = needs.get(&i).unwrap_or(&none);
                let used: Vec<bool> = t.cols.iter().map(|c| *all || some.contains(&c.name)).collect();
                sql = sql.replace(COLUMNS, &sql::columns(self.p, t, before, &used));
                let made = readers.len();
                let (reader, _) = readers.entry((t.name.as_str(), used)).or_insert((made, t));
                _ = writeln!(out, "use self::row_{}_{reader} as R{i};", t.name);
            }
            debug_assert!(!sql.contains(sql::MARKS), "What stands for something else is still in here: {sql}");
            let id = first.entry((*away, sql.clone())).or_insert(i);
            _ = match away {
                None => writeln!(out, "static Q{i}: Query = Query {{ id: {id}, sql: {sql:?}, {} }};", self.touches(&sql, &watched)),
                Some(_) => writeln!(out, "static Q{i}: Ask = Ask {{ id: {id}, parts: &[{}] }};", sql::parts(&sql)),
            };
        }
        for ((name, used), (n, t)) in &readers {
            _ = writeln!(out, "{}", row(&format!("row_{name}_{n}"), name, &sql::reads(t, used), sql::Home::of(t)));
        }
        // The same type can get rows from here and from there.
        for t in &self.p.tables {
            let near = if self.strange.contains(&t.name) { sql::Home::Theirs } else { sql::Home::Ours };
            for (all, home) in [(&self.grouped, near), (&self.far, sql::Home::Away)] {
                if all.contains(&t.name) {
                    let reads: String = t.cols.iter().enumerate().map(|(i, c)| format!("c_{}: {}, ", c.name, sql::read_into(t, c, i, home))).collect();
                    let name = format!("{}_{}", if home == sql::Home::Away { "far" } else { "row" }, t.name);
                    _ = writeln!(out, "{}", row(&name, &t.name, &reads, home));
                }
            }
        }
        seen.into_iter().map(|(route, table, col, by)| Seen { route, table, col, by }).collect()
    }
    /// Keeps which columns a query puts in another type, or calculates with.
    pub(crate) fn gives(&mut self, t: &'p Table, q: &'p Query) {
        let (Some(base), Some(here)) = (self.sight(t, q, None), self.here.clone()) else { return };
        let mut all = vec![];
        for e in q.of.iter().chain(q.fields.iter().map(|f| &f.2)) {
            // Of `.author.name`, they get the name, and not who that is.
            let mut only_way = vec![];
            crate::walk::expr(e, &mut |e| if let E::Field(on, ..) = &e.k { only_way.push(on.s) });
            crate::walk::expr(e, &mut |e| if let Some((on, c)) = self.leads_to(t, e).filter(|_| !only_way.contains(&e.s)) {
                if let Some(by) = self.sight(on, q, Some(&c.name)).filter(|_| !hidden(bare(&c.ty))) {
                    let by = Sight { anyone: by.anyone && base.anyone, code: by.code || base.code, loose: by.loose && base.loose };
                    all.push((on.name.clone(), c.name.clone(), by));
                }
            });
        }
        self.bodies.entry(here).or_default().given.extend(all);
    }
    /// The column that `.author.name` ends at, and its table.
    fn leads_to(&self, t: &'p Table, e: &Expr) -> Option<(&'p Table, &'p Column)> {
        let (on, n) = match &e.k {
            E::Col(n) => (t, n),
            E::Field(on, n, _) => match bare(&self.leads_to(t, on)?.1.ty) {
                Ty::Id(to) => (self.table(to)?, n),
                _ => return None,
            },
            _ => return None,
        };
        on.cols.iter().find(|c| c.name == *n).map(|c| (on, c))
    }
}
/// The function that makes a record of what the database gives.
fn row(name: &str, of: &str, reads: &str, home: sql::Home) -> String {
    let from = if home == sql::Home::Away { "FarRow<'_>" } else { "DbRow" };
    format!("fn {name}<'a>(a: &'a Bump, r: &{from}) -> Result<T_{of}<'a>, Stop> {{ Ok(T_{of} {{ _p: PhantomData, {reads}}}) }}")
}
