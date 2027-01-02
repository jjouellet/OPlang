//! Who gets to do something, because of what: people whom someone picked, and
//! conditions that anyone can meet.

use super::flow::spelled;
use super::*;
use crate::walk::row;

/// What a token or a signature is for, `change address to {form.email}`, and how
/// the values in it are spelled.
#[derive(Clone)]
struct Purpose<'p> {
    parts: &'p [Part],
    values: Rc<[Option<String>]>,
}
/// Two with the same words are for the same.
pub(super) fn alike(a: &[Part], b: &[Part]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|x| match x {
        (Part::Lit(a), Part::Lit(b)) => a == b,
        (Part::Ex(_), Part::Ex(_)) => true,
        _ => false,
    })
}
#[derive(Clone, Copy, PartialEq)]
enum What {
    /// All that the database has about them.
    Row,
    Id,
    /// Their address, or a part of it.
    Address,
    /// A record with their address in it.
    Record,
}
/// Whom a value is about.
#[derive(Clone)]
struct Whom<'p> {
    what: What,
    /// Where the program gets them from. In two places, it is not the same person.
    at: usize,
    /// Where all that this has about them was read. That can be later.
    read: usize,
    /// What they are called there.
    name: &'p str,
    /// `User`, or another table, that has addresses in it.
    table: &'p str,
    /// Whether they make the request.
    me: bool,
    /// What the token was for that came with the request, or each one that it can
    /// have been. They got the message that it was in.
    sent: Vec<Purpose<'p>>,
    /// Which parameter of the function that is.
    given: Option<usize>,
    /// The address that they were looked up by, or signed up with.
    known_as: Option<String>,
    /// Whether they were looked up by a code that nobody can guess.
    by_code: bool,
    /// The query that filled another type with something about them.
    into: Option<&'p Query>,
    /// Whether it can be about someone else too, like `form.other ?? user.email`, or
    /// is only made from that, like the domain of an address.
    maybe: bool,
}
impl<'p> Whom<'p> {
    fn row(at: usize, table: &'p str) -> Self {
        Whom { what: What::Row, at, read: at, name: "", table, me: false, sent: vec![], given: None, known_as: None, by_code: false, into: None, maybe: false }
    }
    /// Whom something at `s` is about that can be each of these, and nobody if there
    /// is a `None` for it.
    fn one_of(all: Vec<Option<Self>>, s: usize) -> Option<Self> {
        let nobody = all.iter().any(Option::is_none);
        let mut out = all.into_iter().flatten().reduce(|a, b| a.or(b, s))?;
        out.maybe |= nobody;
        Some(out)
    }
    fn or(self, b: Self, s: usize) -> Self {
        let (mut a, mut b) = (self, b);
        a.maybe |= b.maybe;
        if a.at == b.at && a.what == b.what {
            return a;
        }
        let both = a.sent.is_empty() == b.sent.is_empty();
        a.sent.append(&mut b.sent);
        if a.what == What::Row && b.what == What::Row && a.table == b.table && a.into.is_none() && b.into.is_none() {
            // One person, and nobody knows which of the two.
            let known_as = a.known_as.filter(|k| b.known_as.as_ref() == Some(k));
            return Whom { at: s, name: "", me: a.me && b.me, given: None, known_as, by_code: a.by_code && b.by_code, maybe: a.maybe || !both, ..a };
        }
        let sent = std::mem::take(&mut a.sent);
        Whom { maybe: true, sent, ..if b.me && !a.me { b } else { a } }
    }
}
/// How what someone sent in a form, a body or an address begins.
const SENT: [&str; 3] = ["form.", "body.", "query."];
/// What says something about a value, and no more than whoever sent that value knows: how
/// long it is, how it begins, or which number it is. Not `min` and `max`, which say up to where.
const ABOUT: [&str; 9] = ["len", "is_empty", "is_some", "is_none", "starts_with", "ends_with", "contains", "to_int", "name"];
/// What a name stands for, as far as it matters here.
#[derive(Clone, Default)]
struct Is<'p> {
    whom: Option<Whom<'p>>,
    /// Whether that is the same for everyone.
    fixed: bool,
    /// `form.email`, if it is just that.
    path: Option<String>,
    /// The condition that it stands for, or what has a token in it.
    e: Option<&'p Expr>,
    /// Whether that stands where the function was called, so its names mean what
    /// they do there.
    outside: bool,
    /// What one that can change was given, and the conditions for that. Those are
    /// the ones in `known` from `since` on.
    was: Vec<Told<'p>>,
    why: Vec<Told<'p>>,
    since: usize,
    /// The column of whose account it is, like `user.phone`. Only for programs that
    /// send messages to one.
    col: Option<(Whom<'p>, &'p str)>,
    /// Whether it is a part of the path, which whoever asks writes: `{role: Text}`.
    sent: bool,
}
/// A value, with what the names in it stood for there.
type Told<'p> = (&'p Expr, Rc<Place<'p>>);
/// The functions and tables of a program, by name.
struct Parts<'p> {
    p: &'p Program,
    funcs: HashMap<&'p str, &'p Func>,
    tables: HashMap<&'p str, &'p Table>,
    /// Columns that only ever get a `random.token()`, and those that get something
    /// else. Nobody here knows what another program fills in, so none of its columns
    /// is one of the first kind.
    codes: Cols<'p>,
    others: Cols<'p>,
    /// The functions that do something to accounts, or send a mail, also through others that
    /// they call. Only those have to be looked at once for each way to them.
    acts: HashSet<&'p str>,
}
impl<'p> Parts<'p> {
    pub(super) fn new(p: &'p Program) -> Rc<Self> {
        let with = |(codes, others)| {
            Rc::new(Parts {
                p,
                funcs: p.funcs.iter().rev().map(|f| (f.name.as_str(), f)).collect(),
                tables: p.tables.iter().rev().filter(|t| t.stored).map(|t| (t.name.as_str(), t)).collect(),
                codes,
                others,
                acts: acts(p),
            })
        };
        let random = |uses: &Uses| uses.names.iter().any(|u| u.0 == "random");
        let parts = with(Default::default());
        if p.tables.iter().any(|t| t.theirs) || p.routes.iter().any(|r| random(&r.uses)) || p.funcs.iter().any(|f| random(&f.uses)) { with(codes(&parts)) } else { parts }
    }
    /// Whether a `type` has an address in it.
    fn has_address(&self, record: &str) -> bool {
        self.p.tables.iter().any(|t| !t.stored && t.name == record && t.cols.iter().any(|c| *bare(&c.ty) == Ty::Email))
    }
}
/// Names in the order in which they came, each with where the same one was before. A long
/// function can have thousands.
#[derive(Clone, Default)]
struct Named<'p> {
    all: Vec<(&'p str, Is<'p>, Option<usize>)>,
    last: HashMap<&'p str, usize>,
}
impl<'p> Named<'p> {
    fn push(&mut self, name: &'p str, is: Is<'p>) {
        let before = self.last.insert(name, self.all.len());
        self.all.push((name, is, before));
    }
    fn truncate(&mut self, n: usize) {
        for (name, _, before) in self.all.drain(n.min(self.all.len())..).rev() {
            match before {
                Some(i) => _ = self.last.insert(name, i),
                None => _ = self.last.remove(name),
            }
        }
    }
    fn get(&self, name: &str) -> Option<&Is<'p>> {
        self.last.get(name).map(|i| &self.all[*i].1)
    }
    fn get_mut(&mut self, name: &str) -> Option<&mut Is<'p>> {
        self.last.get(name).map(|i| &mut self.all[*i].1)
    }
    fn iter(&self) -> impl Iterator<Item = (&'p str, &Is<'p>)> {
        self.all.iter().map(|x| (x.0, &x.1))
    }
}
/// What is known where a value is worked out.
#[derive(Clone)]
struct Place<'p> {
    all: Rc<Parts<'p>>,
    /// Conditions that hold there, each with whether it is met or not.
    known: Vec<(&'p Expr, bool)>,
    names: Named<'p>,
    /// How many functions this is in.
    inside: u8,
    /// Where this function was called, with the names that are in what it is given.
    outer: Option<Rc<Place<'p>>>,
    /// The same with all that is known there, if this is about what routes do.
    from: Option<Rc<Place<'p>>>,
    /// Whether a column is one of the account of whoever asks, as in
    /// `read by User where .is_staff`.
    account: bool,
}
/// Is told about every value. Whatever is inside of it only follows if it says so.
type Look<'a, 'p> = &'a mut dyn FnMut(&'p Expr, &Place<'p>) -> bool;
/// How many names and functions a condition is followed through.
const DEEP: u8 = 4;
/// Of what a name was given, no more than this is kept.
const MOST: usize = 50;

/// The arguments of `auth.redeem(...)`, for example.
fn called<'p>(e: &'p Expr, ns: &str, name: &str) -> Option<&'p [Expr]> {
    match &e.k {
        E::Call(f, args) if matches!(&f.k, E::Field(b, m, _) if m == name && matches!(&b.k, E::Name(n) if n == ns)) => Some(args),
        _ => None,
    }
}
#[cfg(test)]
thread_local! {
    /// How many calls `Picks` followed, for a test.
    pub(crate) static WENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// The functions in which something is that `Picks` looks for, or that call one of those.
fn acts(p: &Program) -> HashSet<&str> {
    let mut callers: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut next = vec![];
    for f in &p.funcs {
        f.body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| match &e.k {
            E::Db(op, q) if q.table == "User" && (op == "insert" || op == "update") => next.push(&f.name[..]),
            E::Call(to, _) => match &to.k {
                E::Name(n) => callers.entry(n).or_default().push(&f.name),
                _ if texted(p, e).is_some() || [("auth", "token"), ("auth", "sign_in"), ("mail", "send")].iter().any(|(ns, n)| called(e, ns, n).is_some()) => next.push(&f.name),
                _ => {}
            },
            _ => {}
        }));
    }
    let mut all = HashSet::new();
    while let Some(f) = next.pop() {
        if all.insert(f) {
            next.extend(callers.get(f).into_iter().flatten());
        }
    }
    all
}
/// The text that this server signs or checks with a key of its own.
fn signs<'p>(e: &'p Expr, name: &str) -> Option<&'p [Part]> {
    match &e.k {
        E::Call(f, args) if matches!(&f.k, E::Field(key, m, _) if m == name && server_says(key)) => match args.first().map(|a| &a.k) {
            Some(E::Str(parts)) => Some(parts),
            _ => None,
        },
        _ => None,
    }
}
/// Whether a name for this is worth looking through.
fn telling(e: &Expr) -> bool {
    let mut found = matches!(e.k, E::Name(_) | E::Not(_) | E::Try(_) | E::Call(..) | E::Field(..) | E::If(..) | E::Holds(..) | E::Rec(..) | E::Bin(Op::And | Op::Or | Op::Else | Op::Eq | Op::Ne | Op::In | Op::Contains, ..));
    // A text with a value in it can be just that value.
    found |= matches!(&e.k, E::Str(parts) if parts.iter().any(|p| matches!(p, Part::Ex(_))));
    if !found {
        crate::walk::expr(e, &mut |e| found |= called(e, "auth", "token").is_some() || signs(e, "sign").is_some());
    }
    found
}
/// The columns that have to be equal to something, and to what.
fn equal(q: &Query) -> Vec<(&str, &Expr)> {
    q.filter.iter().flat_map(|e| row(Op::And, e)).filter_map(|e| match &e.k {
        E::Bin(Op::Eq, a, b) => match (&a.k, &b.k) {
            (E::Col(c), _) => Some((c.as_str(), &**b)),
            (_, E::Col(c)) => Some((c.as_str(), &**a)),
            _ => None,
        },
        _ => None,
    }).collect()
}

