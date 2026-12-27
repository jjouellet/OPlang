//! Where values come from: out of which loaded row, or out of the path of a
//! request. They are followed through names and functions, for three rules:
//!
//! - A route loads a row, works out a new value from what was in it, and saves
//!   that. What someone else saved in the meantime is gone then, and nobody
//!   notices. Or it looks whether there is still a place, and takes it, while
//!   someone else does the same.
//! - A list that gets longer each time grows without end.
//! - A secret does not come in a path, because that is written to the log.
//!
//! Each function is looked at once. What depends on what it is given waits for
//! those who call it.

use super::*;

/// How much of what went into a value is still in there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum How {
    /// The value is just that.
    Same,
    /// It was worked out with that.
    Worked,
    /// It is a list with that in it, and more.
    Grown,
}
/// Something that went into a value: a row, or one column of it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Origin<'p> {
    /// Where that is in `sources`.
    of: usize,
    col: Option<&'p str>,
    how: How,
}
type Origins<'p> = Rc<BTreeSet<Origin<'p>>>;

#[derive(Clone, Copy)]
enum Kind<'p> {
    /// Rows from the database, or the person who makes the request.
    Loaded,
    /// What a function is given there, so who calls it decides what that is.
    Given(usize),
    /// One out of many.
    OneOf(usize),
    /// What the path of a request has there, under this name.
    Path(&'p str),
}
#[derive(Clone)]
struct Source<'p> {
    kind: Kind<'p>,
    /// Where it was loaded, or where it gets its name.
    s: Span,
    table: Option<&'p str>,
    /// Whether others wait before they change it, until this request is done.
    /// `None` if whoever calls the function decides that.
    locked: Option<bool>,
    /// Whether another row was locked or changed before that, in the same way.
    held: Option<bool>,
    many: bool,
    /// What was asked for.
    q: Option<&'p Query>,
    /// Columns that had to be equal to something, and to what.
    by: Vec<(&'p str, Option<Key<'p>>)>,
    /// The row and the column that led to it, as in `.author.name`.
    link: Option<(usize, &'p str)>,
}

/// What one value is called, to see whether two are the same: `form.id`.
type Key<'p> = Vec<Word<'p>>;
#[derive(Clone, PartialEq)]
enum Word<'p> {
    /// A field, or a name that the whole route has, like `form`.
    Field(&'p str),
    Fixed(String),
    /// A name in the program, by its number.
    Name(usize),
    Row(usize),
    Given(usize),
}
/// Longer ones are not compared.
const LONGEST: usize = 12;

#[derive(Clone, Default, PartialEq)]
struct Val<'p> {
    from: Origins<'p>,
    key: Option<Key<'p>>,
    /// The column that a lookup table goes by.
    by: Option<&'p str>,
    /// Whether a lookup table has a list for each key.
    lists: bool,
    /// What a record has in each field. For a list of them only what does not
    /// come out of a row, because that is the same for each.
    fields: Option<Rc<[(&'p str, Val<'p>)]>>,
}
impl<'p> Val<'p> {
    fn of(from: Origins<'p>) -> Self {
        Val { from, ..Val::default() }
    }
    fn fixed(text: String) -> Self {
        Val { key: Some(vec![Word::Fixed(text)]), ..Val::default() }
    }
}

/// A value that an update saves.
#[derive(Clone)]
struct Save<'p> {
    t: &'p Table,
    q: &'p Query,
    col: &'p str,
    e: &'p Expr,
    path: Option<&'p Path>,
    from: Origins<'p>,
    /// Which rows it changes: columns that have to be equal to something, and
    /// whether it asks for nothing else.
    at: Rc<[(&'p str, Val<'p>)]>,
    only: bool,
    /// What decided that it gets here.
    gate: Origins<'p>,
    /// Where it says `note.views`, if the update could as well say `.views`.
    better: Option<Span>,
    /// Whether the row may have something else there by now, from this request.
    again: bool,
    /// Whether a job does it, which runs after what started it is done. What was
    /// locked there is free again by then.
    later: bool,
}
/// A row that is added, and what went into it or decided that.
#[derive(Clone)]
struct Add<'p> {
    t: &'p Table,
    s: Span,
    from: Origins<'p>,
    later: bool,
}
/// The column of an `Origin` that says whether there is such a row, or how many.
const ANY: &str = "";
/// What a function does with what it is given.
#[derive(Clone, Default)]
struct Does<'p> {
    gives: Option<Val<'p>>,
    saves: Vec<Save<'p>>,
    adds: Vec<Add<'p>>,
    /// What has to be a secret.
    secrets: Vec<Origins<'p>>,
    /// Whether it changes any rows, and whether others wait for one from then on.
    writes: bool,
    holds: bool,
}
/// What a route calls the input that it reads.
const INPUTS: [&str; 3] = ["form", "query", "body"];
/// More than that is not followed out of one function.
const MOST: usize = 100;
/// Or into one value.
const MOST_ORIGINS: usize = 60;

struct Named<'p> {
    v: Val<'p>,
    /// How many blocks it is in, and how many conditions.
    depth: usize,
    asked: usize,
    var: bool,
}
struct Flow<'a, 'p> {
    g: &'a mut Gen<'p>,
    sources: Vec<Source<'p>>,
    /// Which source or number belongs to a place in the program. A loop is looked
    /// at twice, and finds the same ones again.
    placed: HashMap<(Span, usize, usize), usize>,
    numbers: HashMap<(Span, usize), usize>,
    names: Names<'p, Named<'p>>,
    /// How many loops this is in.
    loops: usize,
    /// What the conditions around this place look at, and the ones before an `else`.
    asked: Vec<Origins<'p>>,
    /// How often the function returned so far, and what decides where it does.
    returns: usize,
    decides: Origins<'p>,
    /// The columns that were saved before, and whether a function was called that
    /// changes any rows.
    saved: Vec<(&'p str, &'p str, Span)>,
    handed: bool,
    /// Whether this is a route, and not a function that others call.
    route: bool,
    /// Whether nothing can be locked when it starts. That also goes for a job.
    fresh: bool,
    /// What the function does that is looked at now.
    does: Does<'p>,
    known: HashMap<&'p str, Rc<Does<'p>>>,
}

/// `form.id`, if `e` is no more than a fixed value, or a name and its fields.
pub(super) fn spelled(e: &Expr) -> Option<String> {
    match &e.k {
        E::Name(n) => Some(n.clone()),
        E::Int(n) => Some(n.to_string()),
        E::Str(_) => Some(format!("{:?}", literal(e)?)),
        E::Field(b, n, _) => Some(format!("{}.{n}", spelled(b)?)),
        E::Try(e) => spelled(e),
        _ => None,
    }
}

/// Whether `e` is `.tags` with something added to it.
fn adds_to(e: &Expr, col: &str) -> bool {
    let (mut at, mut adds) = (e, false);
    while let E::Call(f, _) = &at.k {
        let E::Field(on, m, _) = &f.k else { return false };
        adds |= m == "concat";
        at = on;
    }
    adds && matches!(&at.k, E::Col(c) if c == col)
}
/// `note.views` in `e`, if an update could say `.views` in its place.
fn own_column<'p>(e: &'p Expr, col: &str) -> Option<&'p Expr> {
    let it = |e: &'p Expr| matches!(&e.k, E::Field(b, n, _) if n == col && matches!(b.k, E::Name(_))).then_some(e);
    match &e.k {
        E::Bin(Op::Add | Op::Sub | Op::Mul, a, b) => it(a).xor(it(b)),
        E::Bin(Op::Else, _, b) => it(b),
        E::Not(x) => it(x),
        E::Call(f, _) => match &f.k {
            E::Field(on, m, _) if m == "concat" || m == "without" => it(on),
            _ => None,
        },
        _ => None,
    }
}

