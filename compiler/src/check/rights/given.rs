//! What a route asks for, and who can give that to someone without having it.
//!
//! A line in a list like `Member`, or in `User`, can let some people change a `.role`. What
//! that role is good for, a route can say too: `if member.role != Role.Owner { return
//! forbidden() }`. `climbs` compares the lines with each other. This compares them with what
//! routes and functions ask, and `explain` says it next to the route: the route that changes
//! the role can still refuse some of them, and nothing here knows that.

use super::climbs::{whom, Atom, Test};
use super::*;
use crate::walk::{expr_if, row};

/// How many functions deep a condition is followed.
const DEEP: usize = 4;
#[cfg(test)]
thread_local! {
    /// How often a function was looked at, for a test.
    pub(crate) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Something that has to be true, or not, of a row in one of these tables.
struct Asks<'p> {
    table: &'p Table,
    e: &'p Expr,
    is: bool,
    /// The columns of that row that it goes by.
    cols: Vec<&'p str>,
    /// In which function that is, if it is not in the route itself.
    within: Option<&'p str>,
}
/// What the names in a body stand for.
#[derive(Clone, Default)]
struct Names<'p> {
    /// Rows, with their table.
    rows: HashMap<&'p str, &'p str>,
    /// Conditions that have a name: `let own = member.role == Role.Owner`.
    tests: HashMap<&'p str, &'p Expr>,
    /// The table of a query, whose columns have no name before them there.
    table: Option<&'p str>,
    within: Option<&'p str>,
}

/// The way around in which a condition names what it is about: `role != Role.Owner` is about
/// owners. For where nothing shows which of the two gives more.
fn named(e: &Expr) -> bool {
    match &e.k {
        E::Not(x) => !named(x),
        E::Bin(Op::Ne, ..) => false,
        E::Bin(Op::And | Op::Or, a, _) => named(a),
        _ => true,
    }
}
fn is_test(e: &Expr) -> bool {
    matches!(&e.k, E::Not(_) | E::Bin(Op::And | Op::Or | Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::In, ..))
}