/// The column that a condition looks at: `.admin` in a line, or `user.admin` in a route.
fn asked(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Col(c) => Some(c),
        E::Field(on, c, _) if matches!(&on.k, E::Name(_)) => Some(c),
        _ => None,
    }
}
/// Whether a column has a few values to choose from, which each mean something.
pub(super) fn chooses(c: &Column) -> bool {
    matches!(bare(&c.ty), Ty::Bool | Ty::Enum(_))
}
/// The text that this is before it is tidied up: `user.role` in `user.role.trim().lower()`.
fn tidied(e: &Expr) -> &Expr {
    match &e.k {
        E::Try(e) => tidied(e),
        E::Call(f, _) => match &f.k {
            E::Field(on, m, _) if ["trim", "lower", "upper"].contains(&m.as_str()) => tidied(on),
            _ => e,
        },
        _ => e,
    }
}
/// What the names in a route or a function stand for, where a condition goes by them: the
/// account, and columns of it, as after `let role = user.role`.
#[derive(Default)]
struct Meant<'p> {
    who: &'p str,
    cols: HashMap<&'p str, &'p str>,
}
impl<'p> Meant<'p> {
    fn new(who: &'p str, body: &'p [Stmt]) -> Self {
        let mut all = Meant { who, cols: HashMap::new() };
        all.lets(body);
        all
    }
    fn col(&self, e: &'p Expr) -> Option<&'p str> {
        match &e.k {
            E::Field(on, c, _) if matches!(&on.k, E::Name(n) if n == self.who) => Some(c),
            E::Name(n) => self.cols.get(n.as_str()).copied(),
            _ => None,
        }
    }
    fn lets(&mut self, body: &'p [Stmt]) {
        let add = |all: &mut Self, name: &'p str, e: &'p Expr| if let Some(c) = all.col(tidied(e)) {
            all.cols.insert(name, c);
        };
        for s in body {
            match s {
                Stmt::Let { name, e, .. } => add(self, name, e),
                Stmt::If(turns, no) => {
                    for (c, body) in turns {
                        if let Cond::Let(name, _, e) = c {
                            add(self, name, e);
                        }
                        self.lets(body);
                    }
                    self.lets(no);
                }
                Stmt::For(_, body) => self.lets(body),
                _ => {}
            }
        }
    }
}
/// The columns in a condition, as `of` finds them, each with whether it is compared there
/// with something that is written in place, like `.role == "admin"`, `.level >= 5` or
/// `.role.lower().starts_with("adm")`. That a text is not empty says nothing about who
/// someone is.
fn compared<'p>(e: &'p Expr, of: &dyn Fn(&'p Expr) -> Option<&'p str>, found: &mut dyn FnMut(&'p str, bool)) {
    fn written(e: &Expr) -> bool {
        match &e.k {
            E::Int(_) => true,
            E::Str(parts) => matches!(&parts[..], [Part::Lit(l)] if !l.is_empty()),
            // One of them can be the empty text: `not (.role in ["", "guest"])`.
            E::List(all) => all.iter().any(written) && all.iter().all(|e| written(e) || matches!(&e.k, E::Str(parts) if parts.iter().all(|p| matches!(p, Part::Lit(_))))),
            _ => false,
        }
    }
    crate::walk::expr(e, &mut |e| match &e.k {
        E::Bin(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::In | Op::Contains, a, b) => {
            for (a, b) in [(a, b), (b, a)] {
                // How long it is says as much as the text itself, if that is more than being there.
                let (a, says) = match &tidied(a).k {
                    E::Call(f, _) => match &f.k {
                        E::Field(on, m, _) if m == "len" => (tidied(on), !matches!(b.k, E::Int(0))),
                        _ => (tidied(a), true),
                    },
                    _ => (tidied(a), true),
                };
                if let Some(c) = of(a).filter(|_| says && written(b)) {
                    found(c, true);
                }
            }
        }
        E::Call(f, args) => {
            if let E::Field(on, m, _) = &f.k {
                let part = ["starts_with", "ends_with", "contains"].contains(&m.as_str()) && !args.is_empty() && args.iter().all(written);
                if let Some(c) = of(tidied(on)).filter(|_| part) {
                    found(c, true);
                }
            }
        }
        _ => if let Some(c) = of(e) { found(c, false) },
    });
}
/// Whether that turns someone away, and whether only that can be meant by it: a row that is not
/// there gives `not_found()` too.
fn refusal(e: &Expr) -> Option<bool> {
    match &e.k {
        E::Call(c, _) => match &c.k {
            E::Name(n) if n == "forbidden" => Some(true),
            E::Name(n) if n == "not_found" => Some(false),
            _ => None,
        },
        _ => None,
    }
}
/// Whether a part of a route ends with that, also after a line for the log.
pub(super) fn away(body: &[Stmt]) -> bool {
    fn answers(s: &Stmt) -> bool {
        match s {
            Stmt::Return(..) => true,
            Stmt::If(all, no) => all.iter().flat_map(|a| &a.1).chain(no).any(answers),
            Stmt::For(_, body) => body.iter().any(answers),
            _ => false,
        }
    }
    match body.split_last() {
        Some((Stmt::Return(_, Some(e)), before)) => refusal(e).is_some_and(|sure| sure || !before.iter().any(answers)),
        _ => false,
    }
}
/// The conditions that send someone away: `if not user.admin { return forbidden() }`, or
/// `if user.admin { return page(...) } return forbidden()`.
fn refusing<'p>(body: &'p [Stmt], f: &mut dyn FnMut(&'p Expr)) {
    let mut met = |c: &'p Cond| if let Cond::If(e) = c { f(e) };
    for (i, s) in body.iter().enumerate() {
        match s {
            Stmt::If(all, no) => {
                let ways = || all.iter().map(|a| &a.1).chain([no]);
                if ways().any(|b| away(b)) || away(&body[i + 1..]) && ways().any(|b| Gen::returns(b)) {
                    all.iter().for_each(|a| met(&a.0));
                }
            }
            Stmt::Return(_, Some(Expr { k: E::If(all, no), .. })) if all.iter().map(|a| &a.1).chain([&**no]).any(|e| refusal(e).is_some()) => all.iter().for_each(|a| met(&a.0)),
            _ => {}
        }
    }
    for s in body {
        match s {
            Stmt::If(all, no) => all.iter().map(|a| &a.1).chain([no]).for_each(|b| refusing(b, f)),
            Stmt::For(_, body) => refusing(body, f),
            _ => {}
        }
    }
}
/// All conditions, whatever happens then.
fn asking<'p>(body: &'p [Stmt], f: &mut dyn FnMut(&'p Expr)) {
    for s in body {
        match s {
            Stmt::If(all, no) => {
                all.iter().for_each(|a| if let Cond::If(e) = &a.0 { f(e) });
                all.iter().map(|a| &a.1).chain([no]).for_each(|b| asking(b, f));
            }
            Stmt::For(_, body) => asking(body, f),
            _ => {}
        }
        crate::walk::stmt(s, &mut |e| if let E::If(all, _) = &e.k {
            all.iter().for_each(|a| if let Cond::If(e) = &a.0 { f(e) });
        });
    }
}

/// Whether it says something that this is there: `user.confirmed_at`, or
/// `roles().get(form.email)`.
fn tells(e: &Expr) -> bool {
    matches!(&e.k, E::Field(..)) || matches!(&e.k, E::Call(f, _) if matches!(f.k, E::Field(..)))
}
/// What a condition asks of somebody: who, which column, and whether that has to
/// be there. `user.confirmed`, or `user.confirmed_at.is_some()`.
fn asks_for(e: &Expr) -> Option<(&Expr, &str, bool)> {
    let (at, there) = match &e.k {
        E::Call(f, _) => match &f.k {
            E::Field(on, m, _) if m == "is_some" || m == "is_none" => (&**on, m == "is_some"),
            _ => return None,
        },
        E::Bin(op @ (Op::Eq | Op::Ne), a, b) => match (&b.k, *op == Op::Ne) {
            (E::None, there) => (&**a, there),
            (E::Bool(b), not) => (&**a, *b != not),
            _ => return None,
        },
        _ => (e, true),
    };
    if let E::Field(on, n, _) = &at.k { Some((on, n, there)) } else { None }
}

impl<'p> Place<'p> {
    fn new(all: &Rc<Parts<'p>>) -> Self {
        Place { all: all.clone(), known: vec![], names: Named::default(), inside: 0, outer: None, from: None, account: false }
    }
    /// This place, and all from where the function was called that it is in.
    fn places(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |p| p.from.as_deref())
    }
    /// What is known here, or was where this function was called: the place that it
    /// was asked in, the condition, and whether it was met.
    fn facts(&self) -> impl Iterator<Item = (&Self, &'p Expr, bool)> {
        self.places().flat_map(|p| p.known.iter().map(move |(e, met)| (p, *e, *met)))
    }
    /// What is known at the start of a route.
    fn start(all: &Rc<Parts<'p>>, r: &'p Route) -> Self {
        let mut at = Place::new(all);
        for seg in &r.segs {
            if let Seg::Param(p) = seg {
                at.names.push(&p.name, Is { sent: true, ..Is::default() });
            }
        }
        if let Some(Access::Public(Some((n, s))) | Access::SignedIn(n, s, _)) = &r.access {
            at.person(n, *s, What::Row, "User", true, None);
        }
        if let Some(Access::SignedIn(_, _, Some(e))) = &r.access {
            at.learn(e, true, 0);
        }
        at
    }
    /// And of a function, when nobody has called it yet. `me` are the parameters
    /// that are given whoever makes the request.
    fn among(all: &Rc<Parts<'p>>, f: &'p Func, me: &HashSet<(&'p str, usize)>, same: &Same<'p>) -> Self {
        let mut at = Place::new(all);
        for (i, (n, s, t)) in f.params.iter().enumerate() {
            let mut ty = t;
            while let Ty::Opt(t) | Ty::List(t) = ty {
                ty = t;
            }
            match ty {
                Ty::SignedIn => at.person(n, *s, What::Row, "User", true, Some(i)),
                Ty::Row(t) if all.tables.contains_key(t.as_str()) => at.person(n, *s, What::Row, t, me.contains(&(&f.name, i)), Some(i)),
                _ if same.get(&(&f.name, i)) == Some(&true) => at.names.push(n, Is { fixed: true, ..Is::default() }),
                Ty::Row(t) if all.has_address(t) => at.person(n, *s, What::Record, t, false, Some(i)),
                Ty::Email | Ty::Text => at.person(n, *s, What::Address, "User", false, Some(i)),
                _ => {}
            }
        }
        at
    }
    fn person(&mut self, name: &'p str, s: Span, what: What, table: &'p str, me: bool, given: Option<usize>) {
        let whom = Whom { what, name, me, given, ..Whom::row(s.0, table) };
        self.names.push(name, Is { whom: Some(whom), ..Is::default() });
    }
    /// What a function knows that is called from here.
    fn enter(&self, f: &'p Func, args: &'p [Expr]) -> Self {
        let mut at = Place { inside: self.inside + 1, ..Place::new(&self.all) };
        let mut told = vec![];
        for ((n, ..), a) in f.params.iter().zip(args) {
            let mut is = self.is(a);
            if let Some(w) = is.whom.as_mut().filter(|w| w.what == What::Row) {
                w.name = n;
            }
            is.outside = is.e.is_some();
            told.extend(is.e);
            at.names.push(n, is);
        }
        at.outer = Some(Rc::new(self.only(&told)));
        at
    }
    /// The same place with just the names that these have in them, and what those
    /// stand for.
    fn only(&self, all: &[&'p Expr]) -> Self {
        let mut to = Place { inside: self.inside, outer: self.outer.clone(), ..Place::new(&self.all) };
        let mut left = all.to_vec();
        for _ in 0..DEEP {
            for e in std::mem::take(&mut left) {
                crate::walk::expr(e, &mut |e| if let E::Name(n) = &e.k {
                    if let (Some(is), None) = (self.name(n), to.name(n)) {
                        left.extend(is.e.filter(|_| !is.outside));
                        to.names.push(n, is.clone());
                    }
                });
            }
        }
        to
    }
    /// The same with all that was asked before, unless it was called like that
    /// already, or too often. `seen` is how each function was called so far.
    fn go(self, f: &'p Func, args: &'p [Expr], seen: &mut HashMap<&'p str, HashSet<String>>) -> Option<Self> {
        let mut at = Place { inside: 0, ..self.enter(f, args) };
        at.from = Some(Rc::new(self));
        let ways = seen.entry(&f.name).or_default();
        (ways.len() < 30 && ways.insert(at.signature())).then_some(at)
    }
    /// All that makes a difference to a function that is called like that.
    fn signature(&self) -> String {
        let mut out = String::new();
        for (_, is) in self.names.iter() {
            _ = write!(out, "{}{:?}{:?};", is.fixed, is.path, is.e.filter(|e| !matches!(e.k, E::Name(_) | E::Field(..))).map(|e| e.s.0));
            if let Some(w) = &is.whom {
                let same = self.names.iter().position(|x| x.1.whom.as_ref().is_some_and(|x| x.at == w.at));
                let sent: Vec<_> = w.sent.iter().map(|s| (s.parts.as_ptr() as usize, &s.values)).collect();
                _ = write!(out, "{}{}{}{same:?}{sent:?}{:?};", w.what as u8, w.table, w.me, w.known_as);
            }
        }
        self.facts().for_each(|(_, e, met)| _ = write!(out, "{:?}{met}", std::ptr::from_ref(e)));
        out
    }

    fn name(&self, n: &str) -> Option<&Is<'p>> {
        self.names.get(n)
    }
    /// All that `e` was given so far, if that is a name for something that can change.
    fn was(&self, e: &Expr) -> &[Told<'p>] {
        if let E::Name(n) = &e.k { self.name(n).map_or(&[], |i| &i.was) } else { &[] }
    }
    fn is(&self, e: &'p Expr) -> Is<'p> {
        let col = self.col(e);
        Is { whom: self.about(e), fixed: self.is_fixed(e), path: self.spell(e), e: telling(e).then_some(e), col, ..Is::default() }
    }
    /// A new name for what `e` gives.
    fn bind(&mut self, name: &'p str, e: &'p Expr) {
        let mut is = self.is(e);
        if let Some(w) = is.whom.as_mut().filter(|w| w.what == What::Row) {
            w.name = name;
        }
        // One that is there twice is a mistake, and must not lead to itself.
        if self.name(name).is_some() {
            is.e = None;
        }
        self.names.push(name, is);
    }
    /// How `e` is spelled, without the names that only stand for something else.
    fn spell(&self, e: &'p Expr) -> Option<String> {
        match &e.k {
            E::Name(n) => Some(self.name(n).and_then(|i| i.path.clone()).unwrap_or_else(|| n.clone())),
            E::Field(b, n, _) => match self.filled(b, n, &mut |at, e| at.spell(e)) {
                Some(spelled) => spelled,
                None => Some(format!("{}.{n}", self.spell(b)?)),
            },
            E::Try(e) => self.spell(e),
            _ => spelled(e),
        }
    }
    /// The column of an account that this surely is, and whose.
    pub(super) fn col(&self, e: &'p Expr) -> Option<(Whom<'p>, &'p str)> {
        match &e.k {
            E::Try(e) => self.col(e),
            E::Name(n) => self.name(n)?.col.clone(),
            E::Field(on, n, _) => match self.filled(on, n, &mut |at, e| at.col(e)) {
                Some(found) => found,
                None => self.surely(on).filter(|w| w.what == What::Row && w.table == "User" && w.into.is_none()).map(|w| (w, &n[..])),
            },
            _ => None,
        }
    }
    fn purpose(&self, parts: &'p [Part]) -> Purpose<'p> {
        Purpose { parts, values: parts.iter().map(|p| if let Part::Ex(e) = p { self.spell(e) } else { None }).collect() }
    }

    /// Whom `e` is about, if that is somebody. When it can be different things, that
    /// goes for all of them: see `maybe`.
    fn about(&self, e: &'p Expr) -> Option<Whom<'p>> {
        let new = |table: &'p str| Whom::row(e.s.0, table);
        if let Some([_, Expr { k: E::Str(why), .. }]) = called(e, "auth", "redeem") {
            return Some(Whom { sent: vec![self.purpose(why)], ..new("User") });
        }
        // Without a value, there is nobody that it could be about.
        let each = |at: &Self, e: &'p Expr| (!matches!(e.k, E::None)).then(|| at.about(e));
        match &e.k {
            E::Try(e) => self.about(e),
            E::Bin(Op::Else, a, b) => Whom::one_of([a, b].into_iter().filter_map(|e| each(self, e)).collect(), e.s.0),
            E::If(all, no) => {
                let (mut at, mut found) = (self.clone(), vec![]);
                for (c, yes) in all {
                    let before = at.mark();
                    at.after(c);
                    found.extend(each(&at, yes));
                    at.back(before);
                }
                found.extend(each(self, no));
                Whom::one_of(found, e.s.0)
            }
            E::Match(_, arms) => Whom::one_of(arms.iter().filter_map(|a| each(self, &a.2)).collect(), e.s.0),
            E::List(all) => Whom::one_of(all.iter().filter_map(|e| each(self, e)).collect(), e.s.0),
            // The addresses of a list, or what a lookup table has for them.
            E::Comp(c) => {
                let mut found = None;
                self.clone().turn(&c.turns, &mut |_, _| false, &mut |at, _| found = at.about(&c.value).or_else(|| Some(Whom { maybe: true, ..at.about(c.key.as_ref()?)? })));
                found
            }
            E::Map(all) => Whom::one_of(all.iter().map(|(k, v)| self.about(v).or_else(|| self.about(k))).collect(), e.s.0).map(|w| Whom { maybe: true, ..w }),
            E::Rec(_, all) => all.iter().find_map(|f| self.about(&f.2).filter(|w| w.what == What::Address)).map(|w| Whom { what: What::Record, maybe: true, ..w }),
            E::Name(n) => self.name(n)?.whom.clone(),
            E::Field(on, n, _) => {
                if let Some(found) = self.filled(on, n, &mut |at, e| at.about(e)) {
                    return found;
                }
                let whom = self.about(on)?;
                match (whom.what, whom.into) {
                    (What::Row, Some(q)) => self.led(whom, q, &sql::steps(&q.fields.iter().find(|f| f.0 == *n)?.2)?),
                    (What::Row, None) => self.part(whom, n),
                    // Only its type says what is in there.
                    (What::Record, _) if whom.table != "User" => {
                        let address = self.all.p.tables.iter().any(|t| t.name == whom.table && t.cols.iter().any(|c| c.name == *n && *bare(&c.ty) == Ty::Email));
                        address.then_some(Whom { what: What::Address, table: "User", ..whom })
                    }
                    (What::Record, _) => Some(Whom { what: What::Address, ..whom }),
                    _ => None,
                }
            }
            // A part of an address still says whose it is.
            E::Str(parts) => parts.iter().find_map(|p| if let Part::Ex(e) = p { self.about(e) } else { None }).filter(|w| w.what == What::Address).map(|w| Whom { maybe: true, ..w }),
            E::Call(f, args) => match &f.k {
                E::Field(on, m, _) => {
                    let one = ["first", "last", "get"].contains(&m.as_str());
                    let whom = self.about(on).or_else(|| self.about(args.first().filter(|_| m == "concat")?))?;
                    match whom.what {
                        // The first one and the last one of a list are not the same.
                        What::Row | What::Record if one => Some(Whom { at: e.s.0, ..whom }),
                        What::Address => Some(Whom { maybe: whom.maybe || !one, ..whom }),
                        _ => None,
                    }
                }
                E::Name(n) => self.given_by(self.all.funcs.get(n.as_str())?, args, e.s.0),
                _ => None,
            },
            E::Db(op, q) if ["one", "all", "insert"].contains(&op.as_str()) => {
                let whom = Whom { into: q.into.as_ref().map(|_| &**q), ..new(self.all.tables.get(q.table.as_str())?.name.as_str()) };
                if whom.table != "User" {
                    let by_code = equal(q).iter().any(|b| self.all.codes.contains(&(whom.table, b.0)));
                    return Some(Whom { by_code, ..whom });
                }
                if op == "insert" {
                    // Whoever signs up makes the request.
                    let known_as = q.fields.iter().find(|f| f.0 == "email").and_then(|f| self.spell(&f.2));
                    return Some(Whom { me: true, known_as, ..whom });
                }
                let by = equal(q);
                // The same person again.
                if let Some(same) = by.iter().filter(|b| b.0 == "id").find_map(|b| self.surely(b.1)).filter(|w| w.what == What::Id && w.table == "User") {
                    return Some(Whom { what: What::Row, into: whom.into, read: e.s.0, ..same });
                }
                Some(Whom { known_as: by.iter().find(|b| b.0 == "email").and_then(|b| self.spell(b.1)), ..whom })
            }
            _ => None,
        }
    }
    /// The same, if there is no doubt.
    fn surely(&self, e: &'p Expr) -> Option<Whom<'p>> {
        self.about(e).filter(|w| !w.maybe)
    }
    /// Whom the value of a function is about.
    fn given_by(&self, f: &'p Func, args: &'p [Expr], s: usize) -> Option<Whom<'p>> {
        let ret = bare(&f.ret);
        if self.inside > DEEP || *ret == Ty::Bool {
            return None;
        }
        let at = self.enter(f, args);
        // Made from an address, like the domain of it.
        let given = at.names.iter().find_map(|x| x.1.whom.clone().filter(|w| w.what == What::Address));
        let finds = || f.uses.names.iter().any(|u| ["db.read", "db.write", "auth"].contains(&u.0.as_str()));
        let gives = match ret {
            Ty::SignedIn | Ty::Row(_) | Ty::Id(_) | Ty::Email | Ty::Text | Ty::List(_) | Ty::Map(..) if at.names.iter().any(|x| x.1.whom.is_some() || x.1.e.is_some()) || finds() => {
                let all = at.returned_by(f).into_iter().filter(|(e, _)| !matches!(e.k, E::None)).map(|(e, at)| at.about(e)).collect();
                Whom::one_of(all, s)
            }
            _ => None,
        };
        gives.map(|w| Whom { name: "", ..w }).or(given.filter(|_| !matches!(ret, Ty::SignedIn | Ty::Row(_) | Ty::Id(_))).map(|w| Whom { maybe: true, ..w }))
    }
    /// Asks it about what a field of a record was filled with, if that is known here.
    fn filled<X>(&self, on: &'p Expr, n: &str, look: &mut dyn FnMut(&Self, &'p Expr) -> X) -> Option<X> {
        match &on.k {
            E::Rec(_, all) => all.iter().find(|f| f.0 == n).map(|f| look(self, &f.2)),
            E::Try(on) => self.filled(on, n, look),
            E::Name(_) | E::Call(..) => self.through(on, |at, e| at.filled(e, n, look))?,
            _ => None,
        }
    }
    /// Whom a column of a row is about: its id, or an address.
    fn part(&self, whom: Whom<'p>, n: &str) -> Option<Whom<'p>> {
        let holds = |c: &&Column| c.name == n && (*bare(&c.ty) == Ty::Email || c.ty == list(Ty::Email));
        let what = if n == "id" { What::Id } else { self.all.tables.get(whom.table)?.cols.iter().find(holds).map(|_| What::Address)? };
        Some(Whom { what, into: None, ..whom })
    }
    /// The same for what a query puts in a field. `.author` and `.author.email` are
    /// about the same person.
    fn led(&self, whom: Whom<'p>, q: &'p Query, path: &[(&str, Span)]) -> Option<Whom<'p>> {
        let leads = |t: &str, c: &str| match self.all.tables.get(t)?.cols.iter().find(|x| x.name == c).map(|c| bare(&c.ty)) {
            Some(Ty::Id(to)) => self.all.tables.get(to.as_str()).map(|t| t.name.as_str()),
            _ => None,
        };
        let ((end, _), mut links) = path.split_last()?;
        let (mut to, mut end) = (whom.table, *end);
        for (c, _) in links {
            to = leads(to, c)?;
        }
        if let Some(t) = leads(to, end) {
            (to, links, end) = (t, path, "id");
        }
        if links.is_empty() {
            return self.part(whom, end);
        }
        let same = |e: &Expr| sql::steps(e).is_some_and(|s| s.len() >= links.len() && s.iter().zip(links).all(|(a, b)| a.0 == b.0));
        self.part(Whom::row(q.fields.iter().find(|f| same(&f.2))?.2.s.0, to), end)
    }
    /// How the address of someone with a name is spelled here.
    fn address_of(&self, w: &Whom<'p>) -> Option<String> {
        let name = Some(w.name).filter(|n| !n.is_empty())?;
        Some(format!("{}.email", self.name(name).and_then(|i| i.path.as_deref()).unwrap_or(name)))
    }
    /// Whose address `e` is, or a part of it, or was before it changed. With
    /// `record`, that can also be one with an address in it.
    fn address(&self, e: &'p Expr, record: bool, of: impl Fn(&Whom) -> bool) -> Option<Whom<'p>> {
        let is = |w: &Whom| (w.what == What::Address || record && w.what == What::Record) && of(w);
        self.about(e).filter(is).or_else(|| self.was(e).iter().find_map(|(e, at)| at.about(e).filter(is)))
    }
    /// Whether `e` is made from the address that is spelled like that, also under
    /// another name: `let domain = form.email.split("@").last()`. With `record`, that
    /// can also be one with this address in it.
    fn holds(&self, new: &str, e: &'p Expr, record: bool, deep: u8) -> bool {
        let is = |of: String| of == new || record && new.strip_prefix(&of).is_some_and(|rest| rest.starts_with('.'));
        if self.spell(e).is_some_and(is) || self.address(e, record, |w| w.known_as.as_deref() == Some(new)).is_some() {
            return true;
        }
        let each = |e: &'p Expr| self.holds(new, e, record, deep);
        match &e.k {
            E::Try(e) => each(e),
            E::Bin(Op::Else, a, b) => each(a) || each(b),
            E::Str(parts) => parts.iter().any(|p| matches!(p, Part::Ex(e) if each(e))),
            E::If(all, no) => all.iter().any(|(_, e)| each(e)) || each(no),
            E::Match(_, arms) => arms.iter().any(|a| each(&a.2)),
            E::List(all) => all.iter().any(each),
            E::Rec(_, all) if record => all.iter().any(|f| each(&f.2)),
            E::Call(f, args) => match &f.k {
                E::Field(on, ..) => each(on),
                _ => args.iter().any(|a| self.holds(new, a, true, deep)),
            },
            E::Name(_) if deep < DEEP => self.was(e).iter().any(|(e, at)| at.holds(new, e, record, deep + 2)) || self.through(e, |at, e| at.holds(new, e, record, deep + 1)) == Some(true),
            _ => false,
        }
    }
    /// Asks `look` about what a function returns, if it always returns the same
    /// expression, after no more than a few names. This is inside of it.
    fn returned<X>(mut self, f: &'p Func, look: impl FnOnce(&Self, &'p Expr) -> X) -> Option<X> {
        let (last, first) = f.body.split_last()?;
        for s in first {
            match s {
                Stmt::Let { name, e, var: false, .. } => self.bind(name, e),
                Stmt::Rows(..) => {}
                _ => return None,
            }
        }
        if let Stmt::Return(_, Some(e)) = last { Some(look(&self, e)) } else { None }
    }
    /// Asks it about what a condition comes down to: the one that a name stands
    /// for, or that a function returns.
    fn through<X>(&self, e: &'p Expr, look: impl FnOnce(&Self, &'p Expr) -> X) -> Option<X> {
        match &e.k {
            E::Name(n) => {
                let is = self.name(n)?;
                Some(look(if is.outside { self.outer.as_deref()? } else { self }, is.e?))
            }
            E::Call(f, args) if self.inside <= DEEP => {
                let E::Name(n) = &f.k else { return None };
                let f = self.all.funcs.get(n.as_str())?;
                self.enter(f, args).returned(f, look)
            }
            _ => None,
        }
    }

    /// What someone sent, as it came: a field of a form, a part of the path, a header or a cookie.
    fn sent(&self, e: &'p Expr) -> Option<String> {
        match &e.k {
            E::Name(n) if self.name(n).is_some_and(|i| i.sent) => Some(n.clone()),
            E::Call(f, args) => match &f.k {
                E::Field(on, m, _) => match (&on.k, m.as_str()) {
                    (E::Name(n), "get") if n == "cookie" => Some(()),
                    (E::Name(n), "header" | "language" | "bearer") if n == "request" => Some(()),
                    _ => None,
                }
                .map(|()| match &args[..] {
                    [] => format!("{}.{m}()", spelled(on).unwrap_or_default()),
                    [a] if spelled(a).is_some() => format!("{}.{m}({})", spelled(on).unwrap_or_default(), spelled(a).unwrap_or_default()),
                    _ => format!("{}.{m}(...)", spelled(on).unwrap_or_default()),
                }),
                _ => None,
            },
            _ => self.spell(e).filter(|s| SENT.iter().any(|k| s.starts_with(k))),
        }
    }
    /// Whether a value is written in the program, so that everyone can know what to send for it.
    fn plain(&self, e: &Expr) -> bool {
        match &e.k {
            E::Bool(_) | E::Int(_) | E::Float(_) | E::Str(_) | E::None => true,
            E::Field(of, ..) => matches!(&of.k, E::Name(t) if self.all.p.choices(t).is_some()),
            E::List(all) => all.iter().all(|e| self.plain(e)),
            E::Call(f, args) => matches!(&f.k, E::Name(n) if n == "language") && args.iter().all(|e| self.plain(e)),
            _ => false,
        }
    }
    /// What someone sent, if they choose this value with it: `form.admin`, `form.admin == true`,
    /// `form.years > 3`, `cookie.get("a") == "1"`, or that in a function. Not
    /// `if form.admin { true } else { false }`, which is there to say that they may.
    fn freely(&self, e: &'p Expr, deep: u8) -> Option<String> {
        if let Some(s) = self.sent(e) {
            return Some(s);
        }
        match &e.k {
            E::Not(e) | E::Try(e) => self.freely(e, deep),
            E::Bin(Op::And | Op::Or | Op::Else, a, b) => self.freely(a, deep).filter(|_| self.plain(b) || self.freely(b, deep).is_some()),
            // Compared with what is written here, it is still their choice.
            E::Bin(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::In | Op::Contains, a, b) if self.plain(b) => self.freely(a, deep),
            E::Bin(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::In | Op::Contains, a, b) if self.plain(a) => self.freely(b, deep),
            // The same word, tidied up, or something about it, or in a text with nothing else.
            E::Call(f, args) if matches!(&f.k, E::Field(_, m, _) if ["trim", "lower", "upper", "first", "replace"].contains(&m.as_str()) || ABOUT.contains(&m.as_str()) && args.iter().all(|a| self.plain(a))) => {
                if let E::Field(on, ..) = &f.k { self.freely(on, deep) } else { None }
            }
            E::Str(parts) => {
                let mut all = parts.iter().filter(|p| !matches!(p, Part::Lit(l) if l.trim().is_empty())).map(|p| if let Part::Ex(e) = p { self.freely(e, deep) } else { None });
                let first = all.next()??;
                all.all(|x| x.is_some()).then_some(first)
            }
            E::Name(_) | E::Call(..) if deep < DEEP => {
                let was = self.was(e).iter().find_map(|(e, at)| at.freely(e, deep + 1));
                was.or_else(|| self.ends(e)?.into_iter().find_map(|(e, at)| at.freely(e, deep + 1)))
            }
            _ => None,
        }
    }
    /// Whether a condition says something about `said`, if it is met, or if it is not. One
    /// side of an `and` that is not met says nothing where someone can choose the other one.
    fn limits(&self, e: &'p Expr, met: bool, said: &str) -> bool {
        match (&e.k, met) {
            (E::Not(e), _) => self.limits(e, !met, said),
            (E::Bin(Op::And, a, b), true) | (E::Bin(Op::Or, a, b), false) => self.limits(a, met, said) || self.limits(b, met, said),
            (E::Bin(Op::Or, a, b), true) | (E::Bin(Op::And, a, b), false) => {
                let (x, y) = (self.limits(a, met, said), self.limits(b, met, said));
                x && (y || !self.has_sent(b)) || y && !self.has_sent(a)
            }
            _ => {
                let mut found = false;
                crate::walk::expr(e, &mut |e| found |= matches!(e.k, E::Field(..) | E::Name(_) | E::Call(..)) && (self.spell(e).is_some_and(|s| s == said) || self.freely(e, 0).is_some_and(|s| s == said)));
                found
            }
        }
    }
    fn has_sent(&self, e: &'p Expr) -> bool {
        let mut found = false;
        crate::walk::expr(e, &mut |e| found |= self.sent(e).is_some());
        found
    }

    /// Whether a value is written in the program, or made from its settings, like
    /// `settings.staff.split(",")`. Then it is the same for everyone.
    fn is_fixed(&self, e: &Expr) -> bool {
        self.fixed_in(e, &mut vec![])
    }
    fn fixed_in<'x>(&self, e: &'x Expr, inner: &mut Vec<&'x str>) -> bool {
        match &e.k {
            E::Int(_) | E::Float(_) | E::Bool(_) | E::None => true,
            E::Str(parts) => parts.iter().all(|p| if let Part::Ex(e) = p { self.fixed_in(e, inner) } else { true }),
            E::Name(n) => inner.contains(&n.as_str()) || self.name(n).is_some_and(|i| i.fixed),
            E::Field(on, ..) => match &on.k {
                E::Name(n) if n == "settings" || self.all.p.choices(n).is_some() => true,
                _ => self.fixed_in(on, inner),
            },
            E::List(all) => all.iter().all(|e| self.fixed_in(e, inner)),
            E::Map(all) => all.iter().all(|(k, v)| self.fixed_in(k, inner) && self.fixed_in(v, inner)),
            E::Try(x) | E::Neg(x) | E::Not(x) => self.fixed_in(x, inner),
            E::Bin(_, a, b) => self.fixed_in(a, inner) && self.fixed_in(b, inner),
            E::Comp(c) | E::Holds(_, c) => {
                let outside = inner.len();
                let mut fixed = true;
                for l in &c.turns {
                    fixed &= self.fixed_in(&l.over, inner);
                    inner.extend(l.names.iter().map(|n| n.0.as_str()));
                }
                fixed &= c.key.iter().chain([&c.value]).chain(&c.cond).chain(&c.group).all(|e| self.fixed_in(e, inner));
                inner.truncate(outside);
                fixed
            }
            E::Call(f, args) => args.iter().all(|e| self.fixed_in(e, inner)) && match &f.k {
                // Without effects, it gives the same each time.
                E::Name(n) => self.all.funcs.get(n.as_str()).is_none_or(|f| f.uses.names.iter().all(|u| u.0 == "secrets" || u.0 == "log")),
                E::Field(on, ..) => match &on.k {
                    E::Name(n) if self.all.p.choices(n).is_some() => true,
                    _ => self.fixed_in(on, inner),
                },
                _ => false,
            },
            _ => false,
        }
    }

    /// Takes a condition apart into all that has to be true, or false, for that.
    fn learn(&mut self, e: &'p Expr, met: bool, deep: u8) {
        match (&e.k, met) {
            (E::Not(x), _) => self.learn(x, !met, deep),
            (E::Bin(Op::And, a, b), true) | (E::Bin(Op::Or, a, b), false) => {
                self.learn(a, met, deep);
                self.learn(b, met, deep);
            }
            (E::Name(n), _) if deep < DEEP && self.name(n).is_some_and(|i| i.e.is_some() && !i.outside) => {
                if let Some(e) = self.name(n).and_then(|i| i.e) {
                    self.learn(e, met, deep + 1);
                }
            }
            _ => self.known.push((e, met)),
        }
    }
    /// What only happens if `c` is met.
    fn after(&mut self, c: &'p Cond) {
        match c {
            Cond::If(e) => self.learn(e, true, 0),
            Cond::Let(n, _, e) => {
                self.known.extend(tells(e).then_some((e, true)));
                self.bind(n, e);
            }
        }
    }
    /// And if it is not.
    fn without(&mut self, c: &'p Cond) {
        match c {
            Cond::If(e) => self.learn(e, false, 0),
            Cond::Let(_, _, e) => self.known.extend(tells(e).then_some((e, false))),
        }
    }
    fn mark(&self) -> [usize; 2] {
        [self.known.len(), self.names.all.len()]
    }
    fn back(&mut self, to: [usize; 2]) {
        self.known.truncate(to[0]);
        self.names.truncate(to[1]);
    }
    /// Runs `f` with the names of a loop.
    fn turn(&mut self, all: &'p [Loop], look: Look<'_, 'p>, f: &mut dyn FnMut(&mut Self, Look<'_, 'p>)) {
        let outside = self.mark();
        for l in all {
            self.value(&l.over, look);
            if let Some((n, s)) = l.names.last() {
                self.bind(n, &l.over);
                // One of them is not all of them.
                if let Some(is) = self.names.get_mut(n) {
                    is.path = None;
                    if let Some(w) = is.whom.as_mut().filter(|w| w.what == What::Row) {
                        w.at = s.0;
                    }
                }
            }
        }
        f(self, look);
        self.back(outside);
    }

    fn block(&mut self, body: &'p [Stmt], look: Look<'_, 'p>) {
        let outside = self.mark();
        for s in body {
            match s {
                Stmt::If(turns, no) => {
                    self.turns(turns.iter().map(|t| (&t.0, &t.1)), no, look, |me, body, look| me.block(body, look));
                    // Whoever met the first conditions is not here any more, if those end the request.
                    let gone = turns.iter().take_while(|t| Gen::returns(&t.1));
                    gone.for_each(|t| self.without(&t.0));
                    if let [(c @ Cond::If(_), yes)] = &turns[..] {
                        if Gen::returns(no) && !Gen::returns(yes) {
                            self.after(c);
                        }
                    }
                }
                Stmt::For(l, body) => self.turn(std::slice::from_ref(l), look, &mut |me, look| me.block(body, look)),
                Stmt::Let { name, e, var: false, .. } => {
                    self.value(e, look);
                    self.bind(name, e);
                }
                // What can change later says nothing by itself.
                Stmt::Let { name, e, .. } => {
                    self.value(e, look);
                    self.names.push(name, Is { was: vec![(e, Rc::new(self.only(&[e])))], since: self.known.len(), ..Is::default() });
                }
                Stmt::Set(name, _, e) => {
                    self.value(e, look);
                    let Some(is) = self.names.get(name) else { continue };
                    if is.was.len() < MOST {
                        let more: Vec<_> = [e].into_iter().chain(self.known.iter().skip(is.since).map(|k| k.0)).take(MOST).collect();
                        let here = Rc::new(self.only(&more));
                        let Some(is) = self.names.get_mut(name) else { continue };
                        is.was.push((e, here.clone()));
                        is.why.extend(more.into_iter().skip(1).take(MOST.saturating_sub(is.why.len())).map(|e| (e, here.clone())));
                    }
                }
                s => crate::walk::stmt_if(s, &mut |e| {
                    self.value(e, look);
                    false
                }),
            }
        }
        self.back(outside);
    }
    /// Goes through every `if` and `else if`, and what comes after the last `else`.
    fn turns<X: ?Sized + 'p>(&mut self, all: impl Iterator<Item = (&'p Cond, &'p X)>, no: &'p X, look: Look<'_, 'p>, each: fn(&mut Self, &'p X, Look<'_, 'p>)) {
        let outside = self.mark();
        for (c, yes) in all {
            self.value(c.value(), look);
            let before = self.mark();
            self.after(c);
            each(self, yes, look);
            self.back(before);
            self.without(c);
        }
        each(self, no, look);
        self.back(outside);
    }
    fn value(&mut self, e: &'p Expr, look: Look<'_, 'p>) {
        if !look(e, self) {
            return;
        }
        match &e.k {
            E::Bin(op @ (Op::And | Op::Or), ..) => {
                let before = self.mark();
                for e in row(*op, e) {
                    self.value(e, look);
                    self.learn(e, *op == Op::And, 0);
                }
                self.back(before);
            }
            E::If(all, no) => self.turns(all.iter().map(|t| (&t.0, &t.1)), &**no, look, |me, e, look| me.value(e, look)),
            E::Comp(c) | E::Holds(_, c) => self.turn(&c.turns, look, &mut |me, look| {
                let before = me.mark();
                if let Some(e) = &c.cond {
                    me.value(e, look);
                    me.learn(e, true, 0);
                }
                c.key.iter().chain([&c.value]).chain(&c.group).chain(c.order.iter().map(|o| &o.0)).for_each(|e| me.value(e, look));
                me.back(before);
            }),
            E::Html(n) | E::Xml(n) => self.nodes(n, look),
            _ => crate::walk::expr_if(e, &mut |x| {
                let whole = std::ptr::eq(x, e);
                if !whole {
                    self.value(x, look);
                }
                whole
            }),
        }
    }
    fn nodes(&mut self, all: &'p [Node], look: Look<'_, 'p>) {
        for n in all {
            match n {
                Node::If(all, no) => self.turns(all.iter().map(|t| (&t.0, &t.1)), no, look, |me, nodes, look| me.nodes(nodes, look)),
                Node::For(l, kids) => self.turn(std::slice::from_ref(l), look, &mut |me, look| me.nodes(kids, look)),
                Node::Elem { attrs, kids, .. } => {
                    for e in attrs.iter().flat_map(|a| match &a.2 {
                        Attr::Flag => vec![],
                        Attr::Str(parts) => parts.iter().filter_map(|p| if let Part::Ex(e) = p { Some(e) } else { None }).collect(),
                        Attr::Ex(e) => vec![e],
                    }) {
                        self.value(e, look);
                    }
                    self.nodes(kids, look);
                }
                Node::Ex(e) => self.value(e, look),
                Node::Text(_) => {}
            }
        }
    }

    /// The text that this server signed, if `e` asks for that:
    /// `settings.link_key.verify("join as {form.email}", form.sig)`.
    fn verified(&self, e: &'p Expr, deep: u8) -> Option<Purpose<'p>> {
        match signs(e, "verify") {
            Some(parts) => Some(self.purpose(parts)),
            None if deep < DEEP => self.through(e, |at, e| at.verified(e, deep + 1))?,
            None => None,
        }
    }
    /// The person whose account a query changes.
    fn whose(&self, q: &'p Query) -> Option<Whom<'p>> {
        self.who_can_be(q).filter(|w| !w.maybe)
    }
    /// The same, also if it can be the account of someone else too.
    fn who_can_be(&self, q: &'p Query) -> Option<Whom<'p>> {
        equal(q).into_iter().filter(|(c, _)| *c == "id").find_map(|(_, e)| self.about(e)).filter(|w| w.what == What::Id && w.table == "User")
    }
    /// All who are known to be this person here, after for example
    /// `if user.id != me.id { return forbidden() }`.
    fn same(&self, w: &Whom<'p>) -> Vec<Whom<'p>> {
        let mut all = vec![w.clone()];
        for (at, e, met) in self.facts() {
            if let E::Bin(op @ (Op::Eq | Op::Ne), a, b) = &e.k {
                let (Some(a), Some(b)) = (at.surely(a), at.surely(b)) else { continue };
                if met == (*op == Op::Eq) && a.what == b.what && a.what != What::Address && (a.at == w.at || b.at == w.at) {
                    all.extend([a, b]);
                }
            }
        }
        all
    }
    /// Whether someone who came back from a mail surely has this account too. The
    /// message shows that the address is theirs, but anyone can have signed up with
    /// it, and then knows the password. So they have to be signed in to it, or to
    /// know that too.
    fn has_it(&self, w: &Whom<'p>) -> bool {
        !w.maybe && (self.same(w).iter().any(|w| w.me) || self.facts().any(|(at, e, met)| {
            let by = called(e, "auth", "login").filter(|_| met).and_then(|a| at.surely(a.first()?));
            by.is_some_and(|x| x.at == w.at && x.what == What::Address)
        }))
    }
    /// All that a function returns, if this is inside of it.
    fn returned_by(mut self, f: &'p Func) -> Vec<(&'p Expr, Self)> {
        fn returned(body: &[Stmt], all: &mut HashSet<*const Expr>) {
            for s in body {
                match s {
                    Stmt::Return(_, Some(e)) => _ = all.insert(e),
                    Stmt::If(turns, no) => turns.iter().map(|t| &t.1).chain([no]).for_each(|b| returned(b, all)),
                    Stmt::For(_, body) => returned(body, all),
                    _ => {}
                }
            }
        }
        let (mut found, mut all) = (vec![], HashSet::new());
        returned(&f.body, &mut all);
        self.block(&f.body, &mut |e, at| {
            if all.contains(&std::ptr::from_ref(e)) {
                found.push((e, at.clone()));
            }
            false
        });
        found
    }
    /// All that a name or a call can stand for, each with what is known there: of
    /// a function, everything that it returns.
    fn ends(&self, e: &'p Expr) -> Option<Vec<(&'p Expr, Place<'p>)>> {
        let E::Call(f, args) = &e.k else { return self.through(e, |at, e| vec![(e, at.clone())]) };
        let E::Name(n) = &f.k else { return None };
        let f = self.all.funcs.get(n.as_str()).filter(|_| self.inside <= DEEP)?;
        Some(self.enter(f, args).returned_by(f))
    }
}

/// To whom a message goes.
#[derive(Clone, Copy, PartialEq)]
enum Goes {
    /// To the address of whom the token in it is for.
    Home,
    /// To one that can be of someone else.
    Away,
    /// Nothing shows where it is written.
    Unseen,
}
/// Something that a route or a function does to the accounts, or what it calls.
#[derive(Clone, Copy)]
enum Does<'p> {
    /// Adds an account, or changes one.
    Saves { adds: bool, q: &'p Query },
    Calls(&'p Func, &'p [Expr]),
}
impl<'p> Does<'p> {
    fn of(e: &'p Expr, all: &Parts<'p>) -> Option<Self> {
        match &e.k {
            E::Db(op, q) if q.table == "User" && (op == "insert" || op == "update") => Some(Does::Saves { adds: op == "insert", q }),
            E::Call(f, args) => match &f.k {
                E::Name(n) => all.funcs.get(n.as_str()).filter(|_| all.acts.contains(n.as_str())).map(|f| {
                    #[cfg(test)]
                    WENT.set(WENT.get() + 1);
                    Does::Calls(f, args)
                }),
                _ => None,
            },
            _ => None,
        }
    }
}
/// A message with a token or a signature in it.
struct Mail<'p> {
    what: Purpose<'p>,
    /// What sends it.
    by: String,
    /// How its address is spelled there.
    to: Option<String>,
    goes: Goes,
    signed: bool,
    /// The column that a service sends it to, like `phone`. `None` for mail. Whoever got
    /// one has not shown that the other is theirs.
    way: Option<&'p str>,
    /// Where it says to whom it goes.
    s: Span,
}

/// What the routes that everyone can get to do to the accounts. Whoever has a
/// value that such a route gives was not picked by anyone.
pub(crate) struct Picks<'p> {
    all: Rc<Parts<'p>>,
    given: HashSet<(String, Option<String>)>,
    /// Where they write to accounts: what it is in, and what is known there.
    open: Vec<(String, Does<'p>, Place<'p>)>,
    /// The same, where only people get whom someone picked.
    rest: Vec<(String, Does<'p>, Place<'p>)>,
    mails: Vec<Mail<'p>>,
    /// Where `auth.sign_in` lets someone in, and what is known there.
    enters: Vec<(&'p Expr, Place<'p>)>,
    /// Where someone gets another password, by the place that says who.
    renews: HashMap<usize, Vec<Place<'p>>>,
    /// Whether anyone can sign up with a password, and with an address that they
    /// have not shown to be theirs.
    strangers: bool,
}
impl<'p> Picks<'p> {
    pub(crate) fn new(p: &'p Program) -> Self {
        Self::of(&Parts::new(p))
    }
    /// Whether the program only ever fills this column with `random.token()`. In a
    /// table of another program, that one can be the only one that does.
    pub(crate) fn is_code(&self, table: &Table, col: &str) -> bool {
        let it = (table.name.as_str(), col);
        if table.theirs { !self.all.others.contains(&it) } else { self.all.codes.contains(&it) }
    }
    fn of(parts: &Rc<Parts<'p>>) -> Self {
        let mut all = Picks { all: parts.clone(), given: HashSet::new(), open: vec![], rest: vec![], mails: vec![], enters: vec![], renews: HashMap::new(), strangers: false };
        // How each function was called so far.
        let mut seen = HashMap::new();
        // Routes that ask for something, and are not open to everyone so far.
        let mut closed: Vec<&'p Route> = parts.p.routes.iter().filter(|r| !matches!(r.access, Some(Access::SignedBy { .. }))).collect();
        // Nobody is asked anything before a job runs by itself.
        let mut alone: Vec<(String, &'p [Stmt], Place<'p>)> = parts.p.funcs.iter().filter(|f| f.every().is_some()).map(|f| (format!("job {}", f.name), &f.body[..], Place::new(parts))).collect();
        // What only happens for people who were picked, as far as it is known.
        let mut waiting: Vec<(String, Does<'p>, Place<'p>)> = vec![];
        // The changes that give something, until it is known that this is all.
        let (mut done, mut again) = (0, vec![]);
        loop {
            // The more everyone can get, the fewer conditions pick someone. So what
            // looked as if only some could get it is looked at again.
            let before = all.given.len();
            again.extend(done..all.open.len());
            done = all.open.len();
            for i in std::mem::take(&mut again) {
                let (_, Does::Saves { q, .. }, at) = &all.open[i] else { continue };
                let given = all.gives(q, at);
                all.given.extend(given);
                if q.fields.iter().any(|f| all.written(&f.2).is_none() && !all.given.contains(&(f.0.clone(), None))) {
                    again.push(i);
                }
            }
            let (open, still): (Vec<_>, Vec<_>) = closed.into_iter().partition(|r| match &r.access {
                Some(Access::SignedIn(who, s, Some(e))) => !all.picked(who, *s, e),
                _ => true,
            });
            closed = still;
            let mut next: Vec<(String, &'p [Stmt], Place<'p>)> = open.iter().map(|r| (format!("{} {}", r.method, r.path), &r.body[..], Place::start(parts, r))).collect();
            next.append(&mut alone);
            let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut waiting).into_iter().partition(|w| !all.closed(w.1, &w.2));
            waiting = later;
            let mut found = now;
            if next.is_empty() && found.is_empty() && all.given.len() == before {
                break;
            }
            while !next.is_empty() || !found.is_empty() {
                for (name, does, at) in std::mem::take(&mut found) {
                    match does {
                        Does::Calls(f, args) => {
                            if let Some(inside) = at.go(f, args, &mut seen) {
                                next.push((format!("{} {}", f.kind(), f.name), &f.body, inside));
                            }
                        }
                        Does::Saves { .. } => all.open.push((name, does, at)),
                    }
                }
                for (name, body, mut at) in std::mem::take(&mut next) {
                    // The tokens, the ones that go out here, and whether a mail does.
                    let (mut tokens, mut gone, mut mails) = (vec![], HashSet::new(), false);
                    at.block(body, &mut |e, at| {
                        if let Some([_, Expr { k: E::Str(why), .. }, ..]) = called(e, "auth", "token") {
                            tokens.push((e.s, at.purpose(why)));
                        }
                        if let Some([to, about, text]) = called(e, "mail", "send") {
                            let to = (at.surely(to).filter(|w| w.what == What::Address), at.spell(to), to.s);
                            [about, text].iter().for_each(|x| all.mail(&to, x, at, &name, &mut gone, None));
                            mails = true;
                        }
                        if let Some(Texted { to, sent, .. }) = texted(parts.p, e) {
                            let (whom, col) = at.col(to).unzip();
                            all.mail(&(whom, at.spell(to), to.s), sent, at, &name, &mut gone, Some(col.unwrap_or("")));
                            mails = true;
                        }
                        if called(e, "auth", "sign_in").is_some() {
                            all.enters.push((e, at.clone()));
                        }
                        if let Some(does) = Does::of(e, parts) {
                            let to = if all.closed(does, at) { &mut waiting } else { &mut found };
                            to.push((name.clone(), does, at.clone()));
                        }
                        true
                    });
                    // Without a mail, nobody gets any.
                    let unseen = tokens.into_iter().filter(|t| mails && !gone.contains(&t.0));
                    all.mails.extend(unseen.map(|(s, what)| Mail { what, by: name.clone(), to: None, goes: Goes::Unseen, signed: false, way: None, s }));
                }
            }
        }
        // Whoever was picked by an address can still be someone else.
        while let Some((name, does, at)) = waiting.pop() {
            let Does::Calls(f, args) = does else {
                all.rest.push((name, does, at));
                continue;
            };
            if let Some(mut inside) = at.go(f, args, &mut seen) {
                inside.block(&f.body, &mut |e, at| {
                    if called(e, "auth", "sign_in").is_some() {
                        all.enters.push((e, at.clone()));
                    }
                    waiting.extend(Does::of(e, parts).map(|does| (name.clone(), does, at.clone())));
                    true
                });
            }
        }
        for (_, does, at) in all.open.iter().chain(&all.rest) {
            if let Does::Saves { q, .. } = does {
                if let Some(w) = at.whose(q).filter(|_| new_password(q, at)) {
                    all.renews.entry(w.at).or_default().push(at.clone());
                }
            }
        }
        all.strangers = all.open.iter().any(|(_, does, at)| match does {
            Does::Saves { adds: true, q } => password(q).is_some_and(|e| !never_fits(e, at)) && !(new_password(q, at) && all.proven(q, at)),
            _ => false,
        });
        all
    }
    /// Finds the tokens and signatures in a message, also under another name. `to`
    /// is whose address it goes to, and how that is spelled.
    fn mail(&mut self, to: &(Option<Whom<'p>>, Option<String>, Span), text: &'p Expr, at: &Place<'p>, by: &str, gone: &mut HashSet<Span>, way: Option<&'p str>) {
        within(text, at, &mut HashSet::new(), 0, &mut |e, at| {
            let (what, home, signed) = if let Some([id, Expr { k: E::Str(why), .. }, ..]) = called(e, "auth", "token") {
                gone.insert(e.s);
                let home = match (at.surely(id), &to.0) {
                    (Some(id), Some(w)) if id.at == w.at => true,
                    _ if way.is_some() => false,
                    (Some(id), _) => id.known_as.is_some() && id.known_as == to.1,
                    _ => false,
                };
                (&why[..], home, false)
            } else if let Some(text) = signs(e, "sign") {
                (text, false, true)
            } else {
                return;
            };
            self.mails.push(Mail { what: at.purpose(what), by: by.into(), to: to.1.clone(), goes: if home { Goes::Home } else { Goes::Away }, signed, way, s: to.2 });
        });
    }

    /// The values that a query writes to an account, other than for people whom
    /// someone picked: the column, and the value if it is written in place.
    fn gives(&self, q: &'p Query, at: &Place<'p>) -> Vec<(String, Option<String>)> {
        // A change inside a column can be anything.
        let mut all: Vec<_> = q.paths.iter().map(|p| (p.names[0].0.clone(), None)).collect();
        for (col, _, e) in q.fields.iter().filter(|f| !self.keeps(&f.0, &f.2, q, at)) {
            let mut found = BTreeSet::new();
            self.can_be(e, at, 0, &mut found);
            all.extend(found.into_iter().map(|v| (col.clone(), v)));
        }
        all
    }
    /// A value that is written in place, and can only be this one.
    fn written(&self, e: &Expr) -> Option<String> {
        match &e.k {
            E::Bool(b) => Some(b.to_string()),
            E::None => Some("none".into()),
            E::Field(of, n, _) if matches!(&of.k, E::Name(t) if self.all.p.choices(t).is_some()) => Some(n.clone()),
            _ => None,
        }
    }
    /// All that a value can be for people whom nobody picked. `None` stands for
    /// anything that is not written in place.
    fn can_be(&self, e: &'p Expr, at: &Place<'p>, deep: u8, found: &mut BTreeSet<Option<String>>) {
        // `if user.email == settings.owner { Role.Admin } else { Role.Member }`
        if found.contains(&None) || self.only_picked(at) {
            return;
        }
        let is = match &e.k {
            _ if self.written(e).is_some() => self.written(e),
            E::If(all, no) => {
                let mut at = at.clone();
                for (c, yes) in all {
                    let before = at.mark();
                    at.after(c);
                    self.can_be(yes, &at, deep, found);
                    at.back(before);
                    at.without(c);
                }
                return self.can_be(no, &at, deep, found);
            }
            _ if self.picks(at, e, true, 0) => Some("false".into()),
            E::Name(_) | E::Call(..) if deep < DEEP => match at.ends(e) {
                Some(all) => return all.iter().for_each(|(e, at)| self.can_be(e, at, deep + 1, found)),
                None => None,
            },
            _ => None,
        };
        found.insert(is);
    }
    /// Whether nobody gets `true` in a column that had something else there:
    /// `.confirmed = user.confirmed and user.email == form.email`.
    fn keeps(&self, col: &str, e: &'p Expr, q: &'p Query, at: &Place<'p>) -> bool {
        row(Op::And, e).into_iter().any(|e| match &e.k {
            E::Col(c) => c == col,
            E::Field(on, c, _) => c == col && at.surely(on).zip(at.whose(q)).is_some_and(|(a, b)| a.at == b.at && a.what == What::Row),
            _ => false,
        })
    }

    /// Whether only people who were picked meet this condition of a route.
    pub(crate) fn picked(&self, who: &'p str, s: Span, e: &'p Expr) -> bool {
        let mut at = Place::new(&self.all);
        at.person(who, s, What::Row, "User", true, None);
        self.picks(&at, e, true, 0)
    }
    /// The columns of an account that a condition asks for, also under another name, and in
    /// a function that it calls.
    fn asks_of(&self, e: &'p Expr, names: &Meant<'p>, out: &mut Vec<&'p str>) {
        self.asks_in(e, names, &mut HashSet::new(), out);
    }
    /// `seen` has the functions that this was in already, with the parameter that is the
    /// account, or a column of it.
    fn asks_in(&self, e: &'p Expr, names: &Meant<'p>, seen: &mut HashSet<(&'p str, &'p str, &'p str)>, out: &mut Vec<&'p str>) {
        let bool_or_enum = |c: &str| self.column(c).is_some_and(chooses);
        compared(e, &|e| names.col(e), &mut |c, fixed| if fixed || bool_or_enum(c) { out.push(c) });
        crate::walk::expr(e, &mut |e| {
            let E::Call(f, args) = &e.k else { return };
            let E::Name(n) = &f.k else { return };
            let Some(f) = self.all.funcs.get(n.as_str()) else { return };
            let (mut inside, mut new) = (Meant::default(), false);
            for (param, a) in f.params.iter().zip(args) {
                match (&a.k, names.col(tidied(a))) {
                    (E::Name(n), _) if n == names.who => {
                        inside.who = &param.0;
                        new |= seen.insert((&f.name, &param.0, ""));
                    }
                    (_, Some(c)) => {
                        inside.cols.insert(&param.0, c);
                        new |= seen.insert((&f.name, &param.0, c));
                    }
                    _ => {}
                }
            }
            if !new {
                return;
            }
            inside.lets(&f.body);
            for s in &f.body {
                // Only what it gives back is known to matter.
                if let Stmt::Return(_, Some(e)) = s {
                    self.asks_in(e, &inside, seen, out);
                }
            }
        });
    }
    /// The columns of an account that this condition looks at, also in the functions that it
    /// calls. In a line of a table, there is no name in front of them.
    pub(crate) fn looks_at(&self, e: &'p Expr, who: Option<&str>, out: &mut BTreeSet<&'p str>) {
        self.looks_into(e, who, &mut HashSet::new(), out);
    }
    /// `seen` has the functions that this was in already, with the parameter that is the account.
    fn looks_into(&self, e: &'p Expr, who: Option<&str>, seen: &mut HashSet<(&'p str, &'p str)>, out: &mut BTreeSet<&'p str>) {
        crate::walk::expr(e, &mut |e| match (&e.k, who) {
            (E::Col(c), None) => _ = out.insert(c),
            (E::Field(on, c, _), Some(who)) if matches!(&on.k, E::Name(n) if n == who) => _ = out.insert(c),
            (E::Call(f, args), Some(who)) => {
                let E::Name(n) = &f.k else { return };
                let Some(f) = self.all.funcs.get(n.as_str()) else { return };
                for (param, _) in f.params.iter().zip(args).filter(|(_, a)| matches!(&a.k, E::Name(n) if n == who)) {
                    if !seen.insert((&f.name, &param.0)) {
                        continue;
                    }
                    f.body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| {
                        // What is in there has been walked through by this already.
                        match &e.k {
                            E::Field(on, c, _) if matches!(&on.k, E::Name(n) if *n == param.0) => _ = out.insert(c),
                            E::Call(..) => self.looks_into(e, Some(&param.0), seen, out),
                            _ => {}
                        }
                    }));
                }
            }
            _ => {}
        });
    }
    /// The columns that people fill in themselves in their own account, or in one that they
    /// make: where, which one, with what, and what they send for it.
    fn own_choices(&self) -> Vec<(&str, &'p str, &'p Expr, String)> {
        let mut found = vec![];
        for (name, does, at) in &self.open {
            // With `for user`, the lines in User decide, and there is a rule about those.
            let Does::Saves { q, .. } = *does else { continue };
            for (c, _, e) in q.fields.iter().filter(|_| q.whom.is_none()) {
                if !self.column(c).is_some_and(|c| chooses(c) || matches!(bare(&c.ty), Ty::Text | Ty::Int)) {
                    continue;
                }
                // What else they get was written by whoever made the program, or is in the database.
                let Some(said) = at.freely(e, 0) else { continue };
                // A route that asks which one it is has decided about that.
                let asked = at.facts().any(|(at, e, met)| at.limits(e, met, &said));
                if !asked && self.gives(q, at).iter().any(|(x, v)| x == c && v.is_none()) {
                    found.push((&name[..], &c[..], e, said));
                }
            }
        }
        found
    }
    /// What each person chooses in this route about their own account, where another route
    /// does something else for some of them. That can be fine, like for a color, so it is
    /// only said.
    pub(crate) fn chosen_in(&self, name: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for (_, c, ..) in self.own_choices().into_iter().filter(|x| x.0 == name) {
            let looks = self.all.p.routes.iter().find(|r| {
                let Some(Access::SignedIn(who, ..)) = &r.access else { return false };
                let (mut asked, names) = (vec![], Meant::new(who, &r.body));
                asking(&r.body, &mut |e| self.asks_of(e, &names, &mut asked));
                asked.contains(&c)
            });
            out.extend(looks.map(|r| format!("everyone chooses their own `.{c}` here, and `{} {}` asks for it", r.method, r.path)).filter(|s| !out.contains(s)));
        }
        out
    }
    /// The route that lets anyone get an account that meets this condition, if there is one.
    pub(crate) fn anyone_gets(&self, e: &'p Expr) -> Option<&str> {
        let picked = self.picks(&Place { account: true, ..Place::new(&self.all) }, e, true, 0);
        if picked { None } else { self.gives_any(e) }
    }
    /// The same for the condition of a route, like `when user.admin`.
    pub(crate) fn anyone_enters(&self, who: &'p str, s: Span, e: &'p Expr) -> Option<&str> {
        if self.picked(who, s, e) { None } else { self.gives_any(e) }
    }
    fn gives_any(&self, e: &'p Expr) -> Option<&str> {
        let mut asks = vec![];
        crate::walk::expr(e, &mut |e| if let Some(c) = asked(e) { asks.push(c) });
        // What every new account has is nothing that a route gives.
        let new = |c: &str| self.column(c).and_then(|c| self.written(c.default.as_ref()?));
        let fits = |c: &str, v: &str| new(c).is_none_or(|n| n != v) && self.with_value(e, c, v) != Some(false);
        let gives = |q: &'p Query, at: &Place<'p>| self.gives(q, at).iter().any(|(c, v)| asks.contains(&c.as_str()) && v.as_ref().is_none_or(|v| fits(c, v)));
        self.open.iter().find(|(_, does, at)| matches!(does, Does::Saves { q, .. } if gives(q, at))).map(|o| &o.0[..])
    }
    /// Whether a condition is met in a row that has `v` in the column `col`, if that
    /// says it.
    fn with_value(&self, e: &Expr, col: &str, v: &str) -> Option<bool> {
        let it = |e: &Expr| asked(e) == Some(col);
        let is = |e: &Expr| self.written(e).map(|w| w == v);
        match &e.k {
            _ if it(e) => Some(v == "true"),
            E::Not(x) => self.with_value(x, col, v).map(|b| !b),
            E::Bin(op @ (Op::And | Op::Or), a, b) => {
                // One side is enough to say no to both, or yes to one of them.
                let (a, b, enough) = (self.with_value(a, col, v), self.with_value(b, col, v), *op == Op::Or);
                if a == Some(enough) || b == Some(enough) { Some(enough) } else { a.and(b) }
            }
            E::Bin(op @ (Op::Eq | Op::Ne), a, b) if it(a) || it(b) => is(if it(a) { b } else { a }).map(|same| same == (*op == Op::Eq)),
            E::Bin(Op::In, a, b) if it(a) => if let E::List(all) = &b.k { Some(all.iter().map(is).collect::<Option<Vec<_>>>()?.contains(&true)) } else { None },
            _ => None,
        }
    }
    /// Whether nobody gets to this place but people who were picked.
    fn only_picked(&self, at: &Place<'p>) -> bool {
        at.known.iter().any(|(e, met)| self.picks(at, e, *met, 0))
    }
    /// The same for what is done there. With `for user` the lines in `User` say who
    /// may, like `change .is_staff by User where .is_staff`.
    fn closed(&self, does: Does<'p>, at: &Place<'p>) -> bool {
        let lines = || {
            let Does::Saves { adds: false, q } = does else { return None };
            q.whom.as_ref()?.who.as_ref()?;
            let t = self.all.tables.get("User")?;
            let me = Place { account: true, ..Place::new(&self.all) };
            let mut cols = q.fields.iter().map(|f| &f.0).chain(q.paths.iter().map(|p| &p.names[0].0));
            cols.find(|c| {
                let mut lines = t.rules.iter().filter(|r| r.may.contains(&May::Change) && r.cols.iter().any(|x| x.0 == **c));
                lines.all(|r| matches!(r.by, By::Account(_)) && r.when.as_ref().is_some_and(|e| self.picks(&me, e, true, 0)))
            })
        };
        self.only_picked(at) || lines().is_some()
    }
    fn column(&self, n: &str) -> Option<&'p Column> {
        self.all.tables.get("User")?.cols.iter().find(|c| c.name == n)
    }
    /// Whether somebody was picked if `e` is met, or if it is not: it asks for a
    /// `Bool` of theirs, for one of several choices, or for who they are. What a
    /// new account has from the start picks nobody, and neither does what a route
    /// that is open to everyone gives.
    fn picks(&self, at: &Place<'p>, e: &'p Expr, met: bool, deep: u8) -> bool {
        // Their whole address, and not a part that anyone can have in theirs.
        let whole = |e: &'p Expr| at.surely(e).is_some_and(|w| w.what == What::Address && w.table == "User" && (w.me || !w.sent.is_empty())) && at.spell(e).is_some_and(|s| s.ends_with(".email"));
        let of = |e: &'p Expr| match &e.k {
            E::Field(b, n, _) if at.surely(b).is_some_and(|w| w.what == What::Row && w.table == "User" && (w.me || !w.sent.is_empty()) && w.into.is_none()) => self.column(n),
            E::Col(n) if at.account => self.column(n),
            _ => None,
        };
        let kept = |c: &Column, v: &str| {
            let first = match c.default.as_ref().map(|d| &d.k) {
                Some(E::Bool(b)) => b.to_string() == v,
                Some(E::Field(_, d, _)) => d == v,
                _ => false,
            };
            !first && !self.given.contains(&(c.name.clone(), None)) && !self.given.contains(&(c.name.clone(), Some(v.into())))
        };
        // The column has one of these values if it is met, or one of all others.
        let among = |a: &'p Expr, all: &[&Expr], met: bool| {
            if met && whole(a) {
                return !all.is_empty() && all.iter().all(|e| at.is_fixed(e));
            }
            let Some(c) = of(a) else { return false };
            let fixed: Option<Vec<&str>> = all.iter().map(|e| match (&c.ty, &e.k) {
                (Ty::Enum(t), E::Field(of, n, _)) if matches!(&of.k, E::Name(o) if o == t) && self.all.p.has_choice(t, n) => Some(n.as_str()),
                (Ty::Bool, E::Bool(b)) => Some(if *b { "true" } else { "false" }),
                _ => None,
            }).collect();
            let (mut some, Some(these)) = (false, fixed) else { return false };
            let mut kept = |v: &str| {
                some = true;
                kept(c, v)
            };
            let all = match &c.ty {
                _ if met => these.iter().all(|v| kept(v)),
                Ty::Enum(t) => self.all.p.choices(t).unwrap_or_default().iter().filter(|v| !these.contains(&v.name.as_str())).all(|v| kept(&v.name)),
                _ => ["true", "false"].iter().filter(|v| !these.contains(v)).all(|v| kept(v)),
            };
            all && some
        };
        match (&e.k, met) {
            (E::Not(x), _) => self.picks(at, x, !met, deep),
            (E::Bin(Op::And, a, b), true) | (E::Bin(Op::Or, a, b), false) => self.picks(at, a, met, deep) || self.picks(at, b, met, deep),
            (E::Bin(Op::Or, a, b), true) | (E::Bin(Op::And, a, b), false) => self.picks(at, a, met, deep) && self.picks(at, b, met, deep),
            (E::Field(..) | E::Col(_), _) => of(e).is_some_and(|c| c.ty == Ty::Bool && kept(c, if met { "true" } else { "false" })),
            (E::Bin(op @ (Op::Eq | Op::Ne), a, b), _) => {
                let met = met == (*op == Op::Eq);
                among(a, &[b], met) || among(b, &[a], met)
            }
            (E::Bin(Op::In, a, b), _) => match &b.k {
                E::List(all) => among(a, &all.iter().collect::<Vec<_>>(), met),
                _ => among(a, &[b], met),
            },
            // `user.email.ends_with("@example.com")`: someone gave them that address.
            (E::Call(f, args), true) if matches!(&f.k, E::Field(on, m, _) if m == "ends_with" && whole(on)) => {
                matches!(&args[..], [Expr { k: E::Str(parts), .. }] if matches!(parts.first(), Some(Part::Lit(l)) if l.starts_with('@') && (l.len() > 1 || parts.len() > 1))) && at.is_fixed(&args[0])
            }
            (E::Name(_) | E::Call(..), _) if deep < DEEP => at.through(e, |at, e| self.picks(at, e, met, deep + 1)).unwrap_or(false),
            _ => false,
        }
    }