impl<'p> Gen<'p> {
    /// Looks at the whole program for changes that get lost, lists that grow
    /// without end, and secrets in a path.
    pub(super) fn flow(&mut self) {
        let (p, functions) = (self.p, self.ordered.clone());
        let mut f = Flow {
            g: self,
            sources: vec![],
            placed: HashMap::new(),
            numbers: HashMap::new(),
            names: Names::default(),
            loops: 0,
            asked: vec![],
            returns: 0,
            decides: Origins::default(),
            saved: vec![],
            handed: false,
            route: false,
            fresh: false,
            does: Does::default(),
            known: HashMap::new(),
        };
        functions.into_iter().for_each(|x| f.function(x));
        (f.route, f.fresh) = (true, true);
        p.routes.iter().for_each(|r| f.route(r));
    }

    /// Whether no two rows have the same in this column.
    fn only_one(&self, t: &str, c: &str) -> bool {
        c == "id" || self.by_column.get(&(t, c)).is_some_and(|c| c.unique)
    }
    /// The first list in a column that has no `max`.
    fn endless(&self, c: &'p Column, seen: &mut HashSet<&'p str>) -> Option<&'p Column> {
        match bare(&c.ty) {
            Ty::List(_) if c.limits.max.is_none() => Some(c),
            Ty::List(t) => self.endless_in(t, seen),
            t => self.endless_in(t, seen),
        }
    }
    fn endless_in(&self, t: &'p Ty, seen: &mut HashSet<&'p str>) -> Option<&'p Column> {
        match bare(t) {
            Ty::Row(n) if seen.insert(n) => self.table(n)?.cols.iter().find_map(|c| self.endless(c, seen)),
            _ => None,
        }
    }
}

