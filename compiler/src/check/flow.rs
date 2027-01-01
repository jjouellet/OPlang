//! Where values come from: out of which loaded row, or out of the path of a
//! request. They are followed through names and functions, for three rules:
//!
//! - A route loads a row, works out a new value from what was in it, and saves
//!   that. What someone else saved in the meantime is gone then, and nobody
//!   notices. Or it looks whether there is still a place, and takes it, while
//!   someone else does the same. Or whether a code was used already, and gives
//!   something for it.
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
    /// How many rows a query has changed or deleted.
    Wrote,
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
    /// What was locked or changed before that.
    held: Locks,
    /// Whether that is all, or whoever calls the function can have locked more.
    fresh: bool,
    /// Whether a job loads it, which runs after what started it is done.
    late: bool,
    many: bool,
    /// What was asked for.
    q: Option<&'p Query>,
    /// Columns that had to be equal to something, and to what.
    by: Vec<(&'p str, Option<Key<'p>>)>,
    /// What the other conditions compare with: `.team.org == org.id`, or `.day in days`.
    near: Rc<[Key<'p>]>,
    /// The row and the column that led to it, as in `.author.name`.
    link: Option<(usize, &'p str)>,
    /// Whether it was locked, and goes on as well when there is no such row. Then nobody
    /// has to wait. Not when it was found by its id alone: what has that id does not go
    /// into a table without it.
    maybe: bool,
}

/// Where a query is, and whether a condition can be false and can be true when that has
/// changed nothing.
type AtZero = (Span, [bool; 2]);

/// The last `Hold` in `Flow::holds` of all that there are at some place in the program.
type Locks = Option<usize>;
/// A row that was locked or changed. Whoever wants to do that too waits until this request
/// is done. It is one of these, because every way through an `if` can have its own.
struct Hold {
    lock: Rc<[usize]>,
    /// The ones before it, and how many it is with them.
    before: Locks,
    all: usize,
}

/// What is the same for all who find a row: other rows, and what these were found by.
type Behind<'a, 'p> = (Vec<usize>, Vec<&'a Key<'p>>);

/// What one value is called, to see whether two are the same: `form.id`.
type Key<'p> = Vec<Word<'p>>;
#[derive(Clone, PartialEq, Eq, Hash)]
enum Word<'p> {
    /// A field, or a name that the whole route has, like `form`.
    Field(&'p str),
    /// What the path of a request has there.
    Path(&'p str),
    Fixed(String),
    /// A name in the program, by its number.
    Name(usize),
    Row(usize),
    Given(usize),
    /// What was worked out from others, by its place in `Flow::recipes`. The same from the same
    /// is the same.
    Made(usize),
}
/// How a value was worked out, and what from.
type Recipe<'p> = (String, Vec<Key<'p>>);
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
    /// What is locked if this is not `none`. A function can give that before it gets to the
    /// lock.
    held: Locks,
}
impl<'p> Val<'p> {
    fn of(from: Origins<'p>) -> Self {
        Val { from, ..Val::default() }
    }
    fn fixed(text: String) -> Self {
        Val { key: Some(vec![Word::Fixed(text)]), ..Val::default() }
    }
}

/// Columns that have to be equal to something.
type At<'p> = Rc<[(&'p str, Val<'p>)]>;
/// Columns that no two rows have the same in, all of a line together.
type Lines<'p> = Rc<[Vec<&'p str>]>;

/// A value that an update saves.
#[derive(Clone)]
struct Save<'p> {
    t: &'p Table,
    q: &'p Query,
    col: &'p str,
    e: &'p Expr,
    path: Option<&'p Path>,
    from: Origins<'p>,
    /// Which rows it changes, and whether it asks for nothing else.
    at: At<'p>,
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
/// A row that is added, and what went into it or decided that. Or one that is changed, and
/// then belongs to those that were counted.
#[derive(Clone)]
struct Add<'p> {
    t: &'p Table,
    s: Span,
    from: Origins<'p>,
    /// What decides that it gets this far.
    gate: Origins<'p>,
    new: bool,
    later: bool,
}
/// The column of an `Origin` that says whether there is such a row, or how many.
const ANY: &str = "";
/// And whether this one is there, which was found by something that no other row has.
const THIS: &str = "?";