    /// Whether every message with this in it only goes to one address: the one
    /// that is named in it at this place, or that of whom the token is for. If
    /// not, what sends it somewhere else.
    fn arrives(&self, what: &Purpose, signed: bool, named: Option<usize>) -> Result<(), &str> {
        let wrong = self.mails.iter().filter(|m| m.signed == signed && alike(m.what.parts, what.parts)).find(|m| m.way.is_some() || match named {
            None => m.goes != Goes::Home,
            Some(i) => m.to.is_none() || m.what.values[i] != m.to,
        });
        wrong.map_or(Ok(()), |m| Err(&m.by))
    }
    /// Whether nobody else can get into the account that a query changes. Nor does
    /// it matter who knew the password if that is a new one from here on.
    fn sure(&self, q: &'p Query, at: &Place<'p>) -> bool {
        // `auth.login(form.email, form.password)`, and then `where .email == form.email`.
        let fits = |by: String| at.facts().any(|(at, e, met)| met && called(e, "auth", "login").and_then(|a| at.spell(a.first()?)).as_ref() == Some(&by));
        let theirs = |w: Whom<'p>| at.has_it(&w) || self.renewed(&w, at, |_, _, _| false);
        !self.strangers || new_password(q, at) || at.whose(q).is_some_and(theirs) || self.address(q, at).is_some_and(fits)
    }
    /// Whether this person gets another password whenever they get to this place.
    /// `fine` says which conditions can be around that besides the ones here.
    fn renewed(&self, w: &Whom<'p>, at: &Place<'p>, fine: impl Fn(&Place<'p>, &'p Expr, bool) -> bool) -> bool {
        let here = |e: &Expr, met: bool| at.facts().any(|k| std::ptr::eq(k.1, e) && k.2 == met);
        self.renews.get(&w.at).into_iter().flatten().any(|by| by.facts().all(|(at, e, met)| here(e, met) || fine(at, e, met)))
    }
    /// Whether people get a column by opening a mail. Others say that someone was
    /// picked by hand, or everyone has them from the start.
    fn by_mail(&self, c: &Column) -> bool {
        let gives = |q: &'p Query, at: &Place<'p>| self.gives(q, at).iter().any(|g| g.0 == c.name && !matches!(g.1.as_deref(), Some("false" | "none")));
        !c.default.as_ref().is_some_and(|d| !takes_away(d)) && self.open.iter().any(|(_, does, at)| match does {
            Does::Saves { q, .. } => {
                let came = at.whose(q).is_some_and(|w| at.same(&w).iter().any(|w| !w.sent.is_empty() && w.sent.iter().all(|what| self.ways(what).iter().all(Option::is_none))));
                (came || self.signed(q, at)) && gives(q, at)
            }
            _ => false,
        })
    }
    /// How the messages with this token go out.
    fn ways(&self, what: &Purpose) -> BTreeSet<Option<&'p str>> {
        self.mails.iter().filter(|m| !m.signed && alike(m.what.parts, what.parts)).map(|m| m.way).collect()
    }
    /// Whether `c` says of an account that what is in the column `of` is theirs: only a
    /// token sets it that went there, and whatever changes that column takes it away.
    fn shows(&self, c: &Column, of: &str) -> bool {
        let starts = c.default.as_ref().is_none_or(takes_away);
        starts && self.open.iter().all(|(_, does, at)| {
            let Does::Saves { q, adds } = *does else { return true };
            let gives = self.gives(q, at).iter().any(|g| g.0 == c.name && !matches!(g.1.as_deref(), Some("false" | "none")));
            let moves = q.fields.iter().any(|f| f.0 == of) || q.paths.iter().any(|p| p.names[0].0 == of);
            let here = |what: &Purpose| self.mails.iter().filter(|m| !m.signed && alike(m.what.parts, what.parts)).all(|m| m.way == Some(of) && m.goes == Goes::Home);
            let came = || at.whose(q).is_some_and(|w| at.same(&w).iter().any(|w| !w.sent.is_empty() && w.sent.iter().all(here)));
            if gives { !moves && came() && self.sure(q, at) } else { !moves || adds || q.fields.iter().any(|f| f.0 == c.name && takes_away(&f.2)) }
        })
    }
    /// Whether a query is about an address that was sent a link which this server
    /// signed. Also if it is known to be the same as that one:
    /// `if form.email != me.email { return forbidden() }`.
    fn signed(&self, q: &'p Query, at: &Place<'p>) -> bool {
        let Some(new) = self.address(q, at).or_else(|| at.address_of(&at.whose(q)?)) else { return false };
        let same = at.facts().filter_map(|(at, e, met)| match &e.k {
            E::Bin(op @ (Op::Eq | Op::Ne), a, b) if met == (*op == Op::Eq) => match (at.spell(a)?, at.spell(b)?) {
                (a, b) if a == new => Some(b),
                (a, b) if b == new => Some(a),
                _ => None,
            },
            _ => None,
        });
        same.chain([new.clone()]).any(|new| self.theirs(Some(new), q, at).is_some_and(|x| x.is_ok()))
    }
    /// The address that an account gets, or that it is found by.
    fn address(&self, q: &'p Query, at: &Place<'p>) -> Option<String> {
        let by = || equal(q).into_iter().find(|b| b.0 == "email").map(|b| b.1);
        match q.fields.iter().find(|f| f.0 == "email").map(|f| &f.2).or_else(by) {
            Some(e) => at.spell(e),
            None => at.whose(q)?.known_as,
        }
    }
    /// Whether this address was sent something, and came back with it: in a token,
    /// `change to {form.email}`, in a link that this server signed, or a code that
    /// finds an invitation for it. `None` if nothing came back, and what is wrong if
    /// that went to another address.
    fn theirs(&self, new: Option<String>, q: &'p Query, at: &Place<'p>) -> Option<Result<(), &str>> {
        let new = Some(new?);
        let names = || at.places().flat_map(|p| p.names.iter());
        let mut invited = names().filter(|x| x.1.whom.as_ref().is_some_and(|w| w.by_code && !w.maybe)).map(|(n, is)| is.path.as_deref().unwrap_or(n));
        if invited.any(|name| new.as_deref().and_then(|new| new.strip_prefix(name)).is_some_and(|col| col.starts_with('.'))) {
            return Some(Ok(()));
        }
        let named = |what: &Purpose| what.values.iter().position(|v| *v == new);
        let tokens = names().filter_map(|x| x.1.whom.as_ref()).filter(|w| !w.maybe).map(|w| w.sent.clone()).chain(at.whose(q).map(|w| w.sent));
        let links = at.facts().filter(|k| k.2).filter_map(|(at, e, _)| at.verified(e, 0));
        // Where it can have been one of several, each has to say it.
        let every = |all: Vec<Purpose>, signed: bool| all.iter().map(|what| Some(self.arrives(what, signed, Some(named(what)?)))).reduce(|a, b| Some(a?.and(b?)))?;
        let mut all = tokens.map(|t| (t, false)).chain(links.map(|l| (vec![l], true))).filter_map(|(what, signed)| every(what, signed));
        let first = all.next()?;
        Some(first.or_else(|wrong| all.find(|x| x.is_ok()).unwrap_or(Err(wrong))))
    }
    /// Whether that is so for the account that a query makes, changes or finds.
    fn proven(&self, q: &'p Query, at: &Place<'p>) -> bool {
        self.theirs(self.address(q, at), q, at).is_some_and(|x| x.is_ok())
    }
    /// Where someone gives an account an address without a sign that it is theirs,
    /// and what is wrong there. `keeps` is a column that must not stay as it is then.
    fn unproven(&self, keeps: Option<&str>) -> Option<(&str, String)> {
        self.open.iter().find_map(|(name, does, at)| {
            let Does::Saves { adds, q } = *does else { return None };
            let new = &q.fields.iter().find(|f| f.0 == "email")?.2;
            let nothing = if keeps.and_then(|c| self.column(c)).is_some_and(|c| c.ty != Ty::Bool) { "none" } else { "false" };
            // An account that is new has nothing yet.
            let resets = |c: &str| adds || q.fields.iter().any(|f| f.0 == c && (takes_away(&f.2) || self.stays(&f.2, new, q, at)));
            match self.theirs(at.spell(new), q, at) {
                Some(Ok(())) if self.sure(q, at) => None,
                _ if keeps.is_some_and(resets) => None,
                Some(Ok(())) => Some((&**name, format!("`{name}` gives an account its address for whoever opens a mail, and someone else can have asked for that. {}", ask_who(q, at)))),
                Some(Err(by)) => Some((&**name, format!("`{by}` sends what `{name}` takes for the new address to another one. Send it to the new address itself."))),
                None => Some((&**name, format!("`{name}` changes the address and leaves it. Set `.{} = {nothing}` there too, or take a token for the new address first.", keeps.unwrap_or("confirmed")))),
            }
        })
    }
    /// Whether this can only be true if the address stays what it was.
    fn stays(&self, e: &'p Expr, new: &'p Expr, q: &'p Query, at: &Place<'p>) -> bool {
        let old = |e: &'p Expr| match &e.k {
            E::Col(c) => c == "email",
            E::Field(on, n, _) => n == "email" && at.surely(on).zip(at.whose(q)).is_some_and(|(a, b)| a.at == b.at && a.what == What::Row),
            _ => false,
        };
        let same = |e: &'p Expr| at.spell(new).is_some() && at.spell(e) == at.spell(new);
        row(Op::And, e).into_iter().any(|e| matches!(&e.k, E::Bin(Op::Eq, a, b) if old(a) && same(b) || old(b) && same(a)))
    }
    /// Whether `c` says of an account that its address was confirmed. If not, what
    /// to do about that.
    fn confirms(&self, c: &Column) -> Result<(), String> {
        let n = &c.name;
        let not = |why: String| Err(format!("`.{n}` does not say that, because {why}"));
        if c.default.as_ref().is_some_and(|d| !takes_away(d)) {
            return not(format!("every new account has it. Let it start as `{}`.", if c.ty == Ty::Bool { "false" } else { "none" }));
        }
        // Only for whoever a token was for.
        for (name, does, at) in &self.open {
            let Does::Saves { q, .. } = does else { continue };
            if !self.gives(q, at).iter().any(|g| g.0 == *n && !matches!(g.1.as_deref(), Some("false" | "none"))) {
                continue;
            }
            let came = at.whose(q).map_or(vec![], |w| at.same(&w)).into_iter().filter(|w| !w.sent.is_empty());
            let sent: Vec<_> = came.map(|w| w.sent.iter().try_for_each(|what| self.arrives(what, false, None).map_err(String::from))).collect();
            match sent.iter().find_map(|x| x.as_ref().err()) {
                _ if self.signed(q, at) || sent.iter().any(|x| x.is_ok()) => {
                    if !self.sure(q, at) {
                        return not(format!("`{name}` sets it for whoever opens a mail, and someone else can have signed up with that address. {}", ask_who(q, at)));
                    }
                }
                Some(by) => return not(format!("`{by}` does not send the token for it to the address of that account. Send it there, for example with `mail.send(user.email, ...)`.")),
                None => return not(format!("`{name}` sets it without a token from a mail, or a link that this server signed for that address.")),
            }
        }
        self.unproven(Some(n)).map_or(Ok(()), |(_, why)| not(why))
    }
}

