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
    /// Fields by their names, each with the record that it is one of. Without that, it can
    /// be one of any.
    fields: BTreeSet<(Option<String>, String)>,
    /// Records that go out as they are, or are compared as a whole.
    whole: BTreeSet<String>,
    calls: BTreeSet<String>,
    /// Queries that give rows.
    loads: BTreeSet<usize>,
    /// All of its queries, but for the one that finds out who is signed in.
    asks: BTreeSet<usize>,
    /// Whether it answers with a file.
    files: bool,
    /// Whether it asks for the time. A rule of a table can do that too, without a word of it
    /// in the route.
    clock: bool,
    /// Columns that queries put in other types, or calculate with.
    pub given: BTreeSet<(String, String, Sight)>,
}
/// Puts behind a field in the Rust which record it is one of. `unmarked` takes that out again.
pub(super) fn of(record: &str) -> String {
    format!("\u{2}{record}\u{3}")
}
pub(crate) fn unmarked(rust: &str) -> String {
    let mut parts = rust.split('\u{2}');
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |all, p| all + p.split_once('\u{3}').map_or(p, |p| p.1))
}
impl Body {
    fn uses(&self, t: &str, col: &str) -> bool {
        [None, Some(t.to_string())].into_iter().any(|of| self.fields.contains(&(of, col.into())))
    }
    fn read(rust: &str) -> Body {
        let mut body = Body::default();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let (mut rest, mut before) = (rust, "");
        while let Some(at) = rest.find(word) {
            let end = rest[at..].find(|c| !word(c)).map_or(rest.len(), |n| at + n);
            let name = &rest[at..end];
            if let Some(field) = name.strip_prefix("c_").filter(|_| rest[..at].ends_with('.')) {
                let of = rest[end..].strip_prefix('\u{2}').and_then(|r| r.split_once('\u{3}'));
                body.fields.insert((of.map(|r| r.0.into()), field.into()));
                if let Some((_, after)) = of {
                    (before, rest) = (name, after);
                    continue;
                }
            } else if let Some(called) = name.strip_prefix("f_") {
                body.calls.insert(called.into());
            } else if let Some(n) = name.strip_prefix('R').and_then(|n| n.parse().ok()) {
                body.loads.insert(n);
            } else if let Some(n) = name.strip_prefix('Q').and_then(|n| n.parse().ok()) {
                if !["session", "shows"].contains(&before) {
                    body.asks.insert(n);
                }
            }
            body.files |= name == "file" && before == "cx";
            body.clock |= name == "now" && before == "rt";
            before = name;
            rest = &rest[end..];
        }
        body
    }
    fn add(&mut self, other: &Body) {
        self.fields.extend(other.fields.iter().cloned());
        self.whole.extend(other.whole.iter().cloned());
        self.loads.extend(&other.loads);
        self.asks.extend(&other.asks);
        self.files |= other.files;
        self.clock |= other.clock;
        self.given.extend(other.given.iter().cloned());
    }
}
/// Where the Rust that comes next belongs.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Place {
    Route(usize),
    Func(String),
    Test(usize),
    First,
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

    /// Whether the server could keep what a route answers, and give it to others too, as
    /// far as the program says that. None if this is no question: only for a page that
    /// anyone may open, and that comes out of the database, there is something to win.
    pub(super) fn keeps(r: &Route) -> Option<Result<(), String>> {
        let has = |n: &str| r.uses.names.iter().any(|u| u.0 == n);
        if r.method != "GET" || !matches!(r.access, Some(Access::Public(_))) || !has("db.read") {
            return None;
        }
        let other = r.uses.names.iter().find(|u| u.0 != "db.read");
        Some(other.map_or(Ok(()), |u| Err(format!("it {}", crate::explain::effect(&u.0)))))
    }
    /// The same with what its queries say. Gives the tables whose changes end that.
    fn kept(&self, r: &Route, body: &Body) -> Option<Result<Vec<String>, String>> {
        let ours = self.watched();
        let first = Self::keeps(r)?;
        let look = || {
            first?;
            if body.files {
                return Err("it answers with a file".into());
            }
            // Time goes by without a change in any table.
            if body.clock {
                return Err(format!("it {}", crate::explain::effect("clock")));
            }
            let mut all = BTreeSet::new();
            for n in &body.asks {
                let Asked { sql, away, .. } = &self.queries[*n];
                let read: Vec<&&Table> = ours.iter().filter(|t| away.is_none() && sql.contains(&t.sql())).collect();
                // Nobody says when another program changes something.
                if read.is_empty() || read.iter().any(|t| t.theirs) {
                    return Err("another program takes care of what it reads".into());
                }
                all.extend(read.iter().map(|t| t.name.clone()));
            }
            Ok(all.into_iter().collect())
        };
        Some(look())
    }

    /// The tables that pages which change by themselves can show, or whose answers the
    /// server keeps. None if there is no such page.
    pub(super) fn watched(&self) -> Vec<&'p Table> {
        self.p.tables.iter().filter(|t| (self.live || self.keeps) && t.stored && t.place.is_none()).collect()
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
        // Nobody calls a job. It runs by itself, like a route. So does a function that gives a
        // program its token: the worker calls it.
        let gives: HashSet<&str> = self.p.programs.iter().flat_map(|p| &p.env).filter_map(|(_, _, e)| if let E::Name(f) = &e.k { Some(&f[..]) } else { None }).collect();
        let mut jobs = vec![];
        for f in &self.ordered {
            if let Some(body) = bodies.remove(&Place::Func(f.name.clone())) {
                let body = with(body, &funcs);
                if gives.contains(&f.name[..]) {
                    let mut own = Body::default();
                    own.add(&body);
                    jobs.push(own);
                }
                if f.job.is_some() { jobs.push(body) } else { _ = funcs.insert(&f.name, body) }
            }
        }
        let mut needs: HashMap<usize, (BTreeSet<String>, bool)> = HashMap::new();
        let mut seen: BTreeSet<(usize, String, String, Sight)> = BTreeSet::new();
        let routes = bodies.into_iter().map(|(at, b)| (if let Place::Route(i) = at { Some(i) } else { None }, with(b, &funcs)));
        for (route, body) in routes.chain(jobs.into_iter().map(|b| (None, b))) {
            if let Some(i) = route {
                self.kept[i] = self.kept(&self.p.routes[i], &body);
                seen.extend(body.given.iter().map(|(t, c, by)| (i, t.clone(), c.clone(), *by)));
            }
            for n in &body.loads {
                let Some((t, _)) = &self.queries[*n].rows else { continue };
                let need = needs.entry(*n).or_default();
                need.0.extend(t.cols.iter().filter(|c| body.uses(&t.name, &c.name)).map(|c| c.name.clone()));
                need.1 |= body.whole.contains(&t.name);
                if let Some(i) = route {
                    let used = self.queries[*n].sight.iter().filter(|(c, _)| body.whole.contains(&t.name) || body.uses(&t.name, c));
                    seen.extend(used.map(|(c, by)| (i, t.name.clone(), c.to_string(), *by)));
                }
            }
        }
        for (i, kept) in self.kept.iter().enumerate() {
            _ = writeln!(out, "const KEEP_{i}: bool = {};", matches!(kept, Some(Ok(_))));
        }
        // Where something has the same text, it is the same query for the database.
        let (mut first, mut readers, mut ready) = (HashMap::new(), BTreeMap::new(), vec![]);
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
            let id = *first.entry((*away, sql.clone())).or_insert(i);
            let news = if away.is_none() { news::of(&sql, &watched) } else { news::News::default() };
            ready.push((id, sql, news));
        }
        let news: Vec<&news::News> = ready.iter().map(|r| &r.2).collect();
        let keys = news::keys(&news, watched.len());
        for (i, ((id, sql, news), asked)) in ready.iter().zip(&self.queries).enumerate() {
            _ = match asked.away {
                None => writeln!(out, "static Q{i}: Query = Query {{ id: {id}, sql: {sql:?}, {} }};", news.rust(&keys)),
                Some(_) => writeln!(out, "static Q{i}: Ask = Ask {{ id: {id}, parts: &[{}] }};", sql::parts(sql)),
            };
        }
        let follows: String = watched.iter().zip(keys).map(|(t, keys)| {
            let cols: Vec<&String> = t.cols.iter().map(|c| &c.name).collect();
            format!("Follow {{ name: {:?}, cols: &{cols:?}, keys: &{keys:?} }}, ", t.called())
        }).collect();
        _ = writeln!(out, "const FOLLOWS: &[Follow] = &[{follows}];");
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