/// A change that says from then on that something was done: it sets `.used`, or the row
/// is gone, or there.
#[derive(Clone)]
struct Mark<'p> {
    t: &'p Table,
    q: &'p Query,
    s: Span,
    does: Marks,
    /// The columns that it sets.
    cols: Vec<&'p str>,
    /// Which rows that are, as in `Save`, and with `in` instead of `==`.
    at: At<'p>,
    only: bool,
    among: At<'p>,
    /// Whether it changes nothing when someone else was faster, and says so.
    asks: bool,
    /// Or whether the whole request ends then.
    steps: bool,
    /// What keeps the database from taking this new row twice.
    unlike: Lines<'p>,
    ways: Ways,
    /// Whether a job does it, as in `Save`.
    later: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Marks {
    Sets,
    Deletes,
    Adds,
}
/// A change that is made twice when two requests do the same: `.points = .points + 10`,
/// or a new row.
#[derive(Clone)]
struct Twice<'p> {
    s: Span,
    /// What someone finds twice there.
    what: String,
    /// Of a new row, what is in it, and what keeps the database from taking it twice.
    at: At<'p>,
    unlike: Lines<'p>,
    gate: Origins<'p>,
    ways: Ways,
}
/// Through which part of each `if` it gets to a place, by the number of that, or past
/// which part, because that one returns.
type Ways = Rc<[(usize, usize, bool)]>;
/// Whether no request gets to both of these places.
fn apart(a: &Ways, b: &Ways) -> bool {
    a.iter().any(|a| b.iter().any(|b| a.0 == b.0 && match (a.2, b.2) {
        (true, true) => a.1 != b.1,
        (false, false) => false,
        _ => a.1 == b.1,
    }))
}
/// What a function does with what it is given.
#[derive(Clone, Default)]
struct Does<'p> {
    gives: Option<Val<'p>>,
    saves: Vec<Save<'p>>,
    adds: Vec<Add<'p>>,
    marks: Vec<Mark<'p>>,
    twice: Vec<Twice<'p>>,
    /// What has to be a secret.
    secrets: Vec<Origins<'p>>,
    /// Whether it changes any rows, and which ones others wait for from then on.
    writes: bool,
    locks: Locks,
    /// And which ones also when it gives `none`.
    sure: Locks,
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
    holds: Vec<Hold>,
    /// What was held somewhere in a function, for one call of it.
    carried: HashMap<(Span, usize, bool), Locks>,
    /// The rows that were found by something that no other row has.
    found: HashMap<Key<'p>, Vec<usize>>,
    numbers: HashMap<(Span, usize), usize>,
    names: Names<'p, Named<'p>>,
    /// How many loops this is in.
    loops: usize,
    /// What the conditions around this place look at, and the ones before an `else`.
    asked: Vec<Origins<'p>>,
    /// What is held where the function ends, and where it gives `none`.
    ends: Vec<Locks>,
    nones: Vec<Locks>,
    /// What is held after a condition that was true, or was not. The second half of an `and`
    /// can be what locks something, and it does not always run.
    halves: HashMap<(Span, bool), Locks>,
    /// Each with how much is in it, also deep inside.
    recipes: Vec<(Recipe<'p>, usize)>,
    cooked: HashMap<Recipe<'p>, usize>,
    /// How often the function returned so far, and what decides where it does.
    returns: usize,
    decides: Origins<'p>,
    /// The columns that were saved before, and whether a function was called that
    /// changes any rows.
    saved: Vec<(&'p str, &'p str, Span)>,
    handed: bool,
    ways: Vec<(usize, usize, bool)>,
    /// What each part of an `if` asks for, and what that comes from.
    tests: HashMap<(usize, usize), (&'p Cond, Origins<'p>)>,
    /// The same about the queries in it. Not there if that is hard to say.
    zero: HashMap<(usize, usize), Vec<AtZero>>,
    /// The changes after which it ends with an error where someone else was faster, and
    /// then nothing of all this happens.
    undone: HashSet<Span>,
    /// Whether this is a route, and not a function that others call.
    route: bool,
    /// Whether nothing can be locked when it starts. That also goes for a job.
    fresh: bool,
    /// Whether this looks at what a job does that gets started here.
    late: bool,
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
/// Whether a reply is an error, which undoes all that the route has changed.
fn undoes(e: &Expr) -> bool {
    matches!(&e.k, E::Call(f, args) if matches!(&f.k, E::Name(n) if match n.as_str() {
        "bad_request" | "not_found" | "forbidden" | "try_later" => true,
        "with_status" => matches!(args.first(), Some(Expr { k: E::Int(400..), .. })),
        _ => false,
    }))
}
/// What stands in a condition when these columns have these values: `.used`, or `gift.used`.
fn after<'a>(e: &'a Expr, set: &[(&str, &'a Expr)]) -> &'a Expr {
    let col = match &e.k {
        E::Col(c) => c,
        E::Field(on, c, _) if matches!(on.k, E::Name(_)) => c,
        _ => return e,
    };
    set.iter().find(|s| s.0 == col).map_or(e, |s| s.1)
}
fn looks_at<'a>(e: &'a Expr, set: &[(&str, &'a Expr)]) -> bool {
    let mut any = false;
    crate::walk::expr(e, &mut |e| any |= !std::ptr::eq(after(e, set), e));
    any
}
/// Whether a condition that was true, or was not, is that then as well. Each part does
/// it that has nothing to do with these columns.
fn stays<'a>(e: &'a Expr, is: bool, set: &[(&str, &'a Expr)]) -> bool {
    holds(e, set) == Some(is) || match &e.k {
        E::Not(x) => stays(x, !is, set),
        E::Bin(Op::And | Op::Or, a, b) => stays(a, is, set) && stays(b, is, set),
        _ => !looks_at(e, set),
    }
}
/// Whether a condition is true then, if the program says enough about that.
fn holds<'a>(e: &'a Expr, set: &[(&str, &'a Expr)]) -> Option<bool> {
    let to = |e: &'a Expr| after(e, set);
    match &e.k {
        E::Not(x) => holds(x, set).map(|is| !is),
        E::Bin(op @ (Op::And | Op::Or), a, b) => {
            let (a, b, enough) = (holds(a, set), holds(b, set), Some(*op == Op::Or));
            if a == enough || b == enough { enough } else { a.and(b) }
        }
        E::Bin(op @ (Op::Eq | Op::Ne), a, b) => same_value(to(a), to(b)).map(|same| same == (*op == Op::Eq)),
        E::Bin(op, a, b) => match (op, &to(a).k, &to(b).k) {
            (Op::Lt, E::Int(a), E::Int(b)) => Some(a < b),
            (Op::Le, E::Int(a), E::Int(b)) => Some(a <= b),
            (Op::Gt, E::Int(a), E::Int(b)) => Some(a > b),
            (Op::Ge, E::Int(a), E::Int(b)) => Some(a >= b),
            (Op::In, _, E::List(all)) => {
                let same: Option<Vec<_>> = all.iter().map(|b| same_value(to(a), b)).collect();
                same.map(|all| all.contains(&true))
            }
            _ => None,
        },
        _ => if let E::Bool(is) = to(e).k { Some(is) } else { None },
    }
}
fn same_value(a: &Expr, b: &Expr) -> Option<bool> {
    let choice = |e: &'_ Expr| if let E::Field(on, n, _) = &e.k { is_type(on).then(|| n.clone()) } else { None };
    Some(match (&a.k, &b.k) {
        (E::None, _) => return is_none(b),
        (_, E::None) => return is_none(a),
        (E::Int(a), E::Int(b)) => a == b,
        (E::Bool(a), E::Bool(b)) => a == b,
        (E::Str(_), E::Str(_)) => literal(a)? == literal(b)?,
        _ => choice(a)? == choice(b)?,
    })
}
/// Whether a value is `none`, if that is certain. The id of a row is not, and no moment.
fn is_none(e: &Expr) -> Option<bool> {
    match &e.k {
        E::None => Some(true),
        E::Int(_) | E::Bool(_) | E::Str(_) => Some(false),
        E::Field(on, n, _) if is_type(on) || n == "id" && matches!(&on.k, E::Name(on) if !INPUTS.contains(&on.as_str())) => Some(false),
        E::Call(f, _) if matches!(&f.k, E::Field(on, n, _) if n == "now" && matches!(&on.k, E::Name(on) if on == "time")) => Some(false),
        _ => None,
    }
}
/// Whether that is the name of an enum, as in `State.Open`.
fn is_type(e: &Expr) -> bool {
    matches!(&e.k, E::Name(n) if n.starts_with(|c: char| c.is_ascii_uppercase()))
}
fn mentions(e: &Expr, col: &str) -> bool {
    let mut has = false;
    crate::walk::expr(e, &mut |e| has |= matches!(&e.k, E::Col(c) if c == col));
    has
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
            ends: vec![],
            returns: 0,
            decides: Origins::default(),
            saved: vec![],
            handed: false,
            ways: vec![],
            tests: HashMap::new(),
            zero: HashMap::new(),
            undone: HashSet::new(),
            route: false,
            fresh: false,
            late: false,
            does: Does::default(),
            known: HashMap::new(),
            found: HashMap::new(),
            holds: vec![],
            carried: HashMap::new(),
            nones: vec![],
            halves: HashMap::new(),
            recipes: vec![],
            cooked: HashMap::new(),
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
        let of = self.sources.len();
        for (c, k) in &new.by {
            if let Some(k) = k.as_ref().filter(|_| new.table.is_some_and(|t| self.g.only_one(t, c))) {
                self.found.entry(k.clone()).or_default().push(of);
            }
        }
        self.sources.push(new);
        self.placed.insert(at, of);
        of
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
        let of = self.source((s, 0, 0), |_| Source { kind: Kind::Loaded, s, table: Some("User"), locked: Some(false), held: None, fresh: false, late: false, many: false, q: None, by: vec![], near: Rc::default(), link: None, maybe: false });
        self.row(of)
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
                        fresh: false,
                        late: false,
                        many: matches!(ty, Ty::List(_)),
                        q: None,
                        by: vec![],
                        near: Rc::default(),
                        link: None,
                        maybe: false,
                    });
                    let v = Val { key: Some(vec![Word::Path(name)]), ..f.row(of) };
                    f.bind(name, *s, v, false);
                }
            }
            if let Some(Access::Public(Some((n, s))) | Access::SignedIn(n, s, _)) = &r.access {
                let who = f.person(*s);
                f.bind(n, *s, who, false);
            }
            r.body.iter().for_each(|s| f.stmt(s));
        });
        self.once(None);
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
        self.ways.clear();
        self.undone.clear();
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
                let of = me.source((*s, 0, 0), |_| Source { kind: Kind::Given(i), s: *s, table, locked, held: None, fresh: false, late: false, many, q: None, by: vec![], near: Rc::default(), link: None, maybe: false });
                let v = Val { key: Some(vec![Word::Given(i)]), ..me.row(of) };
                me.bind(n, *s, v, false);
            }
            f.body.iter().for_each(|s| me.stmt(s));
        });
        let (mut ends, nones) = (std::mem::take(&mut self.ends), std::mem::take(&mut self.nones));
        if !Gen::returns(&f.body) {
            ends.push(self.does.locks);
        }
        self.joined(None, ends.iter().copied().chain(nones).collect());
        self.does.sure = self.does.locks;
        self.joined(None, ends);
        if self.fresh {
            self.once(Some(f).filter(|f| f.every().is_some()));
        }
        let does = self.done_with();
        self.known.insert(&f.name, Rc::new(does));
    }
    fn block(&mut self, body: &'p [Stmt]) {
        let ways = self.ways.len();
        self.scoped(|f| body.iter().for_each(|s| f.stmt(s)));
        self.ways.truncate(ways);
    }
    /// Keeps what a part of an `if` asks for.
    fn test(&mut self, at: (usize, usize), c: &'p Cond, from: &Origins<'p>) {
        let wrote = from.iter().map(|o| &self.sources[o.of]).filter(|w| matches!(w.kind, Kind::Wrote)).map(|w| w.s);
        let zero = if let Cond::If(e) = c { wrote.filter_map(|s| Some((s, self.at_zero(e, s)?))).collect() } else { vec![] };
        self.zero.insert(at, zero);
        self.tests.insert(at, (c, from.clone()));
    }
    /// Whether a condition can be false, and true, after the query at `s` has changed
    /// nothing. `None` if it does more with that number than to compare it.
    fn at_zero(&self, e: &'p Expr, s: Span) -> Option<[bool; 2]> {
        let its = |o: &Origin| self.sources[o.of].s == s && matches!(self.sources[o.of].kind, Kind::Wrote);
        let number = |e: &'p Expr| match &e.k {
            E::Int(n) => Some(*n),
            E::Db(..) if e.s == s => Some(0),
            E::Name(n) => self.names.find(n).filter(|x| x.v.from.len() == 1 && x.v.from.iter().all(|o| its(o) && o.how == How::Same)).map(|_| 0),
            _ => None,
        };
        match &e.k {
            E::Not(x) => self.at_zero(x, s).map(|[no, yes]| [yes, no]),
            E::Bin(Op::And, a, b) => self.at_zero(a, s).zip(self.at_zero(b, s)).map(|(a, b)| [a[0] || b[0], a[1] && b[1]]),
            E::Bin(Op::Or, a, b) => self.at_zero(a, s).zip(self.at_zero(b, s)).map(|(a, b)| [a[0] && b[0], a[1] || b[1]]),
            _ => {
                if let E::Bin(op, a, b) = &e.k {
                    if let Some((a, b)) = number(a).zip(number(b)) {
                        let is = match op {
                            Op::Eq => a == b,
                            Op::Ne => a != b,
                            Op::Lt => a < b,
                            Op::Le => a <= b,
                            Op::Gt => a > b,
                            Op::Ge => a >= b,
                            _ => return None,
                        };
                        return Some([!is, is]);
                    }
                }
                let mut about = false;
                crate::walk::expr(e, &mut |x| about |= match &x.k {
                    E::Db(..) => x.s == s,
                    E::Name(n) => self.names.find(n).is_some_and(|x| x.v.from.iter().any(its)),
                    // A function can give whether that worked.
                    E::Call(f, _) => matches!(f.k, E::Name(_)),
                    _ => false,
                });
                (!about).then_some([true, true])
            }
        }
    }
    /// If one of these did not work, the request ends with an error.
    fn undone(&mut self, from: &Origins<'p>) {
        self.undone.extend(from.iter().map(|o| self.sources[o.of].s));
    }
    /// Runs what only happens in this part of an `if`.
    fn way<X>(&mut self, way: (usize, usize, bool), f: impl FnOnce(&mut Self) -> X) -> X {
        self.ways.push(way);
        let x = f(self);
        self.ways.pop();
        x
    }
    /// Runs one way through an `if`, and keeps in `ends` what is locked at the end of it.
    fn until<X>(&mut self, ends: &mut Vec<Locks>, f: impl FnOnce(&mut Self) -> X) -> X {
        let before = self.does.locks;
        let x = f(self);
        ends.push(std::mem::replace(&mut self.does.locks, before));
        x
    }
    /// After it, only that is locked which each way there has locked. Not what a condition
    /// locks that comes after another one. All of them have what was locked `before` as
    /// well, and with that at the start, it is not added again.
    fn joined(&mut self, before: Locks, ends: Vec<Locks>) {
        self.does.locks = before;
        let ends = ends.into_iter().map(|l| self.held(l).map(|h| h.lock.clone()).collect::<Vec<_>>());
        let both = ends.reduce(|a, b| {
            let one = |x: &Rc<[usize]>| -> Vec<Rc<[usize]>> {
                if b.contains(x) { vec![x.clone()] } else { b.iter().filter(|y| !a.contains(y)).map(|y| x.iter().chain(y.iter()).copied().collect()).collect() }
            };
            a.iter().flat_map(one).take(MOST).collect()
        });
        both.into_iter().flatten().for_each(|l| self.hold(l));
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
                let of = self.number((all.first().map_or((0, 0), |a| a.0.value().s), usize::MAX - 1));
                let (ways, before, mut ends) = (self.ways.len(), self.does.locks, vec![]);
                for (i, (c, yes)) in all.iter().enumerate() {
                    let v = self.cond(c, |f| f.until(&mut ends, |f| f.way((of, i, true), |f| f.block(yes)))).0;
                    // What comes after that does not come after this one.
                    if Gen::returns(yes) {
                        ends.pop();
                    }
                    self.test((of, i), c, &v.from);
                    self.ways.push((of, i, false));
                    if yes.iter().any(|s| matches!(s, Stmt::Return(_, Some(e)) if undoes(e))) {
                        // Not `== 5`, which goes on after a query that has changed nothing.
                        let open: Vec<_> = self.zero[&(of, i)].iter().filter(|z| z.1[0]).map(|z| z.0).collect();
                        self.undone(&v.from.iter().filter(|o| !open.contains(&self.sources[o.of].s)).copied().collect::<BTreeSet<_>>().into());
                    }
                    self.ask(&v.from);
                    // Only one of these happens.
                    after.extend(self.saved.drain(saved..));
                }
                self.until(&mut ends, |f| f.block(no));
                if Gen::returns(no) {
                    ends.pop();
                }
                self.joined(before, ends);
                self.ways.truncate(ways);
                self.ways.extend(all.iter().enumerate().filter(|a| Gen::returns(&a.1 .1)).map(|(i, _)| (of, i, false)));
                self.saved.append(&mut after);
                if self.returns > returns {
                    self.decides = self.made([self.decides.clone()].into_iter().chain(self.asked[asked..].iter().cloned()), How::Worked);
                }
                self.asked.truncate(asked);
            }
            Stmt::For(l, body) => {
                let over = self.value(&l.over);
                self.loops += 1;
                let locks = self.does.locks;
                // What one turn leaves behind, the next one finds.
                for _ in 0..if self.loops == 1 { 2 } else { 1 } {
                    let made = self.scoped(|f| {
                        let made = f.turn(l, &over);
                        // It only gets here for rows that the query asks for.
                        let row = |col, how| made.iter().map(move |m| Origin { of: m.0, col, how });
                        let mut asks = f.tested(&Rc::new(row(None, How::Same).collect()));
                        asks.extend(row(Some(THIS), How::Worked).filter(|o| f.sources[o.of].table.is_some()));
                        f.under(asks, |f| f.block(body));
                        made
                    });
                    self.passed(&made);
                }
                self.loops -= 1;
                // There can be nothing in that list.
                self.does.locks = locks;
            }
            Stmt::Return(_, e) => {
                self.returns += 1;
                let v = e.as_ref().map(|e| self.value(e));
                if e.as_ref().is_some_and(|e| matches!(e.k, E::None)) {
                    self.nones.push(self.does.locks);
                } else if let Some(held) = v.as_ref().and_then(|v| v.held) {
                    self.nones.push(self.does.locks);
                    self.ends.push(Some(held));
                } else {
                    self.ends.push(self.does.locks);
                }
                let Some(v) = v.map(|v| Val { held: None, ..v }) else { return };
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
        let [yes_has, no_has] = match c {
            Cond::If(e) => [true, false].map(|is| self.met(e, is)),
            Cond::Let(..) => [self.also(v.held), self.does.locks],
        };
        self.does.locks = yes_has;
        let x = self.under(self.asks(&v.from), |f| f.scoped(|f| {
            if let Cond::Let(n, s, _) = c {
                f.bind(n, *s, v.clone(), false);
            }
            yes(f)
        }));
        found.into_iter().for_each(|of| _ = self.sources[of].by.pop());
        self.does.locks = no_has;
        (v, x)
    }
    /// What is held where this condition was true, or where it was not.
    fn met(&self, e: &Expr, is: bool) -> Locks {
        if let E::Not(x) = &e.k { self.met(x, !is) } else { self.halves.get(&(e.s, is)).copied().unwrap_or(self.does.locks) }
    }
    /// What is held with these as well.
    fn also(&mut self, more: Locks) -> Locks {
        let all: Vec<_> = self.held(more).map(|h| h.lock.clone()).collect();
        all.into_iter().rev().fold(self.does.locks, |at, l| self.with(at, l))
    }
    /// Runs the second half of an `and`, an `or` or a `??`, which comes after the first one
    /// was true, or was not.
    fn half(&mut self, (whole, a, b): (Span, &'p Expr, &'p Expr), is: bool, f: impl FnOnce(&mut Self) -> Val<'p>) -> Val<'p> {
        let locks = self.does.locks;
        self.does.locks = self.met(a, is);
        let v = f(self);
        let both = self.met(b, is);
        self.halves.insert((whole, is), both);
        self.halves.insert((whole, !is), locks);
        self.does.locks = locks;
        v
    }
    /// What something is called that is worked out from these. None if one of them has no name.
    fn cook(&mut self, how: String, of: &[Option<Key<'p>>]) -> Option<Key<'p>> {
        let recipe = (how, of.iter().cloned().collect::<Option<Vec<_>>>()?);
        let inside = |w: &Word| if let Word::Made(n) = w { self.recipes[*n].1 } else { 1 };
        let much = recipe.1.iter().flatten().map(inside).sum::<usize>() + 1;
        if much > MOST_ORIGINS {
            return None;
        }
        let next = self.recipes.len();
        let n = *self.cooked.entry(recipe.clone()).or_insert(next);
        if n == next {
            self.recipes.push((recipe, much));
        }
        Some(vec![Word::Made(n)])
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
        cols.extend(from.iter().map(|o| match o.col {
            None if self.whole(o) => Origin { col: Some(if any(o) { ANY } else { THIS }), how: How::Worked, ..*o },
            _ => *o,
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
            held: None,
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
                let how = parts.iter().map(|p| if let Part::Lit(l) = p { format!("{l:?}") } else { "_".into() }).collect();
                let key = self.cook(how, &all.iter().map(|v| v.key.clone()).collect::<Vec<_>>());
                Val { key, ..self.worked(all) }
            }
            // `form`, `settings`, or the choices of an enum.
            E::Name(n) => self.names.find(n).map_or_else(|| Val { key: Some(vec![Word::Field(n)]), ..Val::default() }, |x| x.v.clone()),
            E::Col(_) => Val::default(),
            E::Try(x) => {
                self.nones.push(self.does.locks);
                let v = self.value(x);
                self.does.locks = self.also(v.held);
                // Without a row like that it stops here, or when a function gives
                // `none` because of something. Not because of what the value is.
                for o in v.from.iter().filter(|o| o.col.is_none()) {
                    self.sources[o.of].maybe = false;
                }
                let mut asks = self.tested(&v.from);
                asks.extend(v.from.iter().filter(|o| !self.whole(o) && o.how != How::Same));
                asks.extend(v.from.iter().filter(|o| self.whole(o)).map(|o| Origin { col: Some(THIS), how: How::Worked, ..*o }));
                if !asks.is_empty() {
                    self.decides = self.made([self.decides.clone(), Rc::new(asks)], How::Worked);
                }
                // In a function, it goes on where that was called.
                if self.route {
                    self.undone(&v.from);
                }
                v
            }
            E::Field(on, n, _) => {
                let v = self.value(on);
                self.field(v, n)
            }
            E::Bin(Op::Else, first, b) => {
                let a = self.value(first);
                let b = self.half((e.s, first, b), false, |f| f.under(f.asks(&a.from), |f| f.value(b)));
                self.either(&a, &b)
            }
            E::Bin(op, a, b) => {
                let x = self.value(a);
                let y = if matches!(op, Op::And | Op::Or) {
                    self.half((e.s, a, b), *op == Op::And, |f| f.under(f.asks(&x.from), |f| f.value(b)))
                } else {
                    self.value(b)
                };
                if let (Op::Eq | Op::Ne, Some(held)) = (op, x.held.filter(|_| matches!(b.k, E::None)).or(y.held.filter(|_| matches!(a.k, E::None)))) {
                    let there = self.also(Some(held));
                    self.halves.insert((e.s, *op == Op::Ne), there);
                }
                let key = self.cook(format!("{op:?}"), &[x.key.clone(), y.key.clone()]);
                let all = [x, y];
                // `settings.link_key.sign("post {id}") == sig`
                let signed = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(key, m, _) if m == "sign" && server_says(key)));
                for (other, v) in [b, a].into_iter().zip(&all) {
                    if matches!(op, Op::Eq | Op::Ne) && signed(other) {
                        self.secret(&v.from);
                    }
                }
                Val { key, ..self.worked(all) }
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
                let (of, ways, locks, mut ends) = (self.number((e.s, usize::MAX)), self.ways.len(), self.does.locks, vec![]);
                for (i, (c, yes)) in all.iter().enumerate() {
                    let (asks, v) = self.cond(c, |f| f.until(&mut ends, |f| f.way((of, i, true), |f| f.value(yes))));
                    self.test((of, i), c, &asks.from);
                    self.ways.push((of, i, false));
                    self.ask(&asks.from);
                    out = Some(out.map_or(v.clone(), |o| self.either(&o, &v)));
                    // What decides it is in it too.
                    if let Cond::If(_) = c {
                        asked.push(asks);
                    }
                }
                let no = self.until(&mut ends, |f| f.value(no));
                self.joined(locks, ends);
                self.ways.truncate(ways);
                self.asked.truncate(before);
                let out = out.map_or(no.clone(), |o| self.either(&o, &no));
                Val { from: self.made([out.from.clone(), self.worked(asked).from], How::Same), ..out }
            }
            E::Match(on, arms) => {
                let on = self.value(on);
                let (of, mut ends) = (self.number((e.s, usize::MAX)), vec![]);
                let all: Vec<_> = self.under(self.asks(&on.from), |f| arms.iter().enumerate().map(|(i, a)| f.until(&mut ends, |f| f.way((of, i, true), |f| f.value(&a.2)))).collect());
                self.joined(self.does.locks, ends);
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
                    let locks = self.does.locks;
                    self.scoped(|f| {
                        f.turn(l, &over);
                        f.nodes(kids);
                    });
                    self.does.locks = locks;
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
        self.sources[of].table.is_none_or(|t| n == "id" || n == ANY || n == THIS || self.g.by_column.contains_key(&(t, n)))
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
            // What was asked for all of them goes for this one.
            None if by.is_empty() => self.sources[of].by.clone(),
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
            of = self.source((*s, of, 0), |f| Source { kind: Kind::Loaded, s: *s, table: Some(&to.name), locked: Some(false), q: None, by: vec![("id", id)], near: Rc::default(), link: Some((of, link)), ..f.sources[of].clone() });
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
        let locks = self.does.locks;
        let v = self.comp_of(c);
        self.does.locks = locks;
        v
    }
    fn comp_of(&mut self, c: &'p Comp) -> Val<'p> {
        self.scoped(|f| {
            let mut turns = vec![];
            for l in &c.turns {
                let over = f.value(&l.over);
                turns.extend(f.turn(l, &over));
            }
            let found = c.cond.as_ref().map_or(vec![], |e| f.found_by(e));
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
            // It has all of them in it, and no longer one. Or all with this id.
            let mut some: Vec<(usize, usize)> = vec![];
            for (one, all) in turns.iter().filter(|t| found.contains(&t.0) && !turns.iter().any(|x| x.0 == t.1)) {
                let by = f.sources[*one].by.clone();
                some.push((*one, f.source((c.value.s, *all, usize::MAX), |f| Source { kind: Kind::OneOf(*all), many: true, by, ..f.sources[*all].clone() })));
            }
            found.into_iter().for_each(|of| _ = f.sources[of].by.pop());
            let from = from.iter().map(|o| {
                let mut of = o.of;
                while let Some((_, all)) = some.iter().chain(&turns).find(|t| t.0 == of) {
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
                // Today is the same day for everyone. No two of them come at the same moment.
                let key = if ns == "time" && m != "now" { self.cook(format!("time.{m}"), &args.iter().map(|a| a.key.clone()).collect::<Vec<_>>()) } else { None };
                return Val { key, ..Val::default() };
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
                let all = v.from.iter().filter(|o| self.whole(o)).map(|o| (o, &self.sources[o.of])).filter(|(_, x)| x.many || x.maybe);
                Val::of(Rc::new(all.map(|(o, x)| Origin { col: Some(if x.many { ANY } else { THIS }), how: How::Worked, ..*o }).collect()))
            }
            _ => {
                let mut key = v.key.clone().filter(|_| args.is_empty());
                key.iter_mut().for_each(|k| k.push(Word::Fixed(format!("{m}()"))));
                if !args.is_empty() {
                    let of: Vec<_> = [&v].into_iter().chain(&args).map(|a| a.key.clone()).collect();
                    key = self.cook(format!("{m}()"), &of);
                }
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
            marks: does.marks.iter().map(|x| Mark { later: true, ..x.clone() }).collect(),
            twice: does.twice.clone(),
            secrets: does.secrets.clone(),
            ..Does::default()
        };
        self.late = true;
        self.done(&later, args, s);
        self.late = false;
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
            let from = if add.new { self.made([from, here.clone()], How::Worked) } else { from };
            let gate = self.moved(&add.gate, args, s);
            let gate = self.made([gate, here.clone()], How::Worked);
            self.added(Add { from, gate, ..*add });
        }
        for from in &does.secrets {
            let from = self.moved(from, args, s);
            self.secret(&from);
        }
        for m in &does.marks {
            let mut all = |of: &At<'p>| of.iter().map(|(c, v)| (*c, self.moved_val(v, args, s))).collect();
            let (at, among) = (all(&m.at), all(&m.among));
            let ways = self.moved_ways(&m.ways, args, s);
            self.mark(Mark { at, among, ways, ..m.clone() });
        }
        for x in &does.twice {
            let gate = self.moved(&x.gate, args, s);
            let (gate, ways) = (self.made([gate, here.clone()], How::Worked), self.moved_ways(&x.ways, args, s));
            let at = x.at.iter().map(|(c, v)| (*c, self.moved_val(v, args, s))).collect();
            self.twice(Twice { gate, ways, at, ..x.clone() });
        }
        let gives = does.gives.as_ref().map_or(Val::default(), |v| self.moved_val(v, args, s));
        let before = self.does.locks;
        let [sure, all] = [does.sure, does.locks].map(|locks| {
            self.does.locks = before;
            let locks: Vec<_> = self.held(locks).map(|h| h.lock.clone()).collect();
            for l in locks.iter().rev() {
                let l = self.moved_lock(l, args, s);
                self.hold(l);
            }
            self.does.locks
        });
        self.does.locks = sure;
        Val { held: all.filter(|_| all != sure), ..gives }
    }
    /// Each call is another way there.
    fn moved_ways(&mut self, ways: &Ways, args: &[Val<'p>], s: Span) -> Ways {
        let mut all = self.ways.clone();
        for w in ways.iter() {
            let of = self.number((s, w.0 + 1));
            if let Some((c, from)) = self.tests.get(&(w.0, w.1)).cloned() {
                let from = self.moved(&from, args, s);
                self.tests.insert((of, w.1), (c, from));
            }
            if let Some(zero) = self.zero.get(&(w.0, w.1)).cloned() {
                self.zero.insert((of, w.1), zero);
            }
            all.push((of, w.1, w.2));
        }
        all.into()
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
                let all = self.moved_source(all, args, s);
                all.into_iter().map(|o| {
                    let one = self.out_of(o.of, (s, o.of, of + 1), &by);
                    // All with one id are still many. A row that is not one out of them stays as it is.
                    if one != o.of {
                        self.sources[one].many |= source.many;
                    }
                    Origin { of: one, ..o }
                }).collect()
            }
            Kind::Loaded | Kind::Path(_) | Kind::Wrote => {
                // Each call loads a row of its own.
                let at = (s, of, usize::MAX);
                if !self.placed.contains_key(&at) {
                    let (by, near) = (by(self), source.near.iter().filter_map(|k| self.moved_key(k, args, s)).collect());
                    let held = self.moved_held(source.held, source.fresh, args, s);
                    self.source(at, |f| Source { by, near, held, fresh: source.fresh || f.fresh, late: source.late || f.late, ..source });
                }
                vec![Origin { of: self.placed[&at], col: None, how: How::Same }]
            }
        }
    }
    fn moved_lock(&mut self, lock: &[usize], args: &[Val<'p>], s: Span) -> Rc<[usize]> {
        lock.iter().flat_map(|l| self.moved_source(*l, args, s)).map(|o| o.of).collect()
    }
    /// Unless that is all, what was locked before the call counts too.
    fn moved_held(&mut self, held: Locks, fresh: bool, args: &[Val<'p>], s: Span) -> Locks {
        let (mut at, mut left) = (held, vec![]);
        let mut now = loop {
            let Some(h) = at else { break self.does.locks.filter(|_| !fresh) };
            if let Some(done) = self.carried.get(&(s, h, fresh)) {
                break *done;
            }
            left.push(h);
            at = self.holds[h].before;
        };
        for h in left.into_iter().rev() {
            let lock = self.moved_lock(&self.holds[h].lock.clone(), args, s);
            now = self.with(now, lock);
            self.carried.insert((s, h, fresh), now);
        }
        now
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
                Word::Made(n) => {
                    let (how, of) = self.recipes[*n].0.clone();
                    let of: Vec<_> = of.iter().map(|k| self.moved_key(k, args, s)).collect();
                    self.cook(how, &of)?
                }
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
        let (mut at, mut only, mut among, mut near) = (vec![], true, vec![], vec![]);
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
                None => {
                    let v = if let E::Bin(Op::In, _, all) = &e.k { self.value(all) } else { self.value(e) };
                    if let E::Bin(Op::In, a, _) = &e.k {
                        among.extend(col(a).map(|c| (c, v)));
                    }
                    self.compared(e, &mut near);
                    only = false;
                }
            }
        }
        self.values(q.of.iter().chain(&q.limit).chain(&q.offset));
        if let Some(code) = q.whom.as_ref().and_then(|w| w.code.as_ref()) {
            let code = self.value(code);
            self.secret(&code.from);
        }
        let t = self.g.table(&q.table).filter(|t| t.stored);
        // `for user`, where nobody else sees any of them.
        if let (Some(Whom { who: Some(who), code: None, .. }), Some(t)) = (&q.whom, t.filter(|t| self.g.only_theirs(t))) {
            let who = self.value(who);
            let id = self.field(who, "id");
            match self.g.person_of(t) {
                Some((c, _)) if !at.iter().any(|a| a.0 == c && a.1 == id) => at.push((c, id)),
                Some(_) => {}
                None => near.extend(id.key),
            }
        }
        if let (Some(t), "delete") = (t, op) {
            self.changed(t, q, s, Marks::Deletes, (at.into(), only, among.into()), None);
            return self.wrote(s);
        }
        if op == "update" {
            let at: Rc<[_]> = at.into();
            self.does.writes = true;
            // Whether there is no doubt which row that is. How many there are in the
            // list that it comes from does not matter.
            let rows = |from: &Origins<'p>| from.iter().filter(|o| o.col != Some(ANY)).copied().collect::<Vec<_>>();
            let sure = t.is_some_and(|t| at.iter().all(|(c, v)| rows(&v.from).len() < 2 || !self.g.only_one(&t.name, c)));
            let fields = q.fields.iter().map(|(n, _, e)| (n, e, None));
            let mut set = vec![];
            for (col, e, path) in fields.chain(q.paths.iter().map(|p| (&p.names[0].0, &p.value, Some(p)))) {
                let v = self.value(e);
                set.extend(path.is_none().then(|| (col.as_str(), v.clone())));
                let Some(t) = t else { continue };
                let again = self.saved.iter().any(|x| x.0 == t.name && x.1 == *col && x.2 != s);
                self.saved.push((&t.name, col, s));
                let better = own_column(e, col).filter(|_| path.is_none() && sure && !again && !self.handed).filter(|x| {
                    let from = rows(&self.value(x).from);
                    !from.is_empty() && from.iter().all(|o| self.same_row(t, &at, only, o.of))
                });
                self.judge(Save { t, q, col, e, path, from: v.from, at: at.clone(), only, gate: self.gate(), better: better.map(|e| e.s), again, later: false });
            }
            if let Some(t) = t {
                // `.state = State.Accepted`, after a look at how many are.
                let one_more = |o: &&Origin| o.col == Some(ANY) && self.sources[o.of].by.iter().any(|(c, k)| k.is_some() && set.iter().any(|(n, v)| n == c && v.key == *k));
                let from = Rc::new(self.gate().iter().filter(one_more).copied().collect());
                self.added(Add { t, s, from, gate: self.gate(), new: false, later: false });
                let taken = set.iter().find(|(_, v)| self.mine(v)).map(|x| x.0);
                let many = !at.iter().any(|(c, _)| self.g.only_one(&t.name, c));
                let by = at.iter().map(|(c, v)| (*c, v.key.clone())).collect();
                self.changed(t, q, s, Marks::Sets, (at, only, among.into()), taken);
                let of = self.source((s, 1, 0), |_| Source { kind: Kind::Loaded, s, table: Some(&t.name), locked: Some(true), held: None, fresh: true, late: false, many, q: Some(q), by, near: near.into(), link: None, maybe: false });
                self.hold([of].into());
            }
            return self.wrote(s);
        }
        let new = self.values(q.fields.iter().map(|f| &f.2));
        let Some(t) = t else { return Val::default() };
        if op == "insert" {
            // `total: last.total + form.amount` counts on from the row before.
            let on = q.fields.iter().zip(&new).flat_map(|((c, ..), v)| v.from.iter().filter(move |o| o.how == How::Worked && o.col == Some(c)));
            let on = on.filter(|o| o.col.is_some_and(|c| self.counted(&t.name, c) && !self.refused(t, c))).map(|o| Origin { col: Some(ANY), ..*o }).collect();
            let asks = q.fields.iter().zip(&new).map(|((c, ..), v)| {
                let mut asks = self.asks(&v.from);
                // Two with the same number are refused, also when that comes from how many there are.
                asks.retain(|o| o.col != Some(ANY) || !self.counted(&t.name, c) || !self.refused(t, c));
                Rc::new(asks)
            });
            let from = self.made(asks.chain([Rc::new(on), self.gate()]), How::Worked);
            self.added(Add { t, s, from, gate: self.gate(), new: true, later: false });
            let at = q.fields.iter().zip(&new).map(|(f, v)| (f.0.as_str(), v.clone())).collect();
            self.changed(t, q, s, Marks::Adds, (at, false, Rc::default()), None);
        }
        let one = at.iter().any(|(c, _)| self.g.only_one(&t.name, c));
        let by_id = only && matches!(at[..], [("id", _)]);
        // What a total was made of.
        let mut cols = vec![];
        q.of.iter().chain(q.fields.iter().map(|f| &f.2).filter(|_| op == "group")).for_each(|e| sql::ways(e, &mut |p| cols.push(p)));
        let whole = ["one", "all", "insert"].contains(&op);
        // Being empty has to say something about what is counted: no teams, so nobody in them.
        let maybe = q.lock.is_some() && if op == "one" { !by_id } else { !only || at.len() > 1 };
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
            held: f.does.locks,
            fresh: f.fresh,
            late: false,
            many: !one && op != "one" && op != "insert",
            q: (op != "insert").then_some(q),
            by: if op == "insert" { q.fields.iter().zip(&new).map(|(f, v)| (f.0.as_str(), v.key.clone())).collect() } else { at.into_iter().map(|(c, v)| (c, v.key)).collect() },
            near: near.into(),
            link: None,
            maybe,
        });
        if q.lock.is_some() {
            self.hold([of].into());
        }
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

    /// What a condition compares with. Not `!=`, which says what it is not about.
    fn compared(&mut self, e: &'p Expr, all: &mut Vec<Key<'p>>) {
        match &e.k {
            E::Bin(Op::And | Op::Or, a, b) => [a, b].into_iter().for_each(|x| self.compared(x, all)),
            // Only a name, because there can be a whole query. What else is not in the row
            // itself can be something else for everyone.
            E::Bin(op, a, b) if *op != Op::Ne => for x in [a, b] {
                let mut own = false;
                crate::walk::expr(x, &mut |e| own |= matches!(e.k, E::Col(_)));
                let key = if spelled(x).is_some() { self.value(x).key } else if own { None } else { Some(vec![Word::Name(self.number((x.s, 0)))]) };
                all.extend(key);
            },
            _ => {}
        }
    }
    /// From here on, others wait who want to lock or change this too.
    fn hold(&mut self, lock: Rc<[usize]>) {
        self.does.locks = self.with(self.does.locks, lock);
    }
    fn with(&mut self, before: Locks, lock: Rc<[usize]>) -> Locks {
        // Each call of a function brings its own, also when that is the same row once more.
        let about = |l: &[usize]| l.iter().map(|l| &self.sources[*l]).map(|l| (l.table, l.many, &l.by)).collect::<Vec<_>>();
        let (new, all) = (about(&lock), before.map_or(0, |b| self.holds[b].all));
        if all == MOST || self.held(before).any(|h| h.lock.len() == lock.len() && about(&h.lock) == new) {
            return before;
        }
        self.holds.push(Hold { lock, before, all: all + 1 });
        Some(self.holds.len() - 1)
    }
    /// The last one first.
    fn held(&self, at: Locks) -> impl Iterator<Item = &Hold> {
        let all = &self.holds;
        std::iter::successors(at, |h| all[*h].before).map(|h| &all[h])
    }
    /// Whether a value is the id of whoever makes the request, also in a function that
    /// is given that as `SignedIn`.
    fn mine(&self, v: &Val<'p>) -> bool {
        let is = |o: &Origin| o.col == Some("id") && o.how == How::Same && matches!(&self.sources[o.of], Source { table: Some("User"), locked: Some(false), q: None, link: None, .. });
        v.from.len() == 1 && v.from.iter().all(is)
    }
    /// Whether others already waited for this request when it loaded this row. That takes
    /// a lock on a row that everyone needs who gets to this one: the course of the
    /// bookings that it counts, and not the gift that someone gives with it. For a row that
    /// is `new`, a lock on all that are there keeps nobody from adding the first one.
    /// `gate` is what decides that it gets this far.
    fn waited(&self, of: usize, new: bool, gate: &Origins<'p>) -> bool {
        let row = &self.sources[of];
        let behind = if row.held.is_none() { Default::default() } else { self.behind(of, true) };
        let all = |l: usize| new && self.sources[l].many && self.sources[l].table == row.table;
        self.held(row.held).any(|h| h.lock.iter().all(|l| !all(*l) && self.shared(*l, &behind) && self.there(*l, gate)))
    }
    /// Whether it only gets this far when there was such a row to lock.
    fn there(&self, lock: usize, gate: &Origins<'p>) -> bool {
        !self.sources[lock].maybe || gate.len() >= MOST_ORIGINS || gate.iter().any(|o| o.of == lock)
    }
    fn shared(&self, lock: usize, behind: &Behind<'_, 'p>) -> bool {
        let row = &self.sources[lock];
        // What nobody can tell can be another one for each of them.
        let same = |k: Option<&Key<'p>>| self.settled(k, behind, 4);
        let one = |c: &str| row.table.is_some_and(|t| self.g.only_one(t, c));
        // `.id in form.ids` can find other rows than those that someone else locks.
        row.by.iter().all(|b| same(b.1.as_ref())) && row.near.iter().all(|k| same(Some(k))) || row.by.iter().any(|b| one(b.0) && same(b.1.as_ref()))
    }
    /// What is the same for all who find the row `of`: what it was found by, the rows that
    /// only they have, what these were found by, and so on. With `near`, also what a condition
    /// only has to do with.
    fn behind(&self, of: usize, near: bool) -> Behind<'_, 'p> {
        let (mut rows, mut keys, mut next) = (vec![of], vec![], 0);
        while let Some(r) = rows.get(next).copied() {
            next += 1;
            // Also as one out of a list.
            let lists = std::iter::successors(Some(r), |r| if let Kind::OneOf(all) = self.sources[*r].kind { Some(all) } else { None });
            for k in lists.map(|r| &self.sources[r]).flat_map(|r| r.by.iter().filter_map(|b| b.1.as_ref()).chain(r.near.iter().filter(|_| near))) {
                let its = match k[..] {
                    [Word::Row(x), Word::Field(c)] if self.sources[x].table.is_some_and(|t| self.g.only_one(t, c)) => Some(x),
                    _ => None,
                };
                keys.push(k);
                for x in its.iter().chain(self.found.get(k).into_iter().flatten()) {
                    if rows.len() < MOST && !rows.contains(x) {
                        rows.push(*x);
                    }
                }
            }
        }
        (rows, keys)
    }
    /// How many rows a query has changed.
    fn wrote(&mut self, s: Span) -> Val<'p> {
        let of = self.source((s, 0, 0), |_| Source { kind: Kind::Wrote, s, table: None, locked: None, held: None, fresh: false, late: false, many: false, q: None, by: vec![], near: Rc::default(), link: None, maybe: false });
        self.row(of)
    }

    /// Whether an update changes the row that `of` is. Only if that is certain:
    /// it can be about another row, that gets a value from this one.
    fn same_row(&self, t: &Table, at: &[(&'p str, Val<'p>)], only: bool, of: usize) -> bool {
        let row = &self.sources[of];
        // `.id == note.id`
        let its = |o: &Origin, c: &str| o.col == Some(c) && o.how == How::Same && self.once_more(o.of, of);
        if at.iter().any(|(c, v)| self.g.only_one(&t.name, c) && v.from.iter().any(|o| its(o, c))) {
            return true;
        }
        let same = |c: &str| row.by.iter().any(|(n, k)| *n == c && k.is_some() && at.iter().any(|(m, v)| m == n && v.key == *k));
        // It was found by something that no other row has.
        let one = row.by.iter().any(|b| self.g.only_one(&t.name, b.0) && same(b.0)) || t.uniques.iter().any(|l| l.iter().all(|c| same(&c.0)));
        // Or the update asks for just what the row was found by.
        one || !row.many && only && at.len() == row.by.len() && at.iter().all(|a| same(a.0))
    }

    /// Whether `x` is the row `of`, or that one loaded once more: with `.id == gift.id`,
    /// or by the same thing, which only one row has.
    fn once_more(&self, mut x: usize, of: usize) -> bool {
        for _ in 0..4 {
            let (now, row) = (&self.sources[x], &self.sources[of]);
            let one = |c: &str| now.table.is_some_and(|t| self.g.only_one(t, c));
            if x == of || now.table == row.table && now.by.iter().any(|b| b.1.is_some() && one(b.0) && row.by.contains(b)) {
                return true;
            }
            let from = now.by.iter().find_map(|(c, k)| match k.as_deref() {
                Some([Word::Row(r), Word::Field(f)]) if f == c && one(c) && self.sources[*r].table == now.table => Some(*r),
                _ => None,
            });
            let Some(from) = from else { return false };
            x = from;
        }
        false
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
        // What a job has looked at itself was judged there.
        let open = |of: usize| matches!(self.sources[of], Source { locked: Some(locked), late: false, .. } if save.later || !locked);
        let free = |o: &&Origin| open(o.of) && self.same_row(t, &save.at, save.only, o.of);
        // Unless it has looked again, after it has locked the row.
        let sure = |of: usize| save.gate.iter().any(|x| x.col == Some(save.col) && !open(x.of) && self.once_more(x.of, of));
        let looked = save.gate.iter().find(|o| o.col == Some(save.col) && self.sources[o.of].table == Some(&t.name) && free(o) && !sure(o.of)).map(|o| o.of);
        if let Some(o) = ours.iter().find(free) {
            // It is not enough that the update works it out, if this has asked for it before.
            return self.lost(&Save { better: save.better.filter(|_| looked.is_none()), again: save.again || looked.is_some(), ..save }, o.of);
        }
        // `if course.taken >= course.places { return full() }`, and then
        // `.taken = .taken + 1`, unless the update asks for that itself.
        let has = |e: &Expr| mentions(e, save.col);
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
    fn with_lock(&self, (t, q): (&Table, &Query), of: usize) -> String {
        let line = |s: Span| one_line(self.g.src, &self.g.p.comments, s);
        let load = line(self.sources[of].s);
        match (load.strip_suffix(')'), &q.filter) {
            (Some(start), _) if load.len() < 160 && ["db.one(", "db.all("].iter().any(|x| load.starts_with(x)) => format!("{start} lock)"),
            // The update knows how to find it too.
            (_, Some(e)) => format!("db.one({} where {} lock)", t.name, line(e.s)),
            _ => format!("db.one({} where .id == id lock)", t.name),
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
        let load = self.with_lock((save.t, save.q), of);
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
        let row = |o: &Origin| &self.sources[o.of];
        let asks = |o: &&Origin| o.col.is_some_and(|c| c == ANY || row(o).many && !self.refused(add.t, c)) && row(o).table == Some(&add.t.name);
        // What a job has looked at itself was judged there. It can have looked at the same
        // as what started it, and at no less.
        let again = |o: &Origin| add.from.iter().filter(asks).any(|x| row(x).late && row(x).by.iter().all(|b| b.1.is_some() && row(o).by.contains(b)));
        // Or it was a quick look, and the same one comes again after the lock.
        let whole = |of: usize| {
            let x = &self.sources[of];
            x.near.is_empty() && x.q.is_some_and(|q| q.limit.is_none() && q.offset.is_none() && q.filter.as_ref().map_or(0, |e| crate::walk::row(Op::And, e).len()) <= x.by.len())
        };
        let once_more = |o: &Origin| add.from.iter().filter(asks).any(|x| x.of != o.of && whole(x.of) && row(x).by.iter().all(|b| b.1.is_some() && row(o).by.contains(b)) && self.waited(x.of, true, &add.gate));
        let seen = add.from.iter().filter(asks).find(|o| row(o).fresh && !self.only_there(o.of) && if add.later { !row(o).late && !again(o) } else { !self.waited(o.of, true, &add.gate) && !once_more(o) });
        if let Some(o) = seen {
            if add.later {
                self.g.err("OP407", format!("A job adds to `{}` here, after what started it has looked at what is in there. Others can do the same in between.", add.t.name), add.s).help =
                    Some("Look at that in the job, after it has loaded a row that they share with `lock`. If there can only be one, say so in the table with `unique`.".into());
                return;
            }
            return self.crowded(add.t, o.of, add.new);
        }
        let same = |a: &Add<'p>| a.s == add.s && a.from == add.from;
        if !self.route && (add.new || !add.from.is_empty()) && self.does.adds.len() < MOST && !self.does.adds.iter().any(same) {
            self.does.adds.push(add);
        }
    }
    fn crowded(&mut self, t: &'p Table, of: usize, new: bool) {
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
        // All of them are of the one who asks.
        let own = || Some(format!("like `db.one(User where .id == {}.id lock)?`", spelled(row.q?.whom.as_ref()?.who.as_ref().filter(|_| self.g.only_theirs(t))?)?));
        let shared = shared.or_else(own).unwrap_or("for example one in a table of its own".into());
        let lock = format!("oad a row that they share with `lock` before this, {shared}, and others wait until this is done.{}", self.in_vain(of));
        // `db.sum` says nothing about whether there is one, and neither does the last one.
        let one = new && row.q.is_some_and(|q| q.of.is_none() && q.fields.is_empty() && q.order.is_empty());
        // `for user` means that each person can have one, and not that there is one in all.
        let whom = row.q.and_then(|q| q.whom.as_ref()).filter(|_| !asks.iter().any(|a| self.g.person_of(t).is_some_and(|p| p.0 == a.0)));
        let each = whom.map(|w| Some((self.g.person_of(t).filter(|_| w.code.is_none())?, spelled(w.who.as_ref()?)?)));
        let help = if one && !asks.is_empty() && asks.len() == all.len() && each != Some(None) {
            let each = each.flatten();
            let names: Vec<_> = each.iter().map(|(p, _)| p.0).chain(asks.iter().map(|a| a.0)).map(|c| format!(".{c}")).collect();
            let say = match each {
                None => "If there can only be one".into(),
                Some(((_, true), _)) => "If each person can only have one".into(),
                // Without that, it also finds what others have.
                Some(((c, _), who)) => format!("If each person can only have one, ask for `.{c} == {who}.id` too, and"),
            };
            let how = match &names[..] {
                [one] => format!("write `unique` after the type of `{one}` in the table"),
                all => format!("say so in the table: `unique {}`", all.join(", ")),
            };
            let comma = if say.ends_with("and") { "" } else { "," };
            format!("{say}{comma} {how}. Otherwise l{lock}")
        } else {
            format!("L{lock}")
        };
        let s = row.s;
        let then = if new { format!("add to `{}`", t.name) } else { "make it one more".into() };
        self.g.err("OP407", format!("Two requests at once can both see the same here, and then both {then}."), s).help = Some(help);
    }
    /// What to say about a lock that does not help.
    fn in_vain(&self, of: usize) -> String {
        let lock = self.sources[of].held.and_then(|h| Some(&self.sources[*self.holds[h].lock.last()?]));
        lock.and_then(|l| Some((l.table?, l.maybe, l.many))).map_or(String::new(), |(t, maybe, many)| match maybe {
            true if many => format!(" What is locked in `{t}` does not help, because this goes on when there are no such rows, and then nobody waits. Stop when it `.is_empty()`."),
            true => format!(" What is locked in `{t}` does not help, because this goes on when there is no such row, and then nobody waits. Write `?` after that query."),
            false => format!(" What is locked in `{t}` does not help, because others get here without that same row."),
        })
    }
    fn lost(&mut self, save: &Save<'p>, of: usize) {
        let (col, e) = (save.col, save.e);
        if save.later {
            return self.outrun(col, e.s);
        }
        let at = |s: Span| self.g.src.get(s.0..s.1).unwrap_or("");
        let load = self.with_lock((save.t, save.q), of);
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

    /// Keeps what a query says about what was done, and what is there twice if two
    /// requests do it. `taken` is a column that now has whoever asks.
    fn changed(&mut self, t: &'p Table, q: &'p Query, s: Span, does: Marks, (at, only, among): (At<'p>, bool, At<'p>), taken: Option<&'p str>) {
        let ways: Ways = self.ways.clone().into();
        let unlike = if does == Marks::Adds { self.refuses(t, q) } else { Rc::default() };
        // `.used = true`, or `.status = Status.Paid`. Not a title that someone typed.
        let says = |f: &&'p (String, Span, Expr)| {
            let flag = self.g.col(t, &f.0).is_some_and(|c| matches!(c.ty, Ty::Bool | Ty::Enum(_) | Ty::Opt(_)));
            flag || matches!(f.2.k, E::Int(_)) || literal(&f.2).is_some()
        };
        let cols: Vec<_> = if does == Marks::Sets { q.fields.iter().filter(says).map(|f| f.0.as_str()).collect() } else { vec![] };
        // A row that has this choice already ends the second request.
        let steps = does == Marks::Sets && q.fields.iter().any(|f| self.g.steps_once(t, &f.0, &f.2, q));
        let counts = |c: &str, e: &Expr| (self.counted(&t.name, c) && mentions(e, c) || adds_to(e, c)) && !(!cols.is_empty() && matches!(&e.k, E::Bin(Op::Add, _, n) if matches!(n.k, E::Int(1))));
        let what = match does {
            Marks::Sets => {
                let inside = q.paths.iter().find(|p| mentions(&p.value, &p.names[0].0)).map(|p| &p.names[0].0);
                let twice = q.fields.iter().find(|f| counts(&f.0, &f.2)).map(|f| &f.0).or(inside).map(|c| format!("`.{c}` changes twice"));
                twice.or(taken.map(|c| format!("`.{c}` is whoever came later")))
            }
            Marks::Adds => Some(format!("{} gets two rows", t.name)),
            Marks::Deletes => None,
        };
        if let Some(what) = what {
            let at = if does == Marks::Adds { at.clone() } else { Rc::default() };
            self.twice(Twice { s, what, at, unlike: unlike.clone(), gate: self.gate(), ways: ways.clone() });
        }
        if does == Marks::Deletes || !unlike.is_empty() || !cols.is_empty() {
            let asks = does != Marks::Sets || q.filter.as_ref().is_some_and(|e| cols.iter().any(|c| mentions(e, c)));
            self.mark(Mark { t, q, s, does, cols, at, only, among, asks, steps, unlike, ways, later: false });
        }
    }
    fn mark(&mut self, m: Mark<'p>) {
        let same = |x: &Mark<'p>| x.s == m.s && x.ways == m.ways && x.at == m.at;
        if self.does.marks.len() < MOST && !self.does.marks.iter().any(same) {
            self.does.marks.push(m);
        }
    }
    fn twice(&mut self, x: Twice<'p>) {
        let same = |y: &Twice<'p>| x.s == y.s && x.ways == y.ways && x.gate == y.gate && x.at == y.at;
        if self.does.twice.len() < MOST && !self.does.twice.iter().any(same) {
            self.does.twice.push(x);
        }
    }
    /// What makes the database refuse this row when someone adds it a second time. A code
    /// or a time is another one then.
    fn refuses(&mut self, t: &'p Table, q: &'p Query) -> Lines<'p> {
        let p = self.g.p;
        let picks = self.g.picks.get_or_insert_with(|| Picks::new(p));
        let same = |c: &str| {
            let e = q.fields.iter().find(|f| f.0 == c).map(|f| &f.2).or_else(|| t.cols.iter().find(|x| x.name == c)?.default.as_ref());
            let mut new = false;
            e.into_iter().for_each(|e| crate::walk::expr(e, &mut |e| {
                new |= matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(on, m, _) if matches!(&on.k, E::Name(n) if n == "random" || n == "time" && m == "now")));
            }));
            e.is_some_and(|e| !matches!(e.k, E::None)) && !new && !picks.is_code(t, c)
        };
        let id = (t.key.kind == crate::syntax::Kind::Text).then(|| vec!["id"]);
        let one = t.cols.iter().filter(|c| c.unique).map(|c| vec![c.name.as_str()]).chain(id);
        one.chain(t.uniques.iter().map(|l| l.iter().map(|c| c.0.as_str()).collect())).filter(|l: &Vec<_>| l.iter().all(|c| same(c))).collect()
    }
    /// Whether it also refuses the one of everybody else who finds the row `of`. Two people
    /// with the same code can each add a row with their own name in it.
    fn again(&self, unlike: &Lines<'p>, at: &At<'p>, of: usize) -> bool {
        let behind = self.behind(of, false);
        // What is not given is the default.
        let same = |c: &str| at.iter().find(|x| x.0 == c).is_none_or(|x| self.settled(x.1.key.as_ref(), &behind, 4));
        unlike.iter().any(|l| l.iter().all(|c| same(c)))
    }
    /// Whether something is the same for all who find a row, see `behind`: it is in one of
    /// these rows, or in what they were found by.
    fn settled(&self, key: Option<&Key<'p>>, behind: &Behind<'_, 'p>, deep: u8) -> bool {
        let Some((first, key)) = key.and_then(|k| Some((k.first()?, k))) else { return false };
        let (rows, keys) = behind;
        match *first {
            // Or it is made of that: `form.start.day()`.
            _ if keys.iter().any(|k| key.starts_with(k)) => true,
            Word::Fixed(_) => true,
            Word::Field(n) => n == "settings" || n.starts_with(|c: char| c.is_ascii_uppercase()),
            Word::Row(r) => {
                let one = self.only_there(r) || rows.first().is_some_and(|of| self.root(r) == self.root(*of));
                rows.iter().any(|x| self.once_more(*x, r)) || deep > 0 && one && self.sources[r].by.iter().all(|b| self.settled(b.1.as_ref(), behind, deep - 1))
            }
            Word::Given(i) => keys.iter().any(|k| matches!(k[..], [Word::Given(x), Word::Field("id")] if x == i)),
            Word::Made(n) => deep > 0 && self.recipes[n].0 .1.iter().all(|k| self.settled(Some(k), behind, deep - 1)),
            Word::Name(_) | Word::Path(_) => false,
        }
    }
    /// Looks for what happens twice when two requests do the same at once. Both find a row
    /// as it was, both say that it is done, and then both do what comes with it. What runs
    /// `by_itself` never does so twice at once.
    fn once(&mut self, by_itself: Option<&'p Func>) {
        let (marks, twice) = (self.does.marks.clone(), self.does.twice.clone());
        let others = by_itself.filter(|_| !marks.is_empty() && !twice.is_empty()).map(|f| self.others(f));
        for m in &marks {
            // Then someone else has to say that it is done.
            let too = |&(op, q): &(&str, &Query)| q.table == m.t.name && match m.does {
                Marks::Sets => op == "update" && q.fields.iter().any(|f| m.cols.contains(&f.0.as_str())),
                Marks::Deletes => op == "delete",
                Marks::Adds => false,
            };
            if others.as_ref().is_some_and(|all| !all.iter().any(too)) {
                continue;
            }
            let found = twice.iter().find_map(|x| Some((x, self.both(m, x, &marks)?)));
            let Some((x, of)) = found else { continue };
            // One problem at a time.
            let inside = |s: Span| [m.s, x.s].iter().any(|a| a.0 <= s.0 && s.1 <= a.1);
            if !self.g.diags.iter().any(|d| ["OP107", "OP407"].contains(&d.code) && inside(d.span)) {
                self.repeated(m, x, of);
            }
        }
    }
    /// The queries of all others: of routes, and of functions that not only this job calls.
    fn others(&self, job: &'p Func) -> Vec<(&'p str, &'p Query)> {
        let p = self.g.p;
        let bodies = p.routes.iter().map(|r| ("", &r.body)).chain(p.funcs.iter().map(|f| (f.name.as_str(), &f.body)));
        let (mut all, mut calls) = (vec![], HashMap::<&str, HashSet<&str>>::new());
        for (by, body) in bodies {
            body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| match &e.k {
                E::Db(op, q) => all.push((by, op.as_str(), &**q)),
                E::Call(f, _) => if let E::Name(n) = &f.k {
                    calls.entry(n).or_default().insert(by);
                },
                _ => {}
            }));
        }
        let mut own = HashSet::from([job.name.as_str()]);
        while let Some((f, _)) = calls.iter().find(|(f, by)| !own.contains(*f) && by.iter().all(|f| own.contains(f))) {
            own.insert(f);
        }
        all.into_iter().filter(|x| !own.contains(x.0)).map(|(_, op, q)| (op, q)).collect()
    }
    /// The row that decides about both, and that others can still change.
    fn both(&self, m: &Mark<'p>, x: &Twice<'p>, marks: &[Mark<'p>]) -> Option<usize> {
        let row = |o: &Origin| &self.sources[o.of];
        // It stops where someone else was faster.
        let told = |s: Span| {
            let mut ifs = x.ways.iter().filter_map(|w| Some((w.2, self.zero.get(&(w.0, w.1))?.iter().find(|z| z.0 == s)?.1))).peekable();
            // It gets here all the same where the condition can be like that then.
            let open = ifs.peek().is_some() && ifs.all(|(is, can)| can[usize::from(is)]);
            self.undone.contains(&s) || !open && x.gate.iter().any(|o| row(o).s == s)
        };
        if m.steps || apart(&m.ways, &x.ways) || m.asks && (m.s == x.s || told(m.s)) {
            return None;
        }
        let about = |m: &Mark<'p>, of: usize| {
            let row = &self.sources[of];
            let all = m.only && m.at.len() == row.by.len() && m.at.iter().all(|(c, v)| row.by.iter().any(|(n, k)| n == c && k.is_some() && *k == v.key));
            row.table == Some(&m.t.name) && (all || self.same_row(m.t, &m.at, m.only, of) || m.among.iter().any(|(c, v)| v.from.iter().any(|o| o.col == Some(c) && self.root(o.of) == self.root(of))))
        };
        let asked = |o: &&Origin| match m.does {
            Marks::Sets => o.col.is_some_and(|c| m.cols.contains(&c)) || row(o).q.and_then(|q| q.filter.as_ref()).is_some_and(|e| m.cols.iter().any(|c| mentions(e, c))),
            Marks::Deletes => true,
            Marks::Adds => o.col == Some(ANY) || o.col == Some(THIS),
        };
        let found: Vec<_> = x.gate.iter().filter(asked).filter(|o| about(m, o.of)).map(|o| o.of).collect();
        // Also when it looks again, after it has locked the row. What was locked before a job
        // began is free again by then.
        let sure = |of: &usize| (!m.later || self.sources[*of].late) && (self.sources[*of].locked != Some(false) || self.waited(*of, false, &x.gate));
        // So does the second one that wants to add a row for this one.
        let once = |n: &Mark<'p>, of: usize| n.does == Marks::Adds && told(n.s) && self.again(&n.unlike, &n.at, of);
        let ends = |of: &usize| marks.iter().any(|n| !apart(&n.ways, &x.ways) && (n.steps && about(n, *of) || once(n, *of)));
        if found.iter().any(|of| sure(of) || ends(of)) { None } else { found.into_iter().find(|of| !self.again(&x.unlike, &x.at, *of) && !self.goes_on(m, x, *of)) }
    }
    /// Whether the next one gets there as well after this change. `.state = State.Waiting`
    /// stops nobody who only looks whether it is closed.
    fn goes_on(&self, m: &Mark<'p>, x: &Twice<'p>, of: usize) -> bool {
        let set: Vec<_> = m.q.fields.iter().filter(|f| m.does == Marks::Sets && m.cols.contains(&f.0.as_str())).map(|f| (f.0.as_str(), &f.2)).collect();
        let looks = |from: &Origins| from.iter().any(|o| self.root(o.of) == self.root(of) && o.col.is_some_and(|c| m.cols.contains(&c)));
        let ifs = x.ways.iter().filter_map(|w| self.tests.get(&(w.0, w.1)).filter(|t| looks(&t.1)).map(|t| match t.0 {
            // Or it has a name of its own there.
            Cond::If(e) => looks_at(e, &set) && stays(e, w.2, &set),
            Cond::Let(_, _, e) => is_none(after(e, &set)) == Some(!w.2),
        }));
        let asks = self.sources[of].q.and_then(|q| q.filter.as_ref()).filter(|e| looks_at(e, &set));
        let all: Vec<_> = ifs.chain(asks.map(|e| stays(e, true, &set))).collect();
        !all.is_empty() && all.iter().all(|goes| *goes)
    }
    /// The list that a row is one out of.
    fn root(&self, mut of: usize) -> usize {
        while let Kind::OneOf(all) = self.sources[of].kind {
            of = all;
        }
        of
    }
    fn repeated(&mut self, m: &Mark<'p>, x: &Twice<'p>, of: usize) {
        let line = one_line(self.g.src, &self.g.p.comments, m.s);
        let load = self.with_lock((m.t, m.q), of);
        let (msg, help) = match m.does {
            Marks::Sets => {
                let cols: Vec<_> = m.cols.iter().map(|c| format!("`.{c}`")).collect();
                let msg = format!("Two requests at once can both see the same {} before this, and then {}.", cols.join(" and "), x.what);
                let or = if m.asks { "Or stop when this update gives 0, because someone else was faster." } else { "Or ask for that in the `where` of this update too, and stop when it gives 0, because someone else was faster." };
                (msg, format!("Load the row with `lock`, and others wait until this is done: `{load}`. {or}{}", if m.later { String::new() } else { self.in_vain(of) }))
            }
            Marks::Deletes => (
                format!("Two requests at once can both find this before one of them deletes it, and then {}.", x.what),
                format!("Stop when it is gone already, because someone else was faster: `if {line} == 0 {{ return not_found() }}`. Or load it with `lock`, and others wait until this is done: `{load}`."),
            ),
            Marks::Adds => (
                format!("Two requests at once can both see that this is not there yet. Then one of them adds it, and {}.", x.what),
                "Stop when it is there already, because someone else was faster: this gives `none` then, so write `?` after it, or ask for that with `if`.".into(),
            ),
        };
        self.g.err("OP407", msg, m.s).help = Some(help);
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