/// What to do about an account that someone else can have made, where a query
/// changes it for whoever came back from a mail.
fn ask_who<'p>(q: &'p Query, at: &Place<'p>) -> String {
    if q.filter.is_none() {
        return "They have to choose the password there, because one that was saved before can be from someone else: `password: password.hash(form.password)`.".into();
    }
    let w = at.whose(q).filter(|w| !w.sent.is_empty());
    let by = || equal(q).into_iter().find(|b| b.0 == "email").and_then(|b| at.spell(b.1));
    let (mine, email) = match w.map(|w| w.name).filter(|n| !n.is_empty()) {
        Some(n) => (format!("`if {n}.id != me.id {{ return forbidden() }}`"), format!("{n}.email")),
        None => ("`.id == me.id` in the query".into(), by().unwrap_or("user.email".into())),
    };
    format!("There, only take who is signed in to that account: `access signed_in(me)`, and {mine}. Or ask for its password too: `if not auth.login({email}, form.password) {{ return forbidden() }}`.")
}
/// The password that a query gives an account.
fn password(q: &Query) -> Option<&Expr> {
    q.fields.iter().find(|f| f.0 == "password").map(|f| &f.2)
}
/// Whether that is a new one, and not one that was saved before.
fn new_password<'p>(q: &'p Query, at: &Place<'p>) -> bool {
    let old = |e: &Expr| matches!(&e.k, E::Field(..) | E::Col(_));
    password(q).is_some_and(|e| !old(e) && at.through(e, |_, e| old(e)) != Some(true))
}
/// Whether that is `password.none()`, which nobody can type.
fn never_fits<'p>(e: &'p Expr, at: &Place<'p>) -> bool {
    called(e, "password", "none").is_some() || at.through(e, |_, e| called(e, "password", "none").is_some()) == Some(true)
}
/// Whether nobody has a column any more that is set to this.
fn takes_away(e: &Expr) -> bool {
    matches!(e.k, E::Bool(false) | E::None)
}