impl<'p> Flow<'_, 'p> {
    /// The source for this place, which `make` describes the first time.
    fn source(&mut self, at: (Span, usize, usize), make: impl FnOnce(&Self) -> Source<'p>) -> usize {
        if let Some(of) = self.placed.get(&at) {
            return *of;
        }
        let new = make(self);
        self.sources.push(new);
        self.placed.insert(at, self.sources.len() - 1);
        self.sources.len() - 1
    }
    fn number(&mut self, at: (Span, usize)) -> usize {
        let next = self.numbers.len();
        *self.numbers.entry(at).or_insert(next)
    }
    /// What a function is given decides what this is.
    fn waits(&self, of: usize) -> bool {
        match self.sources[of].kind {
            Kind::Given(_) => true,
            Kind::OneOf(all) => self.waits(all),
            _ => false,
        }
    }
    /// What went into all of these together, into a value that is made with them.
    fn made(&self, all: impl IntoIterator<Item = Origins<'p>>, how: How) -> Origins<'p> {
        let mut out = Origins::default();
        for from in all {
            if from.is_empty() {
                continue;
            }
            if out.is_empty() && how == How::Same {
                out = from;
                continue;
            }
            Rc::make_mut(&mut out).extend(from.iter().map(|o| {
                // A whole row stays what it is, also in another list.
                Origin { how: if self.whole(o) { o.how } else { o.how.max(how) }, ..*o }
            }));
        }
        if out.len() > MOST_ORIGINS {
            // The latest ones matter most.
            out = Rc::new(out.iter().rev().take(MOST_ORIGINS).copied().collect());
        }
        out
    }
    /// What it is called, if it is one whole row.
    fn row_key(&self, from: &BTreeSet<Origin<'p>>) -> Option<Key<'p>> {
        match (from.len(), from.first()) {
            (1, Some(Origin { of, col: None, how: How::Same })) if !self.sources[*of].many => Some(vec![Word::Row(*of)]),
            _ => None,
        }
    }
    fn row(&self, of: usize) -> Val<'p> {
        let from = BTreeSet::from([Origin { of, col: None, how: How::Same }]);
        Val { key: self.row_key(&from), ..Val::of(Rc::new(from)) }
    }
    /// The person who makes the request, or whom a token was for.
    fn person(&mut self, s: Span) -> Val<'p> {
        let of = self.source((s, 0, 0), |_| Source { kind: Kind::Loaded, s, table: Some("User"), locked: Some(false), held: None, many: false, q: None, by: vec![], link: None });
        self.row(of)
    }
    /// Whether others wait for this request already, because of a row that it has
    /// locked or changed. `None` if whoever calls the function decides that.
    fn held(&self) -> Option<bool> {
        if self.does.holds { Some(true) } else { self.fresh.then_some(false) }
    }
    /// What decided so far that it gets here.
    fn gate(&self) -> Origins<'p> {
        self.made([self.decides.clone()].into_iter().chain(self.asked.iter().rev().take(MOST_ORIGINS).cloned()), How::Worked)
    }

    // ---- names --------------------------------------------------------------

    /// Gives a value a name. From then on, that is what it is called.
    fn bind(&mut self, name: &'p str, s: Span, mut v: Val<'p>, var: bool) -> Option<Key<'p>> {
        if var {
            // Later on it can be something else.
            v.key = None;
        } else if v.key.is_none() {
            v.key = Some(vec![Word::Name(self.number((s, 0)))]);
        }
        let key = v.key.clone();
        self.names.add(name, Named { v, depth: self.names.blocks.len(), asked: self.asked.len(), var });
        key
    }
    fn scoped<X>(&mut self, f: impl FnOnce(&mut Self) -> X) -> X {
        self.names.enter();
        let x = f(self);
        self.names.leave();
        x
    }

    // ---- statements ---------------------------------------------------------

    fn route(&mut self, r: &'p Route) {
        self.scoped(|f| {
            for seg in &r.segs {
                if let Seg::Param(Param { name, s, ty, .. }) = seg {
                    let of = f.source((*s, 0, 0), |_| Source {
                        kind: Kind::Path(name),
                        s: *s,
                        table: None,
                        locked: Some(false),
                        held: None,
                        many: matches!(ty, Ty::List(_)),
                        q: None,
                        by: vec![],
                        link: None,
                    });
                    let v = Val { key: None, ..f.row(of) };
                    f.bind(name, *s, v, false);
                }
            }
            if let Some(Access::Public(Some((n, s))) | Access::SignedIn(n, s, _)) = &r.access {
                let who = f.person(*s);
                f.bind(n, *s, who, false);
            }
            r.body.iter().for_each(|s| f.stmt(s));
        });
        self.done_with();
    }
    /// What a route or a function does, before the next one starts.
    fn done_with(&mut self) -> Does<'p> {
        let mut does = std::mem::take(&mut self.does);
        let decides = std::mem::take(&mut self.decides);
        // What decides which value it gives is in that too. A row stays what it is.
        if let Some(v) = does.gives.as_mut().filter(|v| v.from.iter().all(|o| !self.whole(o))) {
            v.from = self.made([v.from.clone(), decides], How::Same);
        }
        self.saved.clear();
        self.handed = false;
        does
    }
    fn function(&mut self, f: &'p Func) {
        self.fresh = f.job.is_some();
        self.scoped(|me| {
            for (i, (n, s, t)) in f.params.iter().enumerate() {
                let (mut ty, mut many) = (t, false);
                while let Ty::Opt(t) | Ty::List(t) | Ty::Map(_, t) = ty {
                    many |= !matches!(ty, Ty::Opt(_));
                    ty = t;
                }
                let table = match ty {
                    Ty::SignedIn => Some("User"),
                    Ty::Row(t) => me.g.table(t).filter(|t| t.stored).map(|t| t.name.as_str()),
                    _ => None,
                };
                // Whoever is signed in did not come from a query with `lock`.
                let locked = (*ty == Ty::SignedIn).then_some(false);
                let of = me.source((*s, 0, 0), |_| Source { kind: Kind::Given(i), s: *s, table, locked, held: None, many, q: None, by: vec![], link: None });
                let v = Val { key: Some(vec![Word::Given(i)]), ..me.row(of) };
                me.bind(n, *s, v, false);
            }
            f.body.iter().for_each(|s| me.stmt(s));
        });
        let does = self.done_with();
        self.known.insert(&f.name, Rc::new(does));
    }
    fn block(&mut self, body: &'p [Stmt]) {
        self.scoped(|f| body.iter().for_each(|s| f.stmt(s)));
    }
    fn stmt(&mut self, s: &'p Stmt) {
        match s {
            Stmt::Let { name, s, e, var, .. } => {
                let v = self.value(e);
                self.bind(name, *s, v, *var);
            }
            Stmt::Rows(..) => {}
            Stmt::Set(n, _, e) => {
                let v = self.value(e);
                let Some(old) = self.names.find(n) else { return };
                // In a block of its own, this may not happen. Then what it was
                // before is still in there, and so is what decided that.
                let asked = self.made(self.asked.iter().skip(old.asked).rev().take(MOST_ORIGINS).cloned(), How::Worked);
                let v = if old.depth == self.names.blocks.len() { v } else { self.either(&old.v, &v) };
                let v = Val { from: self.made([v.from, asked], How::Same), key: None, ..v };
                self.names.find_mut(n).unwrap().v = v;
            }
            Stmt::If(all, no) => {
                let (asked, returns, saved) = (self.asked.len(), self.returns, self.saved.len());
                let mut after = vec![];
                for (c, yes) in all {
                    let v = self.cond(c, |f| f.block(yes)).0;
                    self.ask(&v.from);
                    // Only one of these happens.
                    after.extend(self.saved.drain(saved..));
                }
                self.block(no);
                self.saved.append(&mut after);
                if self.returns > returns {
                    self.decides = self.made([self.decides.clone()].into_iter().chain(self.asked[asked..].iter().cloned()), How::Worked);
                }
                self.asked.truncate(asked);
            }
            Stmt::For(l, body) => {
                let over = self.value(&l.over);
                self.loops += 1;
                // What one turn leaves behind, the next one finds.
                for _ in 0..if self.loops == 1 { 2 } else { 1 } {
                    let made = self.scoped(|f| {
                        let made = f.turn(l, &over);
                        // It only gets here for rows that the query asks for.
                        let rows = made.iter().map(|m| Origin { of: m.0, col: None, how: How::Same }).collect();
                        f.under(f.tested(&Rc::new(rows)), |f| f.block(body));
                        made
                    });
                    self.passed(&made);
                }
                self.loops -= 1;
            }
            Stmt::Return(_, e) => {
                self.returns += 1;
                let Some(v) = e.as_ref().map(|e| self.value(e)) else { return };
                self.does.gives = Some(match &self.does.gives {
                    Some(before) => self.either(before, &v),
                    None => v,
                });
            }
            Stmt::Ex(e) => _ = self.value(e),
        }
    }
    /// Runs `yes` with the name of an `if let`. Also gives what the condition is.
    fn cond<X>(&mut self, c: &'p Cond, yes: impl FnOnce(&mut Self) -> X) -> (Val<'p>, X) {
        let v = self.value(c.value());
        let found = if let Cond::If(e) = c { self.found_by(e) } else { vec![] };
        let x = self.under(self.asks(&v.from), |f| f.scoped(|f| {
            if let Cond::Let(n, s, _) = c {
                f.bind(n, *s, v.clone(), false);
            }
            yes(f)
        }));
        found.into_iter().for_each(|of| _ = self.sources[of].by.pop());
        (v, x)
    }
    /// Runs `then`, which only happens because of what is in these columns.
    fn under<X>(&mut self, cols: BTreeSet<Origin<'p>>, then: impl FnOnce(&mut Self) -> X) -> X {
        let before = self.asked.len();
        self.asked_for(cols);
        let x = then(self);
        self.asked.truncate(before);
        x
    }
    /// Rows that are looked for in a list: after `if note.id == id`, it is that one.
    fn found_by(&mut self, e: &'p Expr) -> Vec<usize> {
        let mut found = vec![];
        for e in crate::walk::row(Op::And, e) {
            let E::Bin(Op::Eq, a, b) = &e.k else { continue };
            for (a, b) in [(a, b), (b, a)] {
                if !matches!(a.k, E::Field(..)) || spelled(a).is_none() || spelled(b).is_none() {
                    continue;
                }
                let from = self.value(a).from;
                let (1, Some(&Origin { of, col: Some(n), how: How::Same })) = (from.len(), from.first()) else { continue };
                if let Some(key) = self.value(b).key.filter(|_| self.sources[of].table.is_some() && !self.sources[of].many) {
                    self.sources[of].by.push((n, Some(key)));
                    found.push(of);
                }
            }
        }
        found
    }
    /// Whether that is a whole row, and not something out of one.
    fn whole(&self, o: &Origin) -> bool {
        o.col.is_none() && self.sources[o.of].table.is_some()
    }
    /// From here on, it matters what was in these columns, or whether there was
    /// such a row.
    fn ask(&mut self, from: &Origins<'p>) {
        self.asked_for(self.asks(from));
    }
    fn asks(&self, from: &Origins<'p>) -> BTreeSet<Origin<'p>> {
        let any = |o: &Origin| self.sources[o.of].q.is_some() && !self.only_there(o.of);
        let mut cols = self.tested(from);
        cols.extend(from.iter().filter_map(|o| match o.col {
            None if self.whole(o) => any(o).then_some(Origin { col: Some(ANY), how: How::Worked, ..*o }),
            _ => Some(*o),
        }));
        cols
    }
    fn asked_for(&mut self, cols: BTreeSet<Origin<'p>>) {
        if !cols.is_empty() && self.asked.last().is_none_or(|l| **l != cols) {
            self.asked.push(Rc::new(cols));
        }
    }
    /// What the queries for these rows ask about the numbers in them, like
    /// `.balance >= form.amount`.
    fn tested(&self, from: &Origins<'p>) -> BTreeSet<Origin<'p>> {
        let mut cols = BTreeSet::new();
        for o in from.iter().filter(|o| self.whole(o) || o.col == Some(ANY)) {
            let row = &self.sources[o.of];
            let Some((t, e)) = row.table.zip(row.q.and_then(|q| q.filter.as_ref())) else { continue };
            crate::walk::expr(e, &mut |e| match &e.k {
                E::Col(c) if self.counted(t, c) => _ = cols.insert(Origin { col: Some(c), how: How::Worked, ..*o }),
                _ => {}
            });
        }
        cols
    }
    /// Whether a column has a number, which can count on.
    fn counted(&self, t: &str, c: &str) -> bool {
        self.g.by_column.get(&(t, c)).is_some_and(|c| matches!(bare(&c.ty), Ty::Int | Ty::Float | Ty::Decimal(_)))
    }
    /// After one turn of a loop, what a `var` still has from it is about another
    /// row than the next turn.
    fn passed(&mut self, made: &[(usize, usize)]) {
        let is = |o: &Origin| made.iter().any(|m| m.0 == o.of);
        for i in 0..self.names.all.len() {
            let named = &self.names.all[i].1;
            if !named.var || !named.v.from.iter().any(is) {
                continue;
            }
            let from: Vec<_> = named.v.from.iter().copied().collect();
            let from = from.into_iter().map(|o| if is(&o) { Origin { of: self.source((self.sources[o.of].s, o.of, usize::MAX - 1), |f| Source { by: vec![], ..f.sources[o.of].clone() }), ..o } } else { o });
            let from = Rc::new(from.collect());
            self.names.all[i].1.v = Val::of(from);
        }
    }
    /// Gives the names of a loop what they are in one turn. Also says which
    /// sources that made, and out of which others.
    fn turn(&mut self, l: &'p Loop, over: &Val<'p>) -> Vec<(usize, usize)> {
        let key = match &l.names[..] {
            [(k, s), _, ..] => self.bind(k, *s, Val::default(), false),
            _ => None,
        };
        let Some((n, s)) = l.names.last() else { return vec![] };
        let one = self.one_of(over, *s, key);
        self.bind(n, *s, one, false);
        let fields = over.fields.iter().flat_map(|f| f.iter()).flat_map(|f| f.1.from.iter());
        over.from.iter().chain(fields).filter_map(|o| Some((*self.placed.get(&(*s, o.of, 0))?, o.of))).collect()
    }

    // ---- values -------------------------------------------------------------

    /// One of the two, and nobody knows which.
    fn either(&self, a: &Val<'p>, b: &Val<'p>) -> Val<'p> {
        Val {
            from: self.made([a.from.clone(), b.from.clone()], How::Same),
            key: a.key.clone().filter(|_| a.key == b.key),
            by: a.by.filter(|_| a.by == b.by),
            lists: a.lists || b.lists,
            fields: None,
        }
    }
    fn worked(&self, all: impl IntoIterator<Item = Val<'p>>) -> Val<'p> {
        Val::of(self.made(all.into_iter().map(|v| v.from), How::Worked))
    }
    fn values(&mut self, all: impl IntoIterator<Item = &'p Expr>) -> Vec<Val<'p>> {
        all.into_iter().map(|e| self.value(e)).collect()
    }
    fn value(&mut self, e: &'p Expr) -> Val<'p> {
        match &e.k {
            E::Int(n) => Val::fixed(n.to_string()),
            E::Float(n) => Val::fixed(n.clone()),
            E::Bool(b) => Val::fixed(b.to_string()),
            E::None => Val::fixed("none".into()),
            E::Str(parts) => {
                if let Some(l) = literal(e) {
                    return Val::fixed(format!("{l:?}"));
                }
                let all = self.values(parts.iter().filter_map(|p| if let Part::Ex(e) = p { Some(e) } else { None }));
                self.worked(all)
            }
            // `form`, `settings`, or the choices of an enum.
            E::Name(n) => self.names.find(n).map_or_else(|| Val { key: Some(vec![Word::Field(n)]), ..Val::default() }, |x| x.v.clone()),
            E::Col(_) => Val::default(),
            E::Try(x) => {
                let v = self.value(x);
                // Without a row like that it stops here, or when a function gives
                // `none` because of something. Not because of what the value is.
                let mut asks = self.tested(&v.from);
                asks.extend(v.from.iter().filter(|o| !self.whole(o) && o.how != How::Same));
                if !asks.is_empty() {
                    self.decides = self.made([self.decides.clone(), Rc::new(asks)], How::Worked);
                }
                v
            }
            E::Field(on, n, _) => {
                let v = self.value(on);
                self.field(v, n)
            }
            E::Bin(Op::Else, a, b) => {
                let a = self.value(a);
                let b = self.under(self.asks(&a.from), |f| f.value(b));
                self.either(&a, &b)
            }
            E::Bin(op, a, b) => {
                let x = self.value(a);
                let y = if matches!(op, Op::And | Op::Or) { self.under(self.asks(&x.from), |f| f.value(b)) } else { self.value(b) };
                let all = [x, y];
                // `settings.link_key.sign("post {id}") == sig`
                let signed = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(key, m, _) if m == "sign" && server_says(key)));
                for (other, v) in [b, a].into_iter().zip(&all) {
                    if matches!(op, Op::Eq | Op::Ne) && signed(other) {
                        self.secret(&v.from);
                    }
                }
                self.worked(all)
            }
            E::Neg(x) | E::Not(x) => {
                let v = self.value(x);
                self.worked([v])
            }
            E::Rec(_, fields) => {
                let all = self.values(fields.iter().map(|f| &f.2));
                let from = self.made(all.iter().map(|v| v.from.clone()), How::Same);
                Val { fields: Some(fields.iter().map(|f| f.0.as_str()).zip(all).collect()), ..Val::of(from) }
            }
            E::List(all) => {
                let all = self.values(all);
                Val::of(self.made(all.into_iter().map(|v| v.from), How::Same))
            }
            E::Map(all) => {
                let all = self.values(all.iter().flat_map(|(k, v)| [k, v]));
                Val::of(self.made(all.into_iter().map(|v| v.from), How::Same))
            }
            E::Comp(c) => self.comp(c),
            E::Holds(_, c) => {
                let v = self.comp(c);
                self.worked([v])
            }
            E::If(all, no) => {
                let (mut out, mut asked, before) = (None, vec![], self.asked.len());
                for (c, yes) in all {
                    let (asks, v) = self.cond(c, |f| f.value(yes));
                    self.ask(&asks.from);
                    out = Some(out.map_or(v.clone(), |o| self.either(&o, &v)));
                    // What decides it is in it too.
                    if let Cond::If(_) = c {
                        asked.push(asks);
                    }
                }
                let no = self.value(no);
                self.asked.truncate(before);
                let out = out.map_or(no.clone(), |o| self.either(&o, &no));
                Val { from: self.made([out.from.clone(), self.worked(asked).from], How::Same), ..out }
            }
            E::Match(on, arms) => {
                let on = self.value(on);
                let all = self.under(self.asks(&on.from), |f| f.values(arms.iter().map(|a| &a.2)));
                Val::of(self.made([self.made(all.into_iter().map(|v| v.from), How::Same), self.worked([on]).from], How::Same))
            }
            // A page is shown, and not saved.
            E::Html(nodes) | E::Xml(nodes) => {
                self.nodes(nodes);
                Val::default()
            }
            E::Db(op, q) => self.query(op, q, e.s),
            E::Call(f, args) => self.call(f, args, e.s),
        }
    }
    fn nodes(&mut self, all: &'p [Node]) {
        for n in all {
            match n {
                Node::Text(_) => {}
                Node::Ex(e) => _ = self.value(e),
                Node::For(l, kids) => {
                    let over = self.value(&l.over);
                    self.scoped(|f| {
                        f.turn(l, &over);
                        f.nodes(kids);
                    });
                }
                Node::If(all, no) => {
                    all.iter().for_each(|(c, yes)| _ = self.cond(c, |f| f.nodes(yes)));
                    self.nodes(no);
                }
                Node::Elem { attrs, kids, .. } => {
                    for a in attrs {
                        match &a.2 {
                            Attr::Flag => {}
                            Attr::Str(parts) => parts.iter().for_each(|p| if let Part::Ex(e) = p { self.value(e); }),
                            Attr::Ex(e) => _ = self.value(e),
                        }
                    }
                    self.nodes(kids);
                }
            }
        }
    }

    /// Whether that has such a column, as far as anyone knows.
    fn has(&self, of: usize, n: &str) -> bool {
        self.sources[of].table.is_none_or(|t| n == "id" || n == ANY || self.g.by_column.contains_key(&(t, n)))
    }
    /// Whether there can only be one row like the ones that were asked for.
    fn only_there(&self, of: usize) -> bool {
        let row = &self.sources[of];
        let asks = |c: &str| row.by.iter().any(|b| b.0 == c);
        row.table.and_then(|t| self.g.table(t)).is_some_and(|t| row.by.iter().any(|b| self.g.only_one(&t.name, b.0)) || t.uniques.iter().any(|l| l.iter().all(|c| asks(&c.0))))
    }
    fn field(&self, v: Val<'p>, n: &'p str) -> Val<'p> {
        if let Some((_, v)) = v.fields.iter().flat_map(|f| f.iter()).find(|f| f.0 == n) {
            return v.clone();
        }
        // A record can have a whole row in it, or something out of one.
        let from = v.from.iter().map(|o| if o.col.is_none() && self.has(o.of, n) { Origin { col: Some(n), ..*o } } else { *o }).collect();
        Val { key: v.key.and_then(|k| self.key_field(k, n)), ..Val::of(Rc::new(from)) }
    }
    fn key_field(&self, mut key: Key<'p>, n: &'p str) -> Option<Key<'p>> {
        if let [Word::Row(r)] = key[..] {
            // The id of a row that was loaded by its id.
            if let Some((_, Some(known))) = self.sources[r].by.iter().find(|b| b.0 == n) {
                return Some(known.clone());
            }
        }
        key.push(Word::Field(n));
        (key.len() <= LONGEST).then_some(key)
    }
    /// One out of a list or a lookup table, which was asked for by `key`.
    fn one_of(&mut self, v: &Val<'p>, s: Span, key: Option<Key<'p>>) -> Val<'p> {
        if v.lists {
            return Val::of(v.from.clone());
        }
        let by: Vec<_> = v.by.zip(key).into_iter().map(|(c, k)| (c, Some(k))).collect();
        let from: BTreeSet<_> = v.from.iter().map(|o| Origin { of: self.out_of(o.of, (s, o.of, 0), &by), ..*o }).collect();
        // What `into` took from the rows is now from just this one.
        let fields = v.fields.as_ref().map(|all| all.iter().map(|(n, v)| (*n, self.field_of(v, (s, 0)))).collect());
        Val { key: self.row_key(&from), fields, ..Val::of(Rc::new(from)) }
    }
    fn field_of(&mut self, v: &Val<'p>, at: (Span, usize)) -> Val<'p> {
        let from: BTreeSet<_> = v.from.iter().map(|o| Origin { of: if self.sources[o.of].table.is_some() { self.out_of(o.of, (at.0, o.of, at.1), &[]) } else { o.of }, ..*o }).collect();
        match (from.len(), from.first()) {
            (1, Some(Origin { of, col: Some(c), how: How::Same })) if from != *v.from => self.at(*of, c),
            _ => Val { from: Rc::new(from), ..v.clone() },
        }
    }
    fn out_of(&mut self, of: usize, at: (Span, usize, usize), by: &[(&'p str, Option<Key<'p>>)]) -> usize {
        if !self.sources[of].many {
            return of;
        }
        // The row that led there is just one of them too.
        let by = match self.sources[of].link {
            Some((row, c)) => {
                let one = self.out_of(row, (at.0, row, at.2), &[]);
                vec![("id", self.at(one, c).key)]
            }
            None => by.to_vec(),
        };
        self.source(at, |f| Source { kind: Kind::OneOf(of), many: false, by, ..f.sources[of].clone() })
    }
    /// What is in one column of a row.
    fn at(&self, of: usize, c: &'p str) -> Val<'p> {
        let key = if self.sources[of].many { None } else { self.key_field(vec![Word::Row(of)], c) };
        Val { key, ..Val::of(Rc::new(BTreeSet::from([Origin { of, col: Some(c), how: How::Same }]))) }
    }
    /// The same, also for a row that columns lead to: `.author.name`.
    fn along(&mut self, of: usize, t: &'p Table, path: &[(&'p str, Span)]) -> Val<'p> {
        let Some(((end, _), links)) = path.split_last() else { return Val::default() };
        let (mut of, mut t) = (of, t);
        for (link, s) in links {
            let Some(to) = self.g.leads(t, link) else { return Val::default() };
            let id = self.at(of, link).key;
            // With `lock`, others do not wait for that one.
            of = self.source((*s, of, 0), |f| Source { kind: Kind::Loaded, s: *s, table: Some(&to.name), locked: Some(false), held: f.sources[of].held, many: f.sources[of].many, q: None, by: vec![("id", id)], link: Some((of, link)) });
            t = to;
        }
        self.at(of, end)
    }
    /// What `into` puts in a field. `v` is what else is in there.
    fn filled(&mut self, of: usize, t: &'p Table, e: &'p Expr, v: Val<'p>) -> Val<'p> {
        if let Some(path) = sql::steps(e) {
            return self.along(of, t, &path);
        }
        let mut paths = vec![];
        sql::ways(e, &mut |p| paths.push(p));
        if paths.is_empty() {
            return v;
        }
        let all: Vec<_> = paths.into_iter().map(|p| self.along(of, t, &p)).chain([v]).collect();
        self.worked(all)
    }

    fn comp(&mut self, c: &'p Comp) -> Val<'p> {
        self.scoped(|f| {
            let mut turns = vec![];
            for l in &c.turns {
                let over = f.value(&l.over);
                turns.extend(f.turn(l, &over));
            }
            let value = f.value(&c.value);
            let key = c.key.as_ref().map(|k| f.value(k).from);
            let rest = f.values(c.cond.iter().chain(&c.group).chain(c.order.iter().map(|o| &o.0)));
            let by = key.as_ref().and_then(|k| match (k.len(), k.first()) {
                (1, Some(Origin { col: Some(c), how: How::Same, .. })) => Some(*c),
                _ => None,
            });
            let plain = |v: &Val<'p>| v.from.iter().all(|o| f.sources[o.of].table.is_none());
            let fields = value.fields.as_ref().map(|all| all.iter().filter(|x| plain(&x.1)).map(|(n, v)| (*n, Val::of(v.from.clone()))).collect());
            // One value for each turn is no more than there were.
            let how = if c.turns.len() > 1 { How::Grown } else { How::Same };
            let from = f.made([f.made([value.from], how), f.worked(rest).from, f.made(key, How::Worked)], How::Same);
            // It has all of them in it, and no longer one.
            let from = from.iter().map(|o| {
                let mut of = o.of;
                while let Some((_, all)) = turns.iter().find(|t| t.0 == of) {
                    of = *all;
                }
                Origin { of, ..*o }
            });
            Val { by: by.filter(|_| c.group.is_none()), lists: c.group.is_some(), fields, ..Val::of(Rc::new(from.collect())) }
        })
    }
    /// Without what is only as long as a list.
    fn short(&self, v: Val<'p>) -> Val<'p> {
        let from = v.from.iter().map(|o| Origin { how: o.how.min(How::Worked), ..*o }).collect();
        Val::of(Rc::new(from))
    }

    fn call(&mut self, f: &'p Expr, args: &'p [Expr], s: Span) -> Val<'p> {
        let on = match &f.k {
            E::Name(n) => {
                let args = self.values(args);
                return match self.known.get(n.as_str()).cloned() {
                    Some(does) => self.done(&does, &args, s),
                    // `range(a, b)`, or what makes a reply.
                    None => self.worked(args),
                };
            }
            E::Field(on, ..) => on,
            _ => return Val::default(),
        };
        let E::Field(_, m, _) = &f.k else { return Val::default() };
        // `time.now()`, `Color.all()`, or another service.
        if let E::Name(ns) = &on.k {
            if self.names.find(ns).is_none() && !INPUTS.contains(&ns.as_str()) {
                if let (("jobs", "start"), [Expr { k: E::Call(job, given), .. }, when @ ..]) = ((ns.as_str(), m.as_str()), args) {
                    let given = self.values(given);
                    self.values(when);
                    if let Some(does) = if let E::Name(n) = &job.k { self.known.get(n.as_str()).cloned() } else { None } {
                        self.started(&does, &given, s);
                    }
                    return Val::default();
                }
                let args = self.values(args);
                if ns == "auth" && m == "redeem" {
                    args.first().into_iter().for_each(|a| self.secret(&a.from));
                    return self.person(s);
                }
                return Val::default();
            }
        }
        let v = self.value(on);
        let args = self.values(args);
        match (m.as_str(), &args[..]) {
            ("verify", [_, sig]) => {
                self.secret(&sig.from);
                Val::default()
            }
            ("first" | "last" | "get", _) => {
                let one = self.one_of(&v, s, args.first().and_then(|a| a.key.clone()));
                Val { from: self.made([one.from.clone(), self.worked(args).from], How::Same), ..one }
            }
            ("concat", _) => Val::of(self.made([v.from].into_iter().chain(args.into_iter().map(|a| a.from)), How::Grown)),
            // `list.take(5)` is never longer than that.
            ("take", _) => self.short(v),
            // How many rows there are says nothing about what is in one.
            ("len" | "is_empty", _) if v.from.iter().all(|o| o.col.is_none()) => {
                let all = v.from.iter().filter(|o| self.whole(o) && self.sources[o.of].many);
                Val::of(Rc::new(all.map(|o| Origin { col: Some(ANY), how: How::Worked, ..*o }).collect()))
            }
            _ => {
                let mut key = v.key.clone().filter(|_| args.is_empty());
                key.iter_mut().for_each(|k| k.push(Word::Fixed(format!("{m}()"))));
                Val { key: key.filter(|k| k.len() <= LONGEST), ..self.worked([v].into_iter().chain(args)) }
            }
        }
    }

    /// What a job does with what it is given here. It gives nothing back, and what it
    /// locks and changes is not a part of this.
    fn started(&mut self, does: &Does<'p>, args: &[Val<'p>], s: Span) {
        let later = Does {
            saves: does.saves.iter().map(|x| Save { later: true, better: None, ..x.clone() }).collect(),
            adds: does.adds.iter().map(|x| Add { later: true, ..x.clone() }).collect(),
            secrets: does.secrets.clone(),
            ..Does::default()
        };
        self.done(&later, args, s);
    }

    // ---- what a function does for one that calls it -------------------------

    fn done(&mut self, does: &Does<'p>, args: &[Val<'p>], s: Span) -> Val<'p> {
        self.handed |= does.writes;
        self.does.writes |= does.writes;
        let here = self.gate();
        for save in &does.saves {
            let from = self.moved(&save.from, args, s);
            let gate = self.moved(&save.gate, args, s);
            let gate = self.made([gate, here.clone()], How::Worked);
            let at = save.at.iter().map(|(c, v)| (*c, self.moved_val(v, args, s))).collect();
            self.judge(Save { from, at, gate, ..save.clone() });
        }
        for add in &does.adds {
            let from = self.moved(&add.from, args, s);
            self.added(Add { from: self.made([from, here.clone()], How::Worked), ..*add });
        }
        for from in &does.secrets {
            let from = self.moved(from, args, s);
            self.secret(&from);
        }
        let gives = does.gives.as_ref().map_or(Val::default(), |v| self.moved_val(v, args, s));
        self.does.holds |= does.holds;
        gives
    }
    fn moved_val(&mut self, v: &Val<'p>, args: &[Val<'p>], s: Span) -> Val<'p> {
        if let Some([Word::Given(i)]) = v.key.as_deref() {
            return args.get(*i).cloned().unwrap_or_default();
        }
        let key = v.key.as_ref().and_then(|k| self.moved_key(k, args, s));
        let fields = v.fields.as_ref().map(|f| f.iter().map(|(n, v)| (*n, self.moved_val(v, args, s))).collect());
        Val { from: self.moved(&v.from, args, s), key, fields, ..v.clone() }
    }
    fn moved(&mut self, from: &Origins<'p>, args: &[Val<'p>], s: Span) -> Origins<'p> {
        let mut all = BTreeSet::new();
        for o in from.iter() {
            // A field of a record that says what it was filled with.
            let (given, one) = match self.sources[o.of].kind {
                Kind::OneOf(all) => (all, true),
                _ => (o.of, false),
            };
            let given = if let Kind::Given(i) = self.sources[given].kind { args.get(i) } else { None };
            let field = given.zip(o.col).and_then(|(v, c)| v.fields.as_ref()?.iter().find(|f| f.0 == c).map(|f| f.1.clone()));
            if let Some(v) = field {
                let v = if one { self.field_of(&v, (s, o.of + 1)) } else { v };
                all.extend(v.from.iter().map(|x| Origin { how: x.how.max(o.how), ..*x }));
                continue;
            }
            for x in self.moved_source(o.of, args, s) {
                let col = x.col.or(o.col.filter(|c| self.has(x.of, c)));
                all.insert(Origin { of: x.of, col, how: x.how.max(o.how) });
            }
            if all.len() > MOST_ORIGINS {
                break;
            }
        }
        Rc::new(all)
    }
    /// What that is for this one call.
    fn moved_source(&mut self, of: usize, args: &[Val<'p>], s: Span) -> Vec<Origin<'p>> {
        let source = self.sources[of].clone();
        let by = |f: &mut Self| -> Vec<_> { source.by.iter().map(|(c, k)| (*c, k.as_ref().and_then(|k| f.moved_key(k, args, s)))).collect() };
        match source.kind {
            Kind::Given(i) => args.get(i).map_or(vec![], |a| a.from.iter().copied().collect()),
            Kind::OneOf(all) => {
                let by = by(self);
                self.moved_source(all, args, s).into_iter().map(|o| Origin { of: self.out_of(o.of, (s, o.of, of + 1), &by), ..o }).collect()
            }
            Kind::Loaded | Kind::Path(_) => {
                // Each call loads a row of its own.
                let by = by(self);
                let of = self.source((s, of, usize::MAX), |f| Source { by, held: source.held.or(f.held()), ..source });
                vec![Origin { of, col: None, how: How::Same }]
            }
        }
    }
    fn moved_key(&mut self, key: &Key<'p>, args: &[Val<'p>], s: Span) -> Option<Key<'p>> {
        let mut out: Key = vec![];
        for w in key {
            out = match w {
                Word::Given(i) => args.get(*i)?.key.clone()?,
                Word::Name(n) => vec![Word::Name(self.number((s, *n + 1)))],
                Word::Row(r) => match self.moved_source(*r, args, s)[..] {
                    [Origin { of, col: None, how: How::Same }] => vec![Word::Row(of)],
                    _ => return None,
                },
                Word::Field(n) if !out.is_empty() => self.key_field(out, n)?,
                w => {
                    out.push(w.clone());
                    out
                }
            };
        }
        (out.len() <= LONGEST).then_some(out)
    }

    // ---- the rules ----------------------------------------------------------

    fn query(&mut self, op: &str, q: &'p Query, s: Span) -> Val<'p> {
        let col = |e: &'p Expr| if let E::Col(c) = &e.k { Some(c.as_str()) } else { None };
        let (mut at, mut only) = (vec![], true);
        for e in q.filter.iter().flat_map(|e| crate::walk::row(Op::And, e)) {
            let asks = match &e.k {
                E::Bin(Op::Eq, a, b) => col(a).map(|c| (c, self.value(b))).or_else(|| Some((col(b)?, self.value(a)))),
                // `.open` is `.open == true`.
                E::Col(c) => Some((c.as_str(), Val::fixed("true".into()))),
                E::Not(x) => col(x).map(|c| (c, Val::fixed("false".into()))),
                _ => None,
            };
            match asks {
                Some(asks) => at.push(asks),
                None => (_, only) = (self.value(e), false),
            }
        }
        self.values(q.of.iter().chain(&q.limit).chain(&q.offset));
        if let Some(code) = q.whom.as_ref().and_then(|w| w.code.as_ref()) {
            let code = self.value(code);
            self.secret(&code.from);
        }
        let t = self.g.table(&q.table).filter(|t| t.stored);
        if op == "update" {
            let at: Rc<[_]> = at.into();
            self.does.writes = true;
            // Whether there is no doubt which row that is. How many there are in the
            // list that it comes from does not matter.
            let rows = |from: &Origins<'p>| from.iter().filter(|o| o.col != Some(ANY)).copied().collect::<Vec<_>>();
            let sure = t.is_some_and(|t| at.iter().all(|(c, v)| rows(&v.from).len() < 2 || !self.g.only_one(&t.name, c)));
            let fields = q.fields.iter().map(|(n, _, e)| (n, e, None));
            for (col, e, path) in fields.chain(q.paths.iter().map(|p| (&p.names[0].0, &p.value, Some(p)))) {
                let v = self.value(e);
                let Some(t) = t else { continue };
                let again = self.saved.iter().any(|x| x.0 == t.name && x.1 == *col && x.2 != s);
                self.saved.push((&t.name, col, s));
                let better = own_column(e, col).filter(|_| path.is_none() && sure && !again && !self.handed).filter(|x| {
                    let from = rows(&self.value(x).from);
                    !from.is_empty() && from.iter().all(|o| self.same_row(t, &at, only, o.of))
                });
                self.judge(Save { t, q, col, e, path, from: v.from, at: at.clone(), only, gate: self.gate(), better: better.map(|e| e.s), again, later: false });
            }
            self.does.holds = true;
            return Val::default();
        }
        let new = self.values(q.fields.iter().map(|f| &f.2));
        let Some(t) = t else { return Val::default() };
        if op == "insert" {
            // `total: last.total + form.amount` counts on from the row before.
            let on = q.fields.iter().zip(&new).flat_map(|((c, ..), v)| v.from.iter().filter(move |o| o.how == How::Worked && o.col == Some(c)));
            let on = on.filter(|o| o.col.is_some_and(|c| self.counted(&t.name, c) && !self.refused(t, c))).map(|o| Origin { col: Some(ANY), ..*o }).collect();
            let from = self.made(new.iter().map(|v| Rc::new(self.asks(&v.from))).chain([Rc::new(on), self.gate()]), How::Worked);
            self.added(Add { t, s, from, later: false });
        }
        let one = at.iter().any(|(c, _)| self.g.only_one(&t.name, c));
        // What a total was made of.
        let mut cols = vec![];
        q.of.iter().chain(q.fields.iter().map(|f| &f.2).filter(|_| op == "group")).for_each(|e| sql::ways(e, &mut |p| cols.push(p)));
        let whole = ["one", "all", "insert"].contains(&op);
        if op == "count" {
            cols = vec![vec![(ANY, s)]];
        } else if !whole && cols.is_empty() {
            return Val::default();
        }
        let of = self.source((s, 0, 0), |f| Source {
            kind: Kind::Loaded,
            s,
            table: Some(&t.name),
            // Nobody else sees a new row before this request is done.
            locked: Some(q.lock.is_some() || op == "insert"),
            held: f.held(),
            many: !one && op != "one" && op != "insert",
            q: (op != "insert").then_some(q),
            by: at.into_iter().map(|(c, v)| (c, v.key)).collect(),
            link: None,
        });
        self.does.holds |= q.lock.is_some();
        if whole {
            let row = self.row(of);
            let Some(to) = q.into.as_ref().and_then(|i| self.g.table(&i.0)) else { return row };
            let filled = |f: &mut Self, c: &'p Column| match q.fields.iter().zip(&new).find(|(f, _)| f.0 == c.name) {
                Some(((_, _, e), v)) => f.filled(of, t, e, v.clone()),
                None => Val::fixed("none".into()),
            };
            return Val { fields: Some(to.cols.iter().map(|c| (c.name.as_str(), filled(self, c))).collect()), ..row };
        }
        let cols: Vec<_> = cols.into_iter().map(|p| self.along(of, t, &p)).collect();
        let from = self.worked(cols).from;
        let tested = self.tested(&from);
        Val::of(Rc::new(&*from | &tested))
    }

    /// Whether an update changes the row that `of` is. Only if that is certain:
    /// it can be about another row, that gets a value from this one.
    fn same_row(&self, t: &Table, at: &[(&'p str, Val<'p>)], only: bool, of: usize) -> bool {
        let row = &self.sources[of];
        // `.id == note.id`
        if at.iter().any(|(c, v)| self.g.only_one(&t.name, c) && v.from.contains(&Origin { of, col: Some(c), how: How::Same })) {
            return true;
        }
        let same = |c: &str| row.by.iter().any(|(n, k)| *n == c && k.is_some() && at.iter().any(|(m, v)| m == n && v.key == *k));
        // It was found by something that no other row has.
        let one = row.by.iter().any(|b| self.g.only_one(&t.name, b.0) && same(b.0)) || t.uniques.iter().any(|l| l.iter().all(|c| same(&c.0)));
        // Or the update asks for just what the row was found by.
        one || !row.many && only && at.len() == row.by.len() && at.iter().all(|a| same(a.0))
    }

    /// Looks at what an update saves: whether something gets lost by it, and
    /// whether a list grows without end.
    fn judge(&mut self, save: Save<'p>) {
        let (t, q) = (save.t, save.q);
        let ours: Vec<_> = save.from.iter().filter(|o| o.col == Some(save.col) && self.sources[o.of].table == Some(&t.name)).copied().collect();
        if ours.iter().any(|o| o.how == How::Grown) || adds_to(save.e, save.col) {
            let col = match save.path {
                None => self.g.col(t, save.col),
                Some(p) => self.g.quiet(|g| g.inside(t, &p.names)),
            };
            if let Some(c) = col.and_then(|c| self.g.endless(c, &mut HashSet::new())) {
                let d = self.g.err("OP306", format!("`{}` grows each time that something is added to it, until the row is too large to load.", c.name), c.s);
                d.help = Some("Add a limit, for example `max 100`. For more than that, make a table with a row for each.".into());
                d.edit = Some(((c.end, c.end), " max 100".into()));
            }
        }
        // It only goes through as long as nobody changed the row, if it asks for
        // what was in a column that it changes: `where .version == note.version`.
        // The page can have that too: `.version == form.version`. Several changes
        // can leave the same state, so that only says something about itself.
        let was = |v: &Val| !v.from.is_empty() || matches!(v.key.as_deref(), Some([Word::Field(n), _, ..]) if INPUTS.contains(n));
        let tells = |c: &str| c == save.col || self.g.by_column.get(&(&t.name, c)).is_some_and(|c| !slow::few_values(&c.ty));
        if save.at.iter().any(|(c, v)| was(v) && tells(c) && q.fields.iter().any(|f| f.0 == *c)) {
            return;
        }
        let open = |of: usize| match self.sources[of].locked {
            Some(locked) => save.later || !locked,
            None => false,
        };
        let free = |o: &&Origin| open(o.of) && self.same_row(t, &save.at, save.only, o.of);
        let looked = save.gate.iter().find(|o| o.col == Some(save.col) && self.sources[o.of].table == Some(&t.name) && free(o)).map(|o| o.of);
        if let Some(o) = ours.iter().find(free) {
            // It is not enough that the update works it out, if this has asked for it before.
            return self.lost(&Save { better: save.better.filter(|_| looked.is_none()), again: save.again || looked.is_some(), ..save }, o.of);
        }
        // `if course.taken >= course.places { return full() }`, and then
        // `.taken = .taken + 1`, unless the update asks for that itself.
        let has = |e: &Expr| {
            let mut has = false;
            crate::walk::expr(e, &mut |e| has |= matches!(&e.k, E::Col(c) if c == save.col));
            has
        };
        let counts = save.path.is_none() && self.counted(&t.name, save.col) && has(save.e) && !q.filter.as_ref().is_some_and(has);
        if let Some(of) = looked.filter(|_| counts) {
            return self.overtaken(&save, of);
        }
        // What a function is given can still make it one of those.
        let by_given = |v: &Val| v.key.iter().flatten().any(|w| matches!(w, Word::Given(_)));
        let open = save.from.iter().any(|o| self.waits(o.of)) || (counts || !ours.is_empty()) && save.at.iter().any(|a| by_given(&a.1));
        let same = |s: &Save<'p>| std::ptr::eq(s.e, save.e) && s.from == save.from && s.at == save.at && s.gate == save.gate;
        if open && self.does.saves.len() < MOST && !self.does.saves.iter().any(same) {
            self.does.saves.push(save);
        }
    }
    /// The query that loads this row, with `lock`.
    fn with_lock(&self, save: &Save<'p>, of: usize) -> String {
        let line = |s: Span| one_line(self.g.src, &self.g.p.comments, s);
        let load = line(self.sources[of].s);
        match (load.strip_suffix(')'), &save.q.filter) {
            (Some(start), _) if load.len() < 160 && ["db.one(", "db.all("].iter().any(|x| load.starts_with(x)) => format!("{start} lock)"),
            // The update knows how to find it too.
            (_, Some(e)) => format!("db.one({} where {} lock)", save.t.name, line(e.s)),
            _ => format!("db.one({} where .id == id lock)", save.t.name),
        }
    }
    /// The same, when a job does it: by then, others have changed the row.
    fn outrun(&mut self, col: &str, s: Span) {
        self.g.err("OP407", format!("A job saves this in `.{col}` after what started it is done. What someone else saved there until then gets lost."), s).help =
            Some("Let the update work it out itself, like `.views = .views + 1`, or load the row in the job with `lock`, and work it out from that.".into());
    }
    /// Someone else can take the last one between the question and the update.
    fn overtaken(&mut self, save: &Save<'p>, of: usize) {
        if save.later {
            self.g.err("OP407", format!("A job changes `.{}` here, after what started it has looked at that. Others can do the same in between.", save.col), save.e.s).help =
                Some("Load the row in the job with `lock`, and look again there. Or ask for that in the `where` of the update too, which gives 0 when someone else was faster.".into());
            return;
        }
        let load = self.with_lock(save, of);
        self.g.err("OP407", format!("Two requests at once can both see the same `.{}` before this, and then both change it.", save.col), save.e.s).help =
            Some(format!("Load the row with `lock`, and others wait until this is done: `{load}`. Or ask for that in the `where` of the update too, which gives 0 when someone else was faster."));
    }
    /// Whether the database refuses a second row with the same there, alone or
    /// together with other columns.
    fn refused(&self, t: &Table, c: &str) -> bool {
        self.g.only_one(&t.name, c) || t.uniques.iter().flatten().any(|x| x.0 == c)
    }
    /// The same for a new row, after a look at how many there are, or at all that
    /// is in them.
    fn added(&mut self, add: Add<'p>) {
        let seen = add.from.iter().find(|o| {
            let row = &self.sources[o.of];
            let asks = o.col.is_some_and(|c| c == ANY || row.many && !self.refused(add.t, c));
            asks && row.table == Some(&add.t.name) && (row.held == Some(false) || add.later && row.held.is_some()) && !self.only_there(o.of)
        });
        if let Some(o) = seen {
            if add.later {
                self.g.err("OP407", format!("A job adds to `{}` here, after what started it has looked at what is in there. Others can do the same in between.", add.t.name), add.s).help =
                    Some("Look at that in the job, after it has loaded a row that they share with `lock`. If there can only be one, say so in the table with `unique`.".into());
                return;
            }
            return self.crowded(add.t, o.of);
        }
        let same = |a: &Add<'p>| a.s == add.s && a.from == add.from;
        if !self.route && self.does.adds.len() < MOST && !self.does.adds.iter().any(same) {
            self.does.adds.push(add);
        }
    }
    fn crowded(&mut self, t: &'p Table, of: usize) {
        let row = &self.sources[of];
        let line = |s: Span| one_line(self.g.src, &self.g.p.comments, s);
        // A row that all of them belong to: `db.count(Booking where .course == id)`.
        let all: Vec<_> = row.q.iter().flat_map(|q| &q.filter).flat_map(|e| crate::walk::row(Op::And, e)).collect();
        let asks: Vec<_> = all.iter().filter_map(|e| match &e.k {
            E::Bin(Op::Eq, a, b) => match (&a.k, &b.k) {
                (E::Col(c), _) => Some((c.as_str(), &**b)),
                (_, E::Col(c)) => Some((c.as_str(), &**a)),
                _ => None,
            },
            _ => None,
        }).collect();
        let shared = asks.iter().find_map(|(c, e)| match self.g.by_column.get(&(&*t.name, *c)).map(|c| bare(&c.ty)) {
            Some(Ty::Id(t)) => Some(format!("like `db.one({t} where .id == {} lock)?`", line(e.s))),
            _ => None,
        });
        let shared = shared.unwrap_or("for example one in a table of its own".into());
        let lock = format!("oad a row that they share with `lock` before this, {shared}, and others wait until this is done.");
        // `db.sum` says nothing about whether there is one, and neither does the last one.
        let one = row.q.is_some_and(|q| q.of.is_none() && q.fields.is_empty() && q.order.is_empty());
        let help = if one && !asks.is_empty() && asks.len() == all.len() {
            let names: Vec<_> = asks.iter().map(|a| format!(".{}", a.0)).collect();
            format!("If there can only be one, say so in the table: `unique {}`. Otherwise l{lock}", names.join(", "))
        } else {
            format!("L{lock}")
        };
        let s = row.s;
        self.g.err("OP407", format!("Two requests at once can both see the same here, and then both add to `{}`.", t.name), s).help = Some(help);
    }
    fn lost(&mut self, save: &Save<'p>, of: usize) {
        let (col, e) = (save.col, save.e);
        if save.later {
            return self.outrun(col, e.s);
        }
        let at = |s: Span| self.g.src.get(s.0..s.1).unwrap_or("");
        let load = self.with_lock(save, of);
        // Written like that, the database takes what is there at that moment.
        let help = match save.better {
            Some(x) => format!("Let the update work it out: `.{col} = {}.{col}{}`. Otherwise load the row with `lock`, and others wait until this is done: `{load}`.", at((e.s.0, x.0)), at((x.1, e.s.1))),
            // It would count on from what this request saved before.
            None if save.again => format!("Load the row with `lock`, and others wait until this is done: `{load}`."),
            None => format!("If the update can work it out itself, write that, like `.views = .views + 1`. Otherwise load the row with `lock`, and others wait until this is done: `{load}`."),
        };
        let d = self.g.err("OP407", format!("What someone else saved in `.{col}` since this row was loaded gets lost here."), e.s);
        d.help = Some(help);
        d.edit = save.better.map(|s| (s, format!(".{col}")));
    }

    /// Says so if a secret came in the path of a request.
    fn secret(&mut self, from: &Origins<'p>) {
        let mut open = false;
        for o in from.iter() {
            let mut of = o.of;
            while let Kind::OneOf(all) = self.sources[of].kind {
                of = all;
            }
            match self.sources[of].kind {
                Kind::Path(n) => self.g.secret_in_path(n, self.sources[of].s),
                kind => open |= matches!(kind, Kind::Given(_)),
            }
        }
        if open && self.does.secrets.len() < MOST && !self.does.secrets.contains(from) {
            self.does.secrets.push(from.clone());
        }
    }
}