impl<'p> Gen<'p> {
    /// For each route, what it asks for that some people can give who do not have it.
    pub(in crate::check) fn who_gives(&self) -> Vec<Vec<String>> {
        // The tables that give people rights, with the columns that say who that is.
        let mut lists: Vec<(&'p Table, Vec<&'p str>)> = vec![];
        for l in self.rights.values().flat_map(|r| &r.lines) {
            let (t, person) = match &l.via {
                Via::Listed { table, person, .. } => (*table, *person),
                Via::Account(..) => match self.table("User") {
                    Some(t) => (t, "id"),
                    None => continue,
                },
                _ => continue,
            };
            match lists.iter_mut().find(|x| x.0.name == t.name) {
                Some(x) if x.1.contains(&person) => {}
                Some(x) => x.1.push(person),
                None => lists.push((t, vec![person])),
            }
        }
        // Without a line that changes something there, nobody gives anything.
        lists.retain(|(t, _)| self.rights.get(t.name.as_str()).is_some_and(|r| r.lines.iter().any(|l| l.rule.may.iter().any(|m| matches!(m, May::Add | May::Change)))));
        lists.sort_by_key(|x| x.0.s);
        // Many routes ask the same, in a function that they share.
        let mut known: HashMap<_, Option<(String, String)>> = HashMap::new();
        let mut out = vec![];
        for r in &self.p.routes {
            let mut all: Vec<String> = vec![];
            if !lists.is_empty() {
                let mut look = Look { g: self, lists: &lists, found: vec![], followed: HashSet::new(), went: HashMap::new(), kept: vec![], used: HashSet::new() };
                look.route(r);
                // What one line gives is said once, with all that this asks for.
                let mut told: Vec<(String, Vec<String>)> = vec![];
                for a in &look.found {
                    let giver = known.entry((a.e.s, a.is, a.table.name.as_str(), a.cols.clone(), a.within)).or_insert_with(|| self.giver(a, &lists));
                    let Some((asks, line)) = giver.clone() else { continue };
                    match told.iter_mut().find(|t| t.0 == line) {
                        Some(t) if t.1.contains(&asks) => {}
                        Some(t) => t.1.push(asks),
                        None => told.push((line, vec![asks])),
                    }
                }
                all.extend(told.into_iter().map(|(line, asks)| format!("goes by {}, and with {line}, people can give that who may not have it themselves", asks.join(" and "))));
            }
            out.push(all);
        }
        out
    }
    /// What this asks, and the line that lets people give it who do not have it, if there is one.
    fn giver(&self, a: &Asks<'p>, lists: &[(&'p Table, Vec<&'p str>)]) -> Option<(String, String)> {
        let (t, persons) = lists.iter().find(|x| x.0.name == a.table.name)?;
        let rights = self.rights.get(t.name.as_str())?;
        let src = self.src;
        let text = |e: &Expr| one_line(src, &self.p.comments, e.s);
        let test = |e, is, after| Test { e, is, after, about: None };
        // Whether it compares the columns with something that is known here.
        let mut plain = false;
        self.may_be(t, a.e, &mut |atom, _| plain |= matches!(atom, Atom::Col(c, ..) if a.cols.contains(&c)));
        let line = rights.lines.iter().find(|l| {
            // What those people have themselves, and what the line says about the row.
            let (have, about) = match &l.via {
                Via::Account(e, _) if t.name == "User" => (Some(*e), None),
                // Whoever has such an account was picked for that.
                Via::Account(..) => return false,
                Via::Listed { table, person, .. } if table.name == t.name && persons.contains(person) => (l.when(), None),
                Via::Listed { .. } => (None, None),
                _ => (None, l.when()),
            };
            let have: Vec<_> = have.map(|e| test(e, true, false)).into_iter().collect();
            let about: Vec<_> = about.map(|e| test(e, true, false)).into_iter().collect();
            let lacks = match plain {
                true => self.can_be(t, &[], &[&have[..], &[test(a.e, !a.is, false)]].concat(), true),
                // `rank(member.role) > 2` can be anything. Who can only have one role has the
                // one that the program thought of.
                false => !have.iter().any(|h| row(Op::And, h.e).into_iter().any(|e| self.pins(t, e, &a.cols))),
            };
            let sets: Vec<&str> = l.rule.cols.iter().map(|c| c.0.as_str()).collect();
            lacks && l.rule.may.iter().any(|m| match m {
                May::Add => self.can_be(t, &[], &[&about[..], &[test(a.e, a.is, false)]].concat(), true),
                May::Change => sets.iter().any(|c| a.cols.contains(c)) && self.can_be(t, &sets, &[&about[..], &[test(a.e, !a.is, false), test(a.e, a.is, true)]].concat(), true),
                _ => false,
            })
        })?;
        let asks = match &a.e.k {
            E::Match(of, _) => text(of),
            _ => text(a.e),
        };
        let within = a.within.map_or(String::new(), |f| format!(" in `{f}`"));
        Some((format!("`{asks}`{within}"), format!("`{}` in {}", self.shown(line.rule), t.name)))
    }
    /// Whether a part of a condition says exactly what one of these columns is.
    fn pins(&self, t: &'p Table, e: &'p Expr, cols: &[&str]) -> bool {
        matches!(self.atom(t, e), Atom::Col(c, Op::Eq, _) if cols.contains(&c))
    }
    /// A line, with only what it says about adding and changing.
    fn shown(&self, r: &Rule) -> String {
        let may: Vec<String> = r.may.iter().filter_map(|m| match m {
            May::Add => Some("add".into()),
            May::Change => Some(format!("change {}", r.cols.iter().map(|c| format!(".{}", c.0)).collect::<Vec<_>>().join(", "))),
            _ => None,
        }).collect();
        let by = match &r.by {
            By::Account(_) => "User".into(),
            _ => whom(r),
        };
        let when = r.when.as_ref().map_or(String::new(), |e| format!(" where {}", one_line(self.src, &self.p.comments, e.s)));
        format!("{} by {by}{when}", may.join(", "))
    }
}