/// Whom a condition is true for, one bit for each. Before they confirm their
/// address: someone with another one than it asks for, and someone with that one.
/// Then the same two, once they have confirmed it.
const ALL: u8 = 0b1111;
const RIGHT: u8 = 0b1010;
const CONFIRMED: u8 = 0b1100;
/// All that it can turn out to be, because of whatever else it asks for.
type Ways = u16;
fn each(ways: Ways) -> impl Iterator<Item = u8> {
    (0..16).filter(move |x| ways & 1 << x != 0)
}
fn pairs(a: Ways, b: Ways, f: fn(u8, u8) -> u8) -> Ways {
    each(a).flat_map(|x| each(b).map(move |y| (x, y))).fold(0, |all, (x, y)| all | 1 << f(x, y))
}
/// Whether that asks for an address that nobody has confirmed.
fn trusts(x: u8) -> bool {
    x & 1 != x >> 1 & 1
}
/// Whether everyone who has not confirmed theirs counts as someone with the right
/// one: `if user.confirmed and user.email != settings.owner { return forbidden() }`.
fn forgets(x: u8) -> bool {
    !trusts(x) && x >> 2 & 1 != x >> 3 && x & 1 == x >> 3
}

/// Functions that look at an address that they are given, and which one that is.
type Looks<'p> = HashSet<(&'p str, usize)>;
/// What functions are given, and whether that is the same each time, like
/// `settings.owner`.
type Same<'p> = HashMap<(&'p str, usize), bool>;

impl<'p> Gen<'p> {
    /// Anyone can sign up with an address that is not theirs. So where a program
    /// picks people by address, it has to ask whether that was confirmed.
    pub(super) fn confirmed(&mut self) {
        let p = self.p;
        if !self.by_table.contains_key("User") {
            return;
        }
        let parts = Parts::new(p);
        let same = same_each_time(&parts, &self.ordered);
        let (looks, me) = addressed(&parts, &same);
        // Where that is, which conditions are known there, and whether they are
        // enough depends on what other routes do. Mostly there is none.
        let mut found: Vec<(&'p Expr, Place<'p>)> = vec![];
        let mut look = |e: &'p Expr, at: &Place<'p>| {
            let logic = matches!(e.k, E::Not(_) | E::Bin(Op::And | Op::Or, ..));
            let asks = if logic || mine(e, at, &looks).is_some() { places_in(e, at, &looks) } else { false };
            if asks {
                found.push((e, at.clone()));
            }
            !asks
        };
        for r in &p.routes {
            let mut at = Place::start(&parts, r);
            if let Some(Access::SignedIn(_, _, Some(e))) = &r.access {
                Place { known: vec![], ..at.clone() }.value(e, &mut look);
            }
            at.block(&r.body, &mut look);
        }
        for f in &p.funcs {
            Place::among(&parts, f, &me, &same).block(&f.body, &mut look);
        }
        let picks = self.picks.take().unwrap_or_else(|| Picks::of(&parts));
        let cols = p.tables.iter().find(|t| t.name == "User").map_or(&[][..], |t| &t.cols);
        // A `Bool`, or something that is not there from the start, like a time.
        let says = cols.iter().filter(|c| matches!(c.ty, Ty::Bool | Ty::Opt(_))).map(|c| (c.name.as_str(), picks.confirms(c)));
        let (good, bad): (Vec<_>, Vec<_>) = says.partition(|c| c.1.is_ok());
        let good: Vec<&str> = good.into_iter().map(|c| c.0).collect();
        self.signs_up(&picks, &looks, &good);
        self.comes_back(&picks, &good);
        self.gets_in(&picks);
        self.chosen(&picks);
        if let Some((name, _)) = picks.unproven(None).filter(|_| !found.is_empty()) {
            let name = name.to_string();
            let time = |c: &str| cols.iter().any(|x| x.name == c && x.ty != Ty::Bool);
            let ask = good.iter().filter(|c| picks.column(c).is_some_and(|c| picks.by_mail(c))).min_by_key(|c| time(c));
            for (e, at) in found {
                // Nobody gets there who has not confirmed theirs. A query can ask for that too.
                let here = if let E::Db(_, q) = &e.k { q.filter.iter().flat_map(|e| row(Op::And, e)).collect() } else { vec![] };
                let asked = at.known.iter().copied().chain(here.into_iter().map(|e| (e, true)));
                let known = { asked }.any(|(k, met)| each(depends(k, &at, &looks, &good, 0)).all(|x| x & 3 == if met { 0 } else { 3 }));
                let ways = depends(e, &at, &looks, &good, 0);
                let trusted = each(ways).any(trusts);
                if known || !trusted && !each(ways).any(forgets) {
                    continue;
                }
                let (mut spot, mut nots) = (None, vec![]);
                crate::walk::expr(e, &mut |e| {
                    if let E::Not(x) = &e.k {
                        nots.push(&**x);
                    }
                    spot = spot.or_else(|| mine(e, &at, &looks).map(|who| (e, who)));
                });
                let Some((spot, who)) = spot else { continue };
                let text = one_line(self.src, &p.comments, spot.s);
                // One that the condition names already, and that does not hold what it promises.
                let mut named = vec![];
                at.known.iter().map(|k| k.0).chain([e]).for_each(|e| crate::walk::expr(e, &mut |e| if let E::Field(_, n, _) = &e.k { named.push(n.as_str()) }));
                let broken = bad.iter().find(|(c, _)| named.contains(c)).and_then(|(_, why)| why.as_ref().err());
                let has = |c: &str| if time(c) { format!("{who}.{c}.is_some()") } else { format!("{who}.{c}") };
                let lacks = |c: &str| if time(c) { format!("{who}.{c}.is_none()") } else { format!("not {who}.{c}") };
                // `roles().get(user.email)` is no condition, and neither is a function
                // that does something for the right address.
                let looked_up = match &spot.k {
                    E::Db(..) => true,
                    E::Call(f, _) => match &f.k {
                        E::Field(_, m, _) => m == "get",
                        E::Name(n) => self.by_func.get(n.as_str()).is_some_and(|f| f.ret != Ty::Bool),
                        _ => false,
                    },
                    _ => false,
                };
                let (alone, under) = (std::ptr::eq(spot, e), nots.iter().any(|x| std::ptr::eq(*x, spot)));
                let both = |c: &str| match turned(spot) {
                    _ if looked_up => format!("if {} {{ return forbidden() }}", lacks(c)),
                    true if under => format!("not ({} or {text})", lacks(c)),
                    true if alone => format!("{} or {text}", lacks(c)),
                    true => format!("({} or {text})", lacks(c)),
                    false if under => format!("not ({} and {text})", has(c)),
                    false => format!("{} and {text}", has(c)),
                };
                // In front of a `(`, it could belong to something else: `on == (...)`.
                let plain = trusted && nots.is_empty() && !turned(spot) && !looked_up && !text.starts_with('(');
                let edit = ask.filter(|_| plain).map(|c| ((spot.s.0, spot.s.0), format!("{} and ", has(c))));
                let help = match (ask, broken) {
                    (Some(c), _) if looked_up => format!("Ask for that first: `{}`.", both(c)),
                    (Some(c), _) if !trusted => format!("Ask for both together: `{}`.", both(c)),
                    (Some(c), _) => format!("Ask for that too: `{}`.", both(c)),
                    (_, Some(why)) => why.clone(),
                    _ => format!(
                        "Add `confirmed: Bool = false` to User, and send a link with a token: `auth.token(user.id, \"confirm\", 1440)`. The route that takes it is for who is signed in, `access signed_in(me)`, and sets it: `let user = auth.redeem(form.token, \"confirm\")?  if user.id != me.id {{ return forbidden() }}  db.update(User where .id == user.id set .confirmed = true)`. Then ask for that too: `{}`.",
                        both("confirmed")
                    ),
                };
                let but = if trusted { "nothing here asks whether that was confirmed" } else { "until they confirm that, this takes them for someone with the right one" };
                let d = self.err("OP300", format!("Anyone can say that this address is theirs, in `{name}`, and {but}."), spot.s);
                (d.help, d.edit) = (Some(help), edit);
            }
        }
        self.picks = Some(picks);
    }