/// Goes through a route, and the functions that it calls, for what they ask.
struct Look<'a, 'p> {
    g: &'a Gen<'p>,
    lists: &'a [(&'p Table, Vec<&'p str>)],
    found: Vec<Asks<'p>>,
    /// The functions whose result was part of a condition already.
    followed: HashSet<&'p str>,
    /// How deep it was where a function was followed for the same answer before. Looking at it
    /// again finds nothing new, unless this time there is more room to go on from there. Without
    /// this, functions that call many others would be looked at once for each way to them.
    went: HashMap<(&'p str, Option<bool>), usize>,
    /// Conditions with a name, with what the names in them stand for there. Those that no
    /// other condition used are looked at in the end.
    kept: Vec<(&'p Expr, Names<'p>)>,
    used: HashSet<Span>,
}
impl<'p> Look<'_, 'p> {
    fn route(&mut self, r: &'p Route) {
        let mut at = Names::default();
        match &r.access {
            Some(Access::SignedIn(who, _, when)) => {
                at.rows.insert(who, "User");
                if let Some(e) = when {
                    self.asks(e, true, &at, 0);
                }
            }
            Some(Access::Public(Some((who, _)))) => _ = at.rows.insert(who, "User"),
            _ => {}
        }
        self.body(&r.body, &mut at);
        let (mut seen, mut next) = (HashSet::new(), vec![&r.body]);
        let mut funcs: Vec<&'p Func> = vec![];
        while let Some(body) = next.pop() {
            for s in body {
                crate::walk::stmt(s, &mut |e| for (n, _) in crate::walk::names(e) {
                    if let Some(f) = self.g.p.funcs.iter().find(|f| f.name == n).filter(|f| seen.insert(&f.name[..])) {
                        funcs.push(f);
                        next.push(&f.body);
                    }
                });
            }
        }
        for f in &funcs {
            self.body(&f.body, &mut Self::inside(f));
        }
        for (e, at) in std::mem::take(&mut self.kept) {
            if !self.used.contains(&e.s) {
                self.value(e, &at);
            }
        }
        // `page(is_owner(member))`: nothing shows what that does with it.
        for f in funcs.into_iter().filter(|f| f.ret == Ty::Bool) {
            if !self.followed.contains(&f.name[..]) {
                self.returns(f, None, 0);
            }
        }
    }
    fn inside(f: &'p Func) -> Names<'p> {
        let rows = f.params.iter().filter_map(|(n, _, ty)| match bare(ty) {
            Ty::SignedIn => Some((&n[..], "User")),
            Ty::Row(t) => Some((&n[..], &t[..])),
            _ => None,
        });
        Names { rows: rows.collect(), within: Some(&f.name), ..Names::default() }
    }
    /// What a function gives back, where that has to be true, or not.
    fn returns(&mut self, f: &'p Func, is: Option<bool>, deep: usize) {
        self.followed.insert(&f.name);
        if self.went.get(&(&f.name[..], is)).is_some_and(|d| *d <= deep) {
            return;
        }
        self.went.insert((&f.name, is), deep);
        #[cfg(test)]
        LOOKED.set(LOOKED.get() + 1);
        fn all<'p>(body: &'p [Stmt], at: &mut Names<'p>, out: &mut Vec<&'p Expr>) {
            for s in body {
                match s {
                    Stmt::Return(_, Some(e)) => out.push(e),
                    Stmt::Let { name, e, .. } if is_test(e) => _ = at.tests.insert(name, e),
                    Stmt::If(ways, no) => ways.iter().map(|w| &w.1).chain([no]).for_each(|b| all(b, at, out)),
                    Stmt::For(_, body) => all(body, at, out),
                    _ => {}
                }
            }
        }
        let (mut at, mut out) = (Self::inside(f), vec![]);
        all(&f.body, &mut at, &mut out);
        out.into_iter().for_each(|e| self.asks(e, is.unwrap_or_else(|| named(e)), &at, deep + 1));
    }
    /// The table that this is a row of, if that shows.
    fn row_of(&self, e: &'p Expr, at: &Names<'p>) -> Option<&'p str> {
        match &e.k {
            E::Name(n) => at.rows.get(n.as_str()).copied(),
            E::Try(e) | E::Bin(Op::Else, e, _) => self.row_of(e, at),
            E::Db(op, q) if q.into.is_none() && matches!(op.as_str(), "one" | "all" | "insert") => Some(&q.table),
            E::Call(f, _) => match &f.k {
                E::Name(n) => self.g.p.funcs.iter().find(|f| f.name == *n).and_then(|f| match bare(&f.ret) {
                    Ty::Row(t) => Some(&t[..]),
                    Ty::List(t) => if let Ty::Row(t) = bare(t) { Some(&t[..]) } else { None },
                    _ => None,
                }),
                _ => None,
            },
            _ => None,
        }
    }
    fn body(&mut self, body: &'p [Stmt], at: &mut Names<'p>) {
        for (i, s) in body.iter().enumerate() {
            match s {
                Stmt::Let { name, e, .. } | Stmt::Set(name, _, e) => {
                    if is_test(e) {
                        self.kept.push((e, at.clone()));
                    } else {
                        self.value(e, at);
                    }
                    match self.row_of(e, at) {
                        Some(t) => _ = at.rows.insert(name, t),
                        None => _ = at.rows.remove(&name[..]),
                    }
                    if is_test(e) {
                        at.tests.insert(name, e);
                    }
                }
                Stmt::Ex(e) | Stmt::Return(_, Some(e)) => {
                    // What a function gives back is asked where that is used.
                    if !(at.within.is_some() && is_test(e)) {
                        self.value(e, at);
                    }
                }
                Stmt::If(ways, no) => {
                    for (c, yes) in ways {
                        let mut inner = at.clone();
                        match c {
                            Cond::If(e) => {
                                // Only where someone is sent away, it shows which of the two
                                // gives more.
                                let gives = match () {
                                    _ if picked::away(yes) => false,
                                    _ if picked::away(no) || picked::away(&body[i + 1..]) => true,
                                    _ => named(e),
                                };
                                self.asks(e, gives, at, 0);
                            }
                            Cond::Let(n, _, e) => {
                                self.value(e, at);
                                match self.row_of(e, at) {
                                    Some(t) => _ = inner.rows.insert(n, t),
                                    None => _ = inner.rows.remove(&n[..]),
                                }
                            }
                        }
                        self.body(yes, &mut inner);
                    }
                    self.body(no, &mut at.clone());
                }
                Stmt::For(l, body) => {
                    self.value(&l.over, at);
                    let mut inner = at.clone();
                    if let ([(n, _)], Some(t)) = (&l.names[..], self.row_of(&l.over, at)) {
                        inner.rows.insert(n, t);
                    }
                    self.body(body, &mut inner);
                }
                Stmt::Return(_, None) | Stmt::Rows(..) => {}
            }
        }
    }
    /// The conditions somewhere in a value.
    fn value(&mut self, e: &'p Expr, at: &Names<'p>) {
        let mut tests: Vec<&'p Expr> = vec![];
        let mut finds: Vec<(&'p str, &'p Expr)> = vec![];
        expr_if(e, &mut |e| match &e.k {
            _ if is_test(e) => {
                tests.push(e);
                false
            }
            E::Match(..) => {
                tests.push(e);
                true
            }
            E::If(ways, _) => {
                tests.extend(ways.iter().filter_map(|w| if let Cond::If(e) = &w.0 { Some(e) } else { None }));
                true
            }
            E::Db(_, q) => {
                finds.extend(q.filter.iter().map(|f| (&q.table[..], f)));
                true
            }
            _ => true,
        });
        // `{if member.is_admin { ... }}` in a page is no comparison.
        crate::walk::expr(e, &mut |e| if let E::Html(all) = &e.k { shown_if(all, &mut |e| tests.push(e)) });
        for e in tests {
            self.asks(e, named(e), at, 0);
        }
        self.finds(finds, at, 0);
    }
    /// What queries look for, in the rows that say who someone is.
    fn finds(&mut self, all: Vec<(&'p str, &'p Expr)>, at: &Names<'p>, deep: usize) {
        for (t, filter) in all {
            // Which row of theirs that is, and not a list of all who have some role.
            let Some((_, persons)) = self.lists.iter().find(|x| x.0.name == t) else { continue };
            let mut own = false;
            crate::walk::expr(filter, &mut |e| own |= matches!(&e.k, E::Col(c) if persons.contains(&c.as_str())));
            if own {
                self.asks(filter, true, &Names { table: Some(t), ..at.clone() }, deep);
            }
        }
    }
    /// What has to be true of a row where this is true, or where it is not.
    fn asks(&mut self, e: &'p Expr, is: bool, at: &Names<'p>, deep: usize) {
        match &e.k {
            E::Not(x) => return self.asks(x, !is, at, deep),
            E::Bin(op @ (Op::And | Op::Or), a, b) if (*op == Op::And) == is => {
                self.asks(a, is, at, deep);
                return self.asks(b, is, at, deep);
            }
            E::Name(n) => {
                if let Some(e) = at.tests.get(n.as_str()).filter(|_| deep < DEEP) {
                    self.used.insert(e.s);
                    self.asks(e, is, at, deep + 1);
                }
                return;
            }
            _ => {}
        }
        // Each side of an `or` can call something. That is looked at by itself.
        let mut calls: Vec<&'p Func> = vec![];
        let funcs = &self.g.p.funcs;
        crate::walk::expr(e, &mut |e| if let E::Call(f, _) = &e.k {
            if let E::Name(n) = &f.k {
                calls.extend(funcs.iter().find(|f| f.name == *n && f.ret == Ty::Bool));
            }
        });
        for f in calls.into_iter().filter(|_| deep < DEEP) {
            self.returns(f, Some(is), deep);
        }
        // `db.count(Member where ...) > 0` asks for what the query looks for.
        let mut finds = vec![];
        crate::walk::expr(e, &mut |e| if let E::Db(_, q) = &e.k { finds.extend(q.filter.iter().map(|f| (&q.table[..], f))) });
        self.finds(finds, at, deep);
        let of = if let E::Match(of, _) = &e.k { of } else { e };
        for (t, persons) in self.lists {
            let mut cols: Vec<&'p str> = vec![];
            expr_if(of, &mut |x| {
                let c = match &x.k {
                    E::Db(..) => return false,
                    E::Col(c) if at.table == Some(&t.name[..]) => c,
                    E::Field(on, c, _) => match &on.k {
                        // A name that nothing is known about can be a row of this table.
                        E::Name(n) if self.g.p.choices(n).is_none() && !["settings", "form", "query", "body"].contains(&n.as_str()) && at.rows.get(n.as_str()).is_none_or(|x| *x == t.name) => c,
                        _ => return true,
                    },
                    _ => return true,
                };
                let Some(col) = self.g.col(t, c).filter(|c| !persons.contains(&c.name.as_str())) else { return true };
                if picked::chooses(col) || matches!(bare(&col.ty), Ty::Text | Ty::Int) {
                    cols.push(c);
                }
                true
            });
            // Someone's name or points say something only where the program names one of them.
            let mut fixed: Vec<&str> = vec![];
            self.g.may_be(t, of, &mut |atom, _| if let Atom::Col(c, ..) = atom { fixed.push(c) });
            cols.retain(|c| fixed.contains(c) || self.g.col(t, c).is_some_and(picked::chooses));
            if !cols.is_empty() {
                self.found.push(Asks { table: t, e, is, cols, within: at.within });
            }
        }
    }
}
/// The conditions of each `if` in a page.
fn shown_if<'p>(all: &'p [Node], f: &mut dyn FnMut(&'p Expr)) {
    for n in all {
        match n {
            Node::If(ways, no) => {
                for (c, yes) in ways {
                    if let Cond::If(e) = c {
                        f(e);
                    }
                    shown_if(yes, f);
                }
                shown_if(no, f);
            }
            Node::For(_, kids) | Node::Elem { kids, .. } => shown_if(kids, f),
            Node::Text(_) | Node::Ex(_) => {}
        }
    }
}