    /// Where people fill in themselves what decides what they may do: `.role = form.role`,
    /// where another route is for `user.role == Role.Admin`.
    fn chosen(&mut self, picks: &Picks<'p>) {
        // The columns that decide something, and what goes by each.
        let mut decides: HashMap<&'p str, String> = HashMap::new();
        for r in &self.p.routes {
            let Some(Access::SignedIn(who, _, when)) = &r.access else { continue };
            let (mut asked, names) = (vec![], Meant::new(who, &r.body));
            when.iter().for_each(|e| picks.asks_of(e, &names, &mut asked));
            refusing(&r.body, &mut |e| picks.asks_of(e, &names, &mut asked));
            for c in asked {
                // Someone's age or their points are often what they say themselves.
                if picks.column(c).is_some_and(|c| *bare(&c.ty) != Ty::Int) {
                    decides.entry(c).or_insert_with(|| format!("`{} {}` asks for it", r.method, r.path));
                }
            }
        }
        for (t, r) in self.p.tables.iter().flat_map(|t| t.rules.iter().map(move |r| (t, r))) {
            if let (By::Account(_), Some(e)) = (&r.by, &r.when) {
                let mut asked = vec![];
                compared(e, &|e| if let E::Col(c) = &e.k { Some(c) } else { None }, &mut |c, fixed| asked.push((c, fixed)));
                for (c, _) in asked.into_iter().filter(|(c, fixed)| *fixed || picks.column(c).is_some_and(chooses)) {
                    decides.entry(c).or_insert_with(|| format!("a line in {} goes by it", t.name));
                }
            }
        }
        let (mut once, mut wrong) = (HashSet::new(), vec![]);
        for (name, c, e, said) in picks.own_choices() {
            let (Some(col), Some(why)) = (picks.column(c), decides.get(c).filter(|_| once.insert(e.s))) else { continue };
            let free = match bare(&col.ty) {
                Ty::Enum(t) => {
                    let first = col.default.as_ref().and_then(|d| if let E::Field(_, d, _) = &d.k { Some(d.as_str()) } else { None });
                    let first = first.or_else(|| Some(&self.p.choices(t)?.first()?.name[..])).unwrap_or_default();
                    format!("say which ones: `if not ({said} in [{t}.{first}]) {{ return forbidden() }}`")
                }
                Ty::Text => format!("say which ones: `if not ({said} in [\"reader\", \"writer\"]) {{ return forbidden() }}`"),
                Ty::Int => format!("say up to where: `if {said} > 3 {{ return forbidden() }}`"),
                _ => format!("say so: `{c}: if {said} {{ true }} else {{ false }}`"),
            };
            wrong.push((format!("With `{name}`, people choose their own `.{c}`, and {why}."), e.s, format!("Take it out of there, and let only people set it who were picked, like `access signed_in(me) when me.admin`. If people may choose it themselves, {free}.")));
        }
        for (text, s, help) in wrong {
            self.err("OP300", text, s).help = Some(help);
        }
    }

    /// Where an account gets something because of the address that it signs up
    /// with, or changes to: `admin: form.email == settings.owner`.
    fn signs_up(&mut self, picks: &Picks<'p>, looks: &Looks<'p>, good: &[&str]) {
        for (i, (_, does, at)) in picks.open.iter().chain(&picks.rest).enumerate() {
            let Does::Saves { q, adds } = *does else { continue };
            // Nobody gets into a new account without a password but whoever reads its mail.
            if adds && password(q).is_some_and(|e| never_fits(e, at)) {
                continue;
            }
            let (whose, new) = (at.whose(q), picks.address(q, at));
            let back = whose.as_ref().filter(|w| !w.sent.is_empty());
            // Someone who has only opened a mail. If that went to the address that they
            // had until now, it says nothing about a new one.
            let moves = q.fields.iter().any(|f| f.0 == "email");
            let mailed = back.is_some() && !moves || picks.proven(q, at);
            let came = mailed && !picks.sure(q, at);
            if !came && (new.is_none() || i >= picks.open.len()) {
                continue;
            }
            // Someone who was sent something there, or who has confirmed it before.
            let same = |w: Whom| w.what == What::Row && (new.is_some() && w.known_as == new || whose.as_ref().is_some_and(|x| x.at == w.at));
            let sure = |(at, e, met): (&Place<'p>, &'p Expr, bool)| asks_for(e).is_some_and(|(on, n, there)| there == met && good.contains(&n) && at.surely(on).is_some_and(same));
            if mailed && !came || at.facts().any(sure) {
                continue;
            }
            let is = |e: &'p Expr, at: &Place<'p>, record: bool| back.is_some_and(|w| at.address(e, record, |x| x.at == w.at).is_some()) || new.as_ref().is_some_and(|new| at.holds(new, e, record, 0));
            let asks = |e: &'p Expr, at: &Place<'p>| asks_about(e, &is, at, looks, 0, &mut HashSet::new());
            let mut found: Vec<(Asks<'p>, &'p str)> = q.fields.iter().filter(|f| f.0 != "email").filter_map(|(col, _, e)| Some((asks(e, at)?, col.as_str()))).collect();
            // What not everyone gets, after a condition that asks for the address.
            let special = q.fields.iter().find(|(col, _, e)| picks.column(col).is_some_and(|c| {
                let first = c.default.as_ref().is_some_and(|d| match (&d.k, &e.k) {
                    (E::Bool(a), E::Bool(b)) => a == b,
                    (E::Field(_, a, _), E::Field(_, b, _)) => a == b,
                    _ => false,
                });
                matches!(bare(&c.ty), Ty::Bool | Ty::Enum(_)) && !first && !matches!(e.k, E::Bool(false))
            }));
            if let Some((col, ..)) = special {
                let met = at.facts().filter(|(_, e, met)| *met != turned(e));
                found.extend(met.filter_map(|(at, e, _)| Some((asks(e, at)?, col.as_str()))));
            }
            for ((e, invited), col) in found {
                if came {
                    self.err("OP300", format!("Someone else can have signed up with this address, and then has `.{col}`."), e.s).help = Some(ask_who(q, at));
                    continue;
                }
                let help = if let Some(Err(by)) = picks.theirs(new.clone(), q, at) {
                    format!("`{by}` sends the token for that to another address. Send it to the new one itself, and nobody else can take it.")
                } else if invited {
                    "Look for it by a code from `random.token()` that was sent to that address: `db.one(Invite where .code == form.code)`. Or send a link that this server signs, and check that: `settings.link_key.verify(\"join as {form.email}\", form.sig)`.".into()
                } else {
                    let set = if picks.column(col).is_some_and(|c| c.ty == Ty::Bool) {
                        format!("db.update(User where .id == user.id set .confirmed = true, .{col} = user.email == settings.owner)")
                    } else {
                        format!("if user.email == settings.owner {{ db.update(User where .id == user.id set .{col} = ...) }}")
                    };
                    format!("Set `.{col}` when the address is confirmed, in the route that takes a token which was sent there. That one is for who is signed in, `access signed_in(me)`: `let user = auth.redeem(form.token, \"confirm\")?  if user.id != me.id {{ return forbidden() }}  {set}`.")
                };
                let how = if adds { "sign up with" } else { "change to" };
                self.err("OP300", format!("Anyone can {how} this address, and then has `.{col}`."), e.s).help = Some(help);
            }
        }
    }

    /// Where a token goes to someone else than the person that it is for, and gets
    /// whoever has it into that account.
    fn gets_in(&mut self, picks: &Picks<'p>) {
        let enters = picks.enters.iter().filter_map(|(e, at)| Some((called(e, "auth", "sign_in").and_then(|a| at.about(a.first()?))?, at, None)));
        // Whoever reads the mail for an account can have a new password sent there. So
        // another address is as good as another password.
        let resets = picks.open.iter().chain(&picks.rest).filter_map(|(_, does, at)| {
            let Does::Saves { q, .. } = *does else { return None };
            let address = |c: &str| picks.column(c).is_some_and(|c| *bare(&c.ty) == Ty::Email);
            let moves = q.fields.iter().find(|f| address(&f.0) && password(q).is_none());
            password(q).or(moves.map(|f| &f.2))?;
            Some((at.who_can_be(q)?, at, moves.map(|f| (q, f.1))))
        });
        for (w, at, moves) in enters.chain(resets).filter(|(w, at, _)| !at.has_it(w)) {
            for m in w.sent.iter().flat_map(|what| picks.mails.iter().filter(|m| !m.signed && alike(m.what.parts, what.parts))) {
                let (msg, help) = match (m.goes, moves) {
                    (Goes::Home, _) => continue,
                    // `texts` has said that.
                    (Goes::Away, _) if m.way.is_some() => continue,
                    (_, Some((q, s))) => {
                        self.err("OP300", "Whoever opens a mail gives this account another address here, and gets into it with that.", s).help = Some(ask_who(q, at));
                        break;
                    }
                    (Goes::Away, _) => ("Whoever reads this mail gets into the account that the token in it is for, and this can be the address of someone else.", "Send it to the address of that account, like `user.email` for `auth.token(user.id, ...)`."),
                    (Goes::Unseen, _) => ("Whoever has this token gets into that account, and nothing here shows to whom it goes.", "Write it right into the mail: `mail.send(user.email, \"New password\", <a href=\"/reset?token={auth.token(user.id, ...)}\">Choose one</a>)`."),
                };
                self.err("OP300", msg, m.s).help = Some(help.into());
            }
        }
    }

    /// Where someone gets in with a link from a mail, while someone else can have a
    /// password for the same account.
    fn comes_back(&mut self, picks: &Picks<'p>, good: &[&str]) {
        let cols = self.p.tables.iter().find(|t| t.name == "User").map_or(&[][..], |t| &t.cols);
        let fits = |c: &&Column| c.ty == Ty::Bool || c.ty == super::opt(Ty::Time);
        let col = cols.iter().filter(fits).filter(|c| picks.by_mail(c)).min_by_key(|c| c.ty != Ty::Bool);
        for (e, at) in &picks.enters {
            let Some(w) = called(e, "auth", "sign_in").and_then(|a| at.about(a.first()?)) else { continue };
            let ways: BTreeSet<_> = w.sent.iter().flat_map(|what| picks.ways(what)).flatten().collect();
            if let Some(of) = ways.first() {
                self.texted_in(picks, e, at, &w, of);
                continue;
            }
            // They had it when they confirmed that, or it gets another password here,
            // at least if they have not confirmed it yet.
            let asks = |at: &Place<'p>, e: &'p Expr, met: bool, has: bool| asks_for(e).is_some_and(|(on, n, there)| (there == met) == has && good.contains(&n) && at.surely(on).is_some_and(|x| x.at == w.at));
            let before = at.facts().any(|(at, e, met)| asks(at, e, met, true));
            if !picks.strangers || before || at.has_it(&w) || picks.renewed(&w, at, |at, e, met| asks(at, e, met, false)) {
                continue;
            }
            let who = Some(w.name).filter(|n| !n.is_empty()).unwrap_or("user");
            let (lacks, set, add) = match col.or_else(|| cols.iter().filter(fits).find(|c| c.name == "confirmed")) {
                Some(Column { name: c, ty: Ty::Bool, .. }) => (format!("not {who}.{c}"), format!(".{c} = true"), ""),
                Some(Column { name: c, .. }) => (format!("{who}.{c}.is_none()"), format!(".{c} = time.now()"), ""),
                None => (format!("not {who}.confirmed"), ".confirmed = true".into(), " For that, add `confirmed: Bool = false` to User."),
            };
            self.err("OP300", "Someone else can have signed up with this address, and still gets in with their password.", e.s).help = Some(format!(
                "Take that away when someone comes back from a mail for the first time: `if {lacks} {{ db.update(User where .id == {who}.id set {set}, .password = password.none()) }}`.{add}"
            ));
        }
    }
}

/// A message to someone that a service sends.
pub(super) struct Texted<'p> {
    /// Whom it goes to, and all that is sent.
    pub to: &'p Expr,
    pub sent: &'p Expr,
}
/// Whether that is one: `sms.post("/messages", {"to": user.phone, "text": "..."})`.
pub(super) fn texted<'p>(p: &'p Program, e: &'p Expr) -> Option<Texted<'p>> {
    let E::Call(f, args) = &e.k else { return None };
    let (E::Field(on, m, _), [_, sent, ..]) = (&f.k, &args[..]) else { return None };
    let (E::Name(n), E::Map(all), "post" | "post_form") = (&on.k, &sent.k, &m[..]) else { return None };
    let (field, _) = p.services.iter().find(|s| s.name == *n)?.to.as_ref()?;
    let to = &all.iter().find(|(k, _)| super::literal(k) == Some(field))?.1;
    Some(Texted { to, sent })
}
/// The account and the purpose of a token.
fn token(e: &Expr) -> Option<(&Expr, &[Part])> {
    match called(e, "auth", "token")? {
        [id, Expr { k: E::Str(why), .. }, ..] => Some((id, why)),
        _ => None,
    }
}
/// What a function does with the addresses and numbers of accounts, also in what it calls.
#[derive(Default)]
struct Moves<'p> {
    /// The columns that it changes.
    sets: HashSet<&'p str>,
    /// The parameters that are an account to which it sends a token, and to which column.
    sends: HashSet<(usize, &'p str)>,
}
/// Finds tokens that go to where an account was before a change. They are for the new
/// address, so whoever gets one could confirm the address of someone else.
fn late<'p>(mut at: Place<'p>, body: &'p [Stmt], does: &HashMap<&'p str, Moves<'p>>, wrong: &mut Vec<(Span, &'p str)>) -> Moves<'p> {
    let mut out = Moves::default();
    // Where each column changed, and what was known there.
    type Met = Vec<(Span, bool)>;
    let mut moved: Vec<(usize, &str, Met)> = vec![];
    at.block(body, &mut |e, at| {
        let known = || at.facts().map(|(_, e, met)| (e.s, met)).collect::<Vec<_>>();
        let mut sent = |w: &Whom<'p>, c: &'p str, s: Span| {
            out.sends.extend(w.given.map(|i| (i, c)));
            // One of two ways through an `if` does not come after the other.
            let apart = |there: &[(Span, bool)]| known().iter().any(|(s, met)| there.contains(&(*s, !met)));
            if moved.iter().any(|m| m.1 == c && m.0 > w.read && !apart(&m.2)) {
                wrong.push((s, c));
            }
        };
        let to = match called(e, "mail", "send") {
            Some([to, about, text]) => Some((to, [Some(about), Some(text)])),
            _ => texted(at.all.p, e).map(|t| (t.to, [Some(t.sent), None])),
        };
        if let Some((to, texts)) = to {
            if let Some((w, c)) = at.col(to) {
                let mut own = false;
                texts.into_iter().flatten().for_each(|x| within(x, at, &mut HashSet::new(), 0, &mut |x, inside| {
                    own |= token(x).and_then(|(id, _)| inside.surely(id)).is_some_and(|id| id.at == w.at);
                }));
                if own {
                    sent(&w, c, to.s);
                }
            }
        }
        let mut sets: Vec<&str> = vec![];
        match &e.k {
            E::Db(op, q) if op == "update" && q.table == "User" => sets.extend(q.fields.iter().map(|f| &f.0[..])),
            E::Call(f, args) => {
                if let Some(does) = if let E::Name(n) = &f.k { does.get(&n[..]) } else { None } {
                    for (i, c) in &does.sends {
                        if let Some((x, w)) = args.get(*i).and_then(|x| Some((x, at.surely(x)?))).filter(|(_, w)| w.what == What::Row && w.table == "User") {
                            sent(&w, c, x.s);
                        }
                    }
                    sets.extend(&does.sets);
                }
            }
            _ => {}
        }
        moved.extend(sets.iter().map(|c| (e.s.0, *c, known())));
        out.sets.extend(sets);
        true
    });
    out
}
impl<'p> Gen<'p> {
    /// Refuses tokens that go to where an account was before a change: see `late`.
    pub(super) fn late(&mut self) {
        let p = self.p;
        if !p.routes.iter().flat_map(|r| &r.uses.names).chain(p.funcs.iter().flat_map(|f| &f.uses.names)).any(|u| u.0 == "auth") {
            return;
        }
        let parts = Parts::new(p);
        let none = (HashSet::new(), Same::new());
        let funcs: Vec<_> = p.funcs.iter().filter(|f| parts.acts.contains(&f.name[..])).collect();
        let (mut does, mut wrong) = (HashMap::new(), vec![]);
        for _ in 0..DEEP {
            let size = |all: &HashMap<_, Moves>| all.values().map(|m| m.sets.len() + m.sends.len()).sum::<usize>();
            let next: HashMap<&str, Moves> = funcs.iter().map(|f| (&f.name[..], late(Place::among(&parts, f, &none.0, &none.1), &f.body, &does, &mut vec![]))).collect();
            let done = size(&next) == size(&does);
            does = next;
            if done {
                break;
            }
        }
        for f in &funcs {
            late(Place::among(&parts, f, &none.0, &none.1), &f.body, &does, &mut wrong);
        }
        for r in &p.routes {
            late(Place::start(&parts, r), &r.body, &does, &mut wrong);
        }
        for (s, c) in wrong {
            self.err("OP300", format!("This is the `.{c}` from before the change, and the token in this message is for the new one."), s).help =
                Some("Read the account again after the change, like `let user = db.one(User where .id == me.id)?`, and send it to the one in there.".into());
        }
    }
    /// Finds the messages that a service sends to people, and checks that a token in one only
    /// goes to whom it is for. Before the queries for tokens are made, which have to know to
    /// which columns those go.
    pub(super) fn texts(&mut self) {
        let p = self.p;
        if p.services.iter().all(|s| s.to.is_none()) {
            return;
        }
        let parts = Parts::new(p);
        let bodies = p.routes.iter().map(|r| (Place::start(&parts, r), &r.body));
        let none = (HashSet::new(), Same::new());
        let funcs = p.funcs.iter().map(|f| (Place::among(&parts, f, &none.0, &none.1), &f.body));
        let mut ways: Vec<(&[Part], Option<&str>, Span)> = vec![];
        let mut wrong: Vec<(Span, String, &str)> = vec![];
        for (mut at, body) in bodies.chain(funcs) {
            at.block(body, &mut |e, at| {
                if let Some([_, about, text]) = called(e, "mail", "send") {
                    [about, text].iter().for_each(|x| within(x, at, &mut HashSet::new(), 0, &mut |x, _| ways.extend(token(x).map(|(_, why)| (why, None, x.s)))));
                }
                let Some(Texted { to, sent }) = texted(p, e) else { return true };
                let col = at.col(to);
                within(sent, at, &mut HashSet::new(), 0, &mut |x, inside| {
                    let Some((id, why)) = token(x) else { return };
                    self.texted.insert(e.s);
                    match &col {
                        Some((w, c)) if inside.surely(id).is_some_and(|id| id.at == w.at) => {
                            ways.push((why, Some(c), x.s));
                            self.receivers.push((why, c));
                        }
                        _ => wrong.push((to.s, "Whoever gets this message gets into the account that the token in it is for, and nothing shows that this is theirs.".into(), "Send it to a column of that account, written in place, like `user.phone` for `auth.token(user.id, ...)`. In a function, take the `User`, and not only the number. To confirm a new number, save it first, with `.phone_confirmed = false`.")),
                    }
                });
                true
            });
        }
        for (i, (why, way, s)) in ways.iter().enumerate() {
            if way.is_some() && ways.iter().enumerate().any(|(j, o)| i != j && o.1 != *way && alike(o.0, why)) {
                wrong.push((*s, "Tokens for the same thing go out in more than one way, so nobody knows what someone who comes back with one has shown.".into(), "Say something else in each of them, like `\"confirm by text\"` and `\"confirm by mail\"`."));
            }
        }
        for (s, msg, help) in wrong {
            self.err("OP300", msg, s).help = Some(help.into());
        }
    }
    /// Where someone gets in with a token from such a message. Whoever has a number has not
    /// shown that the account with it is theirs: anyone can fill in that number.
    fn texted_in(&mut self, picks: &Picks<'p>, e: &'p Expr, at: &Place<'p>, w: &Whom<'p>, of: &str) {
        let good = |n: &str| picks.column(n).is_some_and(|c| picks.shows(c, of));
        let asked = at.facts().any(|(at, e, met)| asks_for(e).is_some_and(|(on, n, there)| there == met && good(n) && at.surely(on).is_some_and(|x| x.at == w.at)));
        if asked || at.has_it(w) || picks.renewed(w, at, |_, _, _| false) {
            return;
        }
        let who = Some(w.name).filter(|n| !n.is_empty()).unwrap_or("user");
        self.err("OP300", format!("Anyone can fill in this `.{of}` for an account of their own, and nothing here asks whether whoever has it has confirmed that."), e.s).help = Some(format!(
            "Add `{of}_confirmed: Bool = false` to User. Set it in a route for who is signed in, `access signed_in(me)`, that takes a token which was sent to `.{of}`, and set it to `false` wherever `.{of}` changes. Then ask for it here: `if not {who}.{of}_confirmed {{ return forbidden() }}`."
        ));
    }
}

/// A condition on an address, and whether that has to be the one of an invitation.
type Asks<'p> = (&'p Expr, bool);
/// Runs `f` on all that is in `e`, also under another name. `seen` is where it was.
fn within<'p>(e: &'p Expr, at: &Place<'p>, seen: &mut HashSet<*const Expr>, deep: u8, f: &mut dyn FnMut(&'p Expr, &Place<'p>)) {
    crate::walk::expr(e, &mut |e| {
        f(e, at);
        if matches!(e.k, E::Name(_)) && deep < DEEP {
            let mut into = |at: &Place<'p>, e: &'p Expr| if seen.insert(e) { within(e, at, seen, deep + 1, f) };
            at.through(e, &mut into);
            at.was(e).iter().for_each(|(e, at)| into(at, e));
        }
    });
}
/// Whether something is the address that this is about, or with `true` also a record
/// with that in it.
type IsIt<'a, 'p> = &'a dyn Fn(&'p Expr, &Place<'p>, bool) -> bool;
/// Where a value, or what it was made from, asks for the address that `is` knows.
/// `seen` are the names that this has followed.
fn asks_about<'p>(e: &'p Expr, is: IsIt<'_, 'p>, at: &Place<'p>, looks: &Looks<'p>, deep: u8, seen: &mut HashSet<*const Expr>) -> Option<Asks<'p>> {
    let mut found = None;
    at.clone().value(e, &mut |e, at| {
        if found.is_none() && by_address(e, is, at, looks).is_some() {
            let mut invited = false;
            at.clone().value(e, &mut |e, at| {
                invited |= at.address(e, true, |w| w.table != "User" && w.given.is_none()).is_some();
                true
            });
            found = Some((e, invited));
        }
        if let (None, E::Name(n), true) = (found, &e.k, deep < DEEP) {
            if seen.insert(e) {
                let mut why = at.name(n).into_iter().flat_map(|i| i.was.iter().chain(&i.why));
                found = at.through(e, |at, e| asks_about(e, is, at, looks, deep + 1, seen)).flatten().or_else(|| why.find_map(|(e, at)| asks_about(e, is, at, looks, deep + 1, seen)));
            }
        }
        found.is_none()
    });
    found
}

/// Columns that a program only ever fills with `random.token()`, so that whoever
/// has one was given it, and columns that it fills with something else.
fn codes<'p>(parts: &Rc<Parts<'p>>) -> (Cols<'p>, Cols<'p>) {
    let (mut random, mut other) = (HashSet::new(), HashSet::new());
    let mut look = |e: &'p Expr, at: &Place<'p>| {
        if let E::Db(op, q) = &e.k {
            // With `none` there is no code any more, and that opens nothing.
            for (col, _, e) in q.fields.iter().filter(|f| (op == "insert" || op == "update") && !matches!(f.2.k, E::None)) {
                let is = called(e, "random", "token").or_else(|| at.through(e, |_, e| called(e, "random", "token")).flatten()).is_some();
                if is { &mut random } else { &mut other }.insert((q.table.as_str(), col.as_str()));
            }
        }
        true
    };
    parts.p.routes.iter().for_each(|r| Place::start(parts, r).block(&r.body, &mut look));
    parts.p.funcs.iter().for_each(|f| Place::among(parts, f, &HashSet::new(), &HashMap::new()).block(&f.body, &mut look));
    let ours = |c: &(&'p str, &'p str)| !parts.tables.get(c.0).is_some_and(|t| t.theirs);
    random.retain(|c| ours(c) && !other.contains(c));
    (random, other)
}
/// Looks at all that functions are given. Those who call one come before it.
fn same_each_time<'p>(parts: &Rc<Parts<'p>>, ordered: &[&'p Func]) -> Same<'p> {
    fn given<'p>(e: &'p Expr, at: &Place<'p>, same: &mut Same<'p>) -> bool {
        if let E::Call(f, args) = &e.k {
            if let Some((name, _)) = if let E::Name(n) = &f.k { at.all.funcs.get_key_value(n.as_str()) } else { None } {
                args.iter().enumerate().for_each(|(i, a)| *same.entry((*name, i)).or_insert(true) &= at.is_fixed(a));
            }
        }
        true
    }
    let mut same = Same::new();
    for r in &parts.p.routes {
        let mut at = Place::start(parts, r);
        if let Some(Access::SignedIn(_, _, Some(e))) = &r.access {
            at.value(e, &mut |e, at| given(e, at, &mut same));
        }
        at.block(&r.body, &mut |e, at| given(e, at, &mut same));
    }
    for f in ordered.iter().rev() {
        let mut at = Place::among(parts, f, &HashSet::new(), &same);
        at.block(&f.body, &mut |e, at| given(e, at, &mut same));
    }
    same
}

/// Which functions compare an address that they are given with a fixed one, and
/// which get whoever makes the request as a row of `User`.
fn addressed<'p>(parts: &Rc<Parts<'p>>, same: &Same<'p>) -> (Looks<'p>, HashSet<(&'p str, usize)>) {
    let (mut looks, mut me): (Looks, HashSet<(&'p str, usize)>) = Default::default();
    let user = |f: &'p Func, i: usize| matches!(f.params.get(i).map(|p| bare(&p.2)), Some(Ty::Row(t)) if t == "User");
    // One can hand it on to another. That is no longer than a few times.
    for _ in 0..20 {
        let before = looks.len() + me.len();
        let bodies = parts.p.routes.iter().map(|r| (None, Place::start(parts, r), &r.body[..], r.access.as_ref()));
        let funcs = parts.p.funcs.iter().map(|f| (Some(f), Place::among(parts, f, &me, same), &f.body[..], None)).collect::<Vec<_>>();
        for (f, mut at, body, access) in bodies.chain(funcs) {
            let mut look = |e: &'p Expr, at: &Place<'p>| {
                if let E::Call(c, args) = &e.k {
                    let called = if let E::Name(n) = &c.k { parts.funcs.get(n.as_str()) } else { None };
                    if let Some(c) = called {
                        me.extend(args.iter().enumerate().filter(|(i, a)| user(c, *i) && at.about(a).is_some_and(|w| w.me && w.what == What::Row)).map(|(i, _)| (c.name.as_str(), i)));
                    }
                }
                if let Some(f) = f {
                    let given = |e: &'p Expr, at: &Place<'p>, record: bool| at.address(e, record, |w| w.given.is_some() && !w.me && (w.table == "User" || w.what == What::Record));
                    if let Some(i) = by_address(e, &|e, at, record| given(e, at, record).is_some(), at, &looks).and_then(|(e, record)| given(e, at, record)?.given).filter(|i| !user(f, *i)) {
                        looks.insert((&f.name, i));
                    }
                }
                true
            };
            if let Some(Access::SignedIn(_, _, Some(e))) = access {
                at.value(e, &mut look);
            }
            at.block(body, &mut look);
        }
        if looks.len() + me.len() == before {
            break;
        }
    }
    (looks, me)
}

/// What a comparison with a fixed address is about, if `e` is one: `user.email`
/// in `user.email == settings.owner`, `user.email.ends_with("@example.com")`, or
/// `is_staff(user.email)`. An address in a row of another table counts too, like
/// the one of an invitation, but not if that was found by a code that they had. Also
/// says whether that is a record with an address in it, which a function was given.
fn by_address<'p>(e: &'p Expr, address: IsIt<'_, 'p>, at: &Place<'p>, looks: &Looks<'p>) -> Option<(&'p Expr, bool)> {
    let within = |e: &'p Expr| {
        let mut found = None;
        crate::walk::expr_if(e, &mut |e| {
            if found.is_none() && address(e, at, false) {
                found = Some((e, false));
            }
            // A person found by their own address is the same person.
            found.is_none() && !matches!(&e.k, E::Db(_, q) if q.table == "User")
        });
        found
    };
    let fixed = |e: &'p Expr| at.is_fixed(e) && literal(e) != Some("");
    // One of them, a list of them, or a lookup table that goes by them.
    let sets = |e: &'p Expr| fixed(e) || at.address(e, false, |w| w.table != "User" && !w.by_code).is_some();
    match &e.k {
        E::Bin(Op::Eq | Op::Ne, a, b) => match (&a.k, &b.k) {
            // `is_staff(user.email) == false`
            (_, E::Bool(_)) => by_address(a, address, at, looks),
            (E::Bool(_), _) => by_address(b, address, at, looks),
            _ => if sets(b) { within(a) } else if sets(a) { within(b) } else { None },
        },
        // `db.count(Invite where .email == user.email)`
        E::Db(_, q) if q.table != "User" => q.filter.as_ref().and_then(within),
        E::Bin(Op::In, a, b) => if sets(b) { within(a) } else { None },
        E::Bin(Op::Contains, a, b) => if sets(b) { within(a) } else if sets(a) { within(b) } else { None },
        // `any(user.email == a for a in settings.admins)`
        E::Holds(_, c) => {
            let (mut at, mut found) = (at.clone(), None);
            at.turn(&c.turns, &mut |_, _| false, &mut |at, _| {
                c.turns.iter().map(|l| &l.over).chain(&c.cond).chain([&c.value]).for_each(|e| crate::walk::expr_if(e, &mut |e| {
                    found = found.or_else(|| by_address(e, address, at, looks));
                    // One in there has gone through all that is in it.
                    found.is_none() && !matches!(e.k, E::Holds(..))
                }));
            });
            found
        }
        E::Call(f, args) => match &f.k {
            E::Field(on, m, _) => match (m.as_str(), &on.k) {
                ("ends_with" | "starts_with" | "matches", _) if args.first().is_some_and(fixed) => within(on),
                // `roles().get(user.email)`, `staff().has_any([user.email])`
                ("get" | "has_any" | "has_all", _) if sets(on) => args.iter().find_map(within),
                // `user.email.find("@example[.]com$").is_some()`
                ("is_some" | "is_none", E::Call(f, args)) => match &f.k {
                    E::Field(on, m, _) if m == "find" && args.first().is_some_and(fixed) => within(on),
                    _ => by_address(on, address, at, looks),
                },
                _ => None,
            },
            E::Name(f) => args.iter().enumerate().filter(|(i, _)| looks.contains(&(f.as_str(), *i))).find_map(|(_, a)| within(a).or_else(|| address(a, at, true).then_some((a, true)))),
            _ => None,
        },
        _ => None,
    }
}
/// Whether such a condition is true for everyone else: `!=`, or `== none`.
fn turned(e: &Expr) -> bool {
    match &e.k {
        E::Bin(op @ (Op::Eq | Op::Ne), a, b) => {
            // `db.count(Invite where .email == user.email) == 0`
            let nothing = |e: &Expr| takes_away(e) || matches!(e.k, E::Int(0));
            (*op == Op::Ne) != (nothing(a) || nothing(b))
        }
        E::Call(f, _) => matches!(&f.k, E::Field(_, m, _) if m == "is_none"),
        E::Holds(_, c) => turned(&c.value),
        _ => false,
    }
}
/// The name of the person whose address `e` compares with a fixed one.
fn mine<'p>(e: &'p Expr, at: &Place<'p>, looks: &Looks<'p>) -> Option<&'p str> {
    let who = |e: &'p Expr, at: &Place<'p>, record: bool| at.address(e, record, |w| w.me && w.table == "User");
    by_address(e, &|e, at, record| who(e, at, record).is_some(), at, looks).and_then(|(e, record)| who(e, at, record)).map(|w| w.name)
}
/// Whether there is one of those between all that `and`, `or` and `not` put together.
fn places_in<'p>(e: &'p Expr, at: &Place<'p>, looks: &Looks<'p>) -> bool {
    match &e.k {
        E::Not(x) => places_in(x, at, looks),
        E::Bin(Op::And | Op::Or, a, b) => places_in(a, at, looks) || places_in(b, at, looks),
        _ => mine(e, at, looks).is_some(),
    }
}
/// Whom a condition can be true for. `good` are the columns that say that an
/// address was confirmed.
fn depends<'p>(e: &'p Expr, at: &Place<'p>, looks: &Looks<'p>, good: &[&str], deep: u8) -> Ways {
    let part = |e: &'p Expr| depends(e, at, looks, good, deep);
    if let Some((on, n, there)) = asks_for(e) {
        if good.contains(&n) && at.surely(on).is_some_and(|w| w.me && w.what == What::Row) {
            return 1 << if there { CONFIRMED } else { ALL ^ CONFIRMED };
        }
    }
    match &e.k {
        E::Bool(b) => 1 << if *b { ALL } else { 0 },
        E::Not(x) => pairs(part(x), 1, |x, _| x ^ ALL),
        E::Bin(Op::And, a, b) => pairs(part(a), part(b), |x, y| x & y),
        E::Bin(Op::Or, a, b) => pairs(part(a), part(b), |x, y| x | y),
        _ => {
            let nothing = 1 | 1 << ALL;
            let inside = if deep < DEEP { at.through(e, |at, e| depends(e, at, looks, good, deep + 1)) } else { None };
            // A function can look at an address and give something that this does not follow.
            inside.filter(|x| *x != nothing).unwrap_or_else(|| match mine(e, at, looks) {
                Some(_) => 1 << if turned(e) { ALL ^ RIGHT } else { RIGHT },
                None => nothing,
            })
        }
    }
}
