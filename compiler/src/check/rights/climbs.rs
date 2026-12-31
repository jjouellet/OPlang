//! Nobody can let others do more than they may do themselves.
//!
//! A row in a list like `Share` decides what someone may do, and so does a column like
//! `.role` in an account. So whoever can add such a row, or change what decides in it,
//! has to be allowed to do all that it gives, or the line has to keep that out of the
//! row. The same goes for a code: whoever can read it has what it opens.
//!
//! For that, this goes through the lines the other way around. `whoever` finds who may
//! do something with a row, and `has` whether such a person may do something else.
//! What it cannot be sure about counts as something that they may not.

use super::*;

/// The columns that lead to a row, or to a person, from the row that this is about.
type Way<'p> = Vec<&'p str>;
/// What is true of rows on the way, because someone would have no right without it. No
/// condition is for a row that only has to be there.
type Given<'p> = Vec<(Way<'p>, Option<&'p Expr>)>;
#[derive(Clone)]
struct Someone<'p> {
    who: Who<'p>,
    given: Given<'p>,
}
#[derive(Clone)]
enum Who<'p> {
    /// Also who is not signed in.
    Anyone,
    SignedIn,
    /// Who has an account like this.
    Account(&'p Expr),
    /// Who knows the code in this column.
    Code(Way<'p>),
    /// Who is in this column.
    Person(Way<'p>),
    /// Who is in a list for the row at the end of this way, in a row like that.
    Listed { list: &'p str, person: &'p str, link: &'p str, way: Way<'p>, when: Option<&'p Expr> },
}
/// Where a row is, seen from the row that this is about.
#[derive(Clone)]
enum Place<'p> {
    /// These columns lead to it.
    Up(Way<'p>),
    /// These lead from it to the row at the end of this way.
    Down(Way<'p>, Way<'p>),
    /// Nothing says how the two belong together.
    Else,
}
impl<'p> Place<'p> {
    /// The row that this column leads to from there.
    fn on(&self, c: &'p str) -> Place<'p> {
        match self {
            Place::Up(way) => Place::Up(on(way, c)),
            Place::Down(steps, end) if steps.first() == Some(&c) => match &steps[1..] {
                [] => Place::Up(end.clone()),
                more => Place::Down(more.to_vec(), end.clone()),
            },
            _ => Place::Else,
        }
    }
    fn is(&self, way: &Way) -> bool {
        matches!(self, Place::Up(w) if w == way)
    }
}
fn on<'p>(way: &Way<'p>, c: &'p str) -> Way<'p> {
    way.iter().copied().chain([c]).collect()
}
/// Most kinds of people that one line can be about. No program needs that many.
const MOST_KINDS: usize = 1000;

/// Who can change the rows of a list, or add one.
struct Loose<'a, 'p> {
    line: &'a Line<'p>,
    /// What the line says about that row, and which columns that is about. After a list
    /// and for some accounts, a condition is about whoever asks.
    row: Option<&'p Expr>,
    named: Vec<&'p str>,
    /// What the row gives that some of them may not do themselves. Whoever can be
    /// anyone has nothing here.
    lacks: Option<Lacks<'p>>,
}
struct Lacks<'p> {
    what: String,
    /// The parts of the condition in the line that gives it, without those that are
    /// true for all of them.
    parts: Vec<&'p Expr>,
}

/// What a column can be, as far as conditions can tell.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Val<'p> {
    Bool(bool),
    Num(f64),
    /// A text, or a choice of an enum.
    Text(&'p str),
    None,
    /// Something that no condition names.
    Other,
}
/// How two values compare that nobody knows: the last two are for where one of them is
/// `none`, or both.
const COMPARE: [Val; 5] = [Val::Num(-1.0), Val::Num(0.0), Val::Num(1.0), Val::None, Val::Other];
/// A condition without `and`, `or` and `not` in it.
pub(super) enum Atom<'p> {
    /// The column, and what it is compared with.
    Col(&'p str, Op, Vec<Val<'p>>),
    /// Two values that are compared, in the order of the alphabet.
    Pair(String, Op),
    /// Anything else that is true or false.
    Text(String),
    Fixed(bool),
}
/// A condition that has to be true or not, about one of two rows: what one was before
/// an update, and what it is after that.
#[derive(Clone, Copy)]
pub(super) struct Test<'a, 'p> {
    pub e: &'p Expr,
    pub is: bool,
    pub after: bool,
    /// If only these columns are what they are, and all others can be as it has to be.
    pub about: Option<&'a [&'p str]>,
}
/// What can be different: a column or a comparison, in the row after an update or not,
/// and at which moment, for what compares with the time.
type Free = (String, bool, usize);

impl<'p> Gen<'p> {
    /// Refuses that people can let themselves or others do more than they may: by
    /// changing what decides about it, in an account or in a list, or by adding a row to
    /// one in which they choose that. Everyone who can be in a list may put themselves
    /// there, if the line says how far that goes with a condition about the same column.
    pub(super) fn climbs(&mut self, t: &'p Table, l: &Line<'p>) {
        let (table, person, role) = match &l.via {
            Via::Listed { table, person, .. } => (*table, *person, false),
            Via::Account(..) => match self.table("User") {
                Some(t) => (t, "id", true),
                None => return,
            },
            _ => return,
        };
        let Some(list) = self.rights.get(table.name.as_str()).cloned() else { return };
        let cols = |e: Option<&'p Expr>| {
            let mut all: Vec<&'p str> = vec![];
            if let Some(e) = e {
                crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { all.push(c) });
            }
            all
        };
        let mut loose: Vec<Loose<'_, 'p>> = vec![];
        for r in list.lines.iter().filter(|r| r.rule.may.contains(&May::Add) || r.rule.may.contains(&May::Change)) {
            let anyone = match &r.via {
                Via::Everyone | Via::SignedIn | Via::Person(_) => true,
                // Whoever was given the code of a place in a list is the one it is for.
                Via::Code(_) => true,
                Via::Account(..) => false,
                // Those are not about an account itself, so about anyone who is in there.
                Via::Parent(..) => role,
                // Of those who are in there already, a condition says which ones decide.
                Via::Listed { table: of, person: p, .. } => role || r.when().is_none() && of.name == table.name && *p == person,
            };
            let lacks = if anyone { None } else { self.lacks((t, l), (table, r)) };
            if anyone || lacks.is_some() {
                let row = r.when().filter(|_| !matches!(r.via, Via::Listed { .. }));
                loose.push(Loose { line: r, row, named: cols(row), lacks });
            }
        }
        // What has to be true before they can change that decides as well.
        let decides = cols(l.rule.when.as_ref());
        let mut used = decides.clone();
        let changes = |r: &Line, used: &[&str]| r.rule.cols.iter().any(|c| used.contains(&c.0.as_str()));
        while let Some(c) = loose.iter().filter(|r| changes(r.line, &used)).flat_map(|r| &r.named).find(|c| !used.contains(c)).copied() {
            used.push(c);
        }
        let src = self.src;
        let text = |e: &Expr| one_line(src, &self.p.comments, e.s);
        let have = l.rule.when.as_ref().map(text);
        let and = have.as_ref().map_or(String::new(), |h| format!(" where {h}"));
        let they = if role { format!("by User{and}") } else { format!("by {}.{person}{and}", table.name) };
        // What these conditions are when they are not all true.
        let not = |all: &[&Expr]| match all {
            [e] => match &e.k {
                E::Col(_) => format!("not {}", text(e)),
                E::Not(e) => text(e),
                _ => format!("not ({})", text(e)),
            },
            all => format!("not ({})", all.iter().map(|e| text(e)).collect::<Vec<_>>().join(" and ")),
        };
        let gives = l.rule.when.as_ref();
        let test = |e: Option<&'p Expr>, is, after| e.map(|e| Test { e, is, after, about: None });
        let can_be = |sets: &[&str], tests: &[Option<Test<'_, 'p>>]| self.can_be(table, sets, &tests.iter().flatten().copied().collect::<Vec<_>>(), true);
        let mut found: Vec<(Span, String, String)> = vec![];
        // How people can get in there, and what each line keeps from them. One that is
        // wrong itself is no reason to say more.
        let mut joins: Vec<Option<&'p Expr>> = vec![];
        for r in &loose {
            let (rule, Some(Lacks { what, parts })) = (r.line.rule, &r.lacks) else { continue };
            let says = format!("This lets people decide who may {what}, and some of them may not do that themselves.");
            let other = rule.cols.iter().any(|c| c.0 == person);
            let sets: Vec<&str> = rule.cols.iter().map(|c| c.0.as_str()).collect();
            // Mostly someone like an admin, who was only forgotten there.
            let same = match (&l.via, &r.line.via) {
                (Via::Account(..), Via::Account(..)) => true,
                (Via::Listed { .. }, Via::Listed { table: of, person: p, .. }) => of.name == table.name && *p == person,
                _ => false,
            };
            let too = rule.when.as_ref().filter(|_| same && have.is_some()).map(|e| format!("If they may do that too, say so in {}, like `{they} or {}`. Or ", t.name, text(e)));
            let can = |c: &str| match c {
                _ if c == person || decides.contains(&c) => can_be(&sets, &[test(r.row, true, false), test(gives, false, false).filter(|_| !other), test(gives, true, true)]),
                _ => used.contains(&c),
            };
            if let Some((c, s)) = rule.cols.iter().find(|c| can(&c.0)) {
                let row = if r.row.is_some() { " What stands after `where` here is about the row before that." } else { "" };
                let help = match &too {
                    Some(too) => format!("{too}leave `.{c}` out of this line."),
                    None => format!("Leave `.{c}` out of this line, or let only those change it who may do that too, like `change .{c} {they}`.{row}"),
                };
                found.push((*s, says.clone(), help));
            }
            if !rule.may.contains(&May::Add) {
                continue;
            }
            if !can_be(&[], &[test(r.row, true, false), test(gives, true, false)]) && used.iter().all(|c| decides.contains(c) || r.named.contains(c)) {
                joins.push(r.row);
                continue;
            }
            let by = match (&rule.by, &rule.takes) {
                (By::Column(c, _), None) => format!(".{c}"),
                (By::Column(c, _), Some(x)) => format!(".{c} to {}{}", x.may.word(), x.cols.iter().map(|c| format!(" .{}", c.0)).collect::<Vec<_>>().join(",")),
                _ => format!(".{} to read", table.owner.as_ref().map_or("paper", |o| o.0.as_str())),
            };
            let about = if r.row.is_none() && rule.when.is_some() { "What stands after `where` here is about whoever adds a row, and not about the new one. " } else { "" };
            let more = if r.row.is_some() { " and ..." } else { "" };
            found.push((rule.s, says, match &parts[..] {
                _ if too.is_some() => format!("{}let only those add one who may do that, like `add {they}`.", too.unwrap_or_default()),
                [] => format!("Let only those add one who may do that too, like `add {they}`. Or if anyone may join who sees what the list is for, write `add by .{person}`."),
                parts => format!("{about}Say what the new row cannot have, like `add by {by} where {}{more}`. Or let only those add one who may do that too, like `add {they}`.", not(parts)),
            }));
        }
        let selves: Vec<_> = loose.iter().filter(|r| r.lacks.is_none() && r.line.rule.may.contains(&May::Add) && !matches!(r.line.via, Via::Listed { .. })).collect();
        joins.extend(selves.iter().map(|r| r.row));
        for r in loose.iter().filter(|r| r.lacks.is_none()) {
            let (rule, named) = (r.line.rule, &r.named);
            // Someone can give their own place to somebody else, and accept what others
            // have asked them for, but not what they have asked for themselves.
            let own = !role && matches!(&r.line.via, Via::Person(c) if *c == person) || matches!(r.line.via, Via::Code(_));
            let theirs = |c: &str| (used.contains(&c) || !own && c == person) && (role || !named.contains(&c));
            let sets: Vec<&str> = rule.cols.iter().map(|c| c.0.as_str()).collect();
            let again = |c: &str| used.contains(&c) && joins.iter().any(|kept| can_be(&sets, &[test(*kept, true, false), test(r.row, true, false), test(gives, true, true).filter(|_| decides.contains(&c))]));
            let who = if role { "people".into() } else { format!("people in {}", table.name) };
            let says = |c: &str, can: &str| format!("`.{c}` decides what {who} may do, and with this line they can {can}.");
            if let Some((c, s)) = rule.cols.iter().find(|c| theirs(&c.0)) {
                let help = match c == person {
                    true => format!("Leave `.{c}` out of this line, or let people give away only their own place: `change .{c} by .{c}{and}`."),
                    false => format!("Leave `.{c}` out of this line, or say who may, like `change .{c} {they}`."),
                };
                found.push((*s, says(c, "change it themselves"), help));
            } else if let Some((c, s)) = rule.cols.iter().find(|c| again(&c.0)) {
                let help = format!("Let others decide one of the two: who gets in there, like `add {they}`, or who may change this, like `change .{c} {they}`.");
                found.push((*s, says(c, "change it after they have added themselves"), help));
            }
            // Whoever adds a row with themselves in one column can be in the others too.
            let open = |e: &'p Expr| crate::walk::row(Op::Or, e).into_iter().any(|e| {
                let mut free = true;
                crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { free &= !named.contains(&c.as_str()) });
                free
            });
            let Some(gives) = gives.filter(|e| rule.may.contains(&May::Add) && open(e)) else { continue };
            let (not, Some(c)) = (not(&[gives]), used.iter().find(|c| !named.contains(c))) else { continue };
            let more = if rule.when.is_some() { " and ..." } else { "" };
            let help = format!("Say what they cannot choose, like `add by {} where {not}{more}`. Or say who may add one, like `add {they}`.", whom(rule));
            found.push((rule.s, says(c, &format!("add themselves with any `.{c}`")), help));
        }
        // Who leaves and comes back has a new row, and nothing in there of what others
        // decided about the old one. A second row is as good as that.
        if let (Via::Listed { link, .. }, Some(gives), Some(c)) = (&l.via, gives, decides.first()) {
            let wrong = |r: &Rule| found.iter().any(|f| f.0 == r.s || r.cols.iter().any(|c| c.1 == f.0));
            let back: Vec<_> = selves.iter().filter(|r| !wrong(r.line.rule) && can_be(&[], &[test(r.row, true, false), test(Some(gives), true, false)])).collect();
            // A row that does not give this, where `when` is true. That says nothing if
            // people choose one like that themselves, and nobody else changes it.
            let kept = |when: Option<&'p Expr>| {
                let mut tests = vec![test(when, true, false), test(Some(gives), false, false)];
                let is = can_be(&[], &tests);
                tests.extend(selves.iter().map(|r| test(r.row, false, false).map(|t| Test { about: Some(&decides), ..t })));
                is && (selves.iter().all(|r| r.row.is_some()) && can_be(&[], &tests) || self.is_set(table, &list, &decides))
            };
            let once = |u: &Index| u.iter().all(|c| c.0 == person || c.0 == *link);
            let twice = !table.uniques.iter().any(once) && !self.col(table, person).is_some_and(|c| c.unique);
            let mut more = vec![];
            if let Some(r) = back.first().filter(|_| twice && kept(None)) {
                let says = format!("`.{c}` decides what people in {} may do, and whoever is in there already can add themselves once more, with another one.", table.name);
                more.push((r.line.rule.s, says, format!("Let nobody be in there twice: `unique .{link}, .{person}`.")));
            }
            for r in list.lines.iter().filter(|r| !back.is_empty() && !wrong(r.rule)) {
                let own = match &r.via {
                    Via::Everyone | Via::SignedIn | Via::Code(_) => true,
                    Via::Person(c) => *c == person,
                    Via::Listed { table: of, person: p, .. } => of.name == table.name && *p == person,
                    Via::Parent(..) => self.lacks((t, l), (table, r)).is_some(),
                    Via::Account(..) => false,
                };
                let (what, can) = match () {
                    _ if r.rule.may.contains(&May::Delete) => ("delete".into(), "leave"),
                    _ if r.rule.cols.iter().any(|c| c.0 == person) => (format!("change .{person}"), "give their place away"),
                    _ => continue,
                };
                if !own || !kept(r.when()) {
                    continue;
                }
                let either = |e: &Expr| if matches!(e.k, E::Bin(Op::Or, ..)) { format!("({})", text(e)) } else { text(e) };
                let when = r.when().map_or(text(gives), |e| format!("{} and {}", either(e), either(gives)));
                let says = format!("`.{c}` decides what people in {} may do, and with this line they can {can} and add themselves again, with another one.", table.name);
                more.push((r.rule.s, says, format!("Let them do that only while it changes nothing, in a line of its own: `{what} by {} where {when}`.", whom(r.rule))));
            }
            // What goes with a row of their own is gone when they delete that one.
            let along = |x: &&Column| x.cascade && x.name != person && x.name != *link && matches!(bare(&x.ty), Ty::Id(to) if self.theirs_to_delete(to, &mut HashSet::new()));
            if let Some(x) = table.cols.iter().find(along).filter(|_| !back.is_empty() && kept(None)) {
                let says = format!("`.{c}` decides what people in {} may do. Who deletes what `.{}` leads to deletes this row too, and can then add themselves again, with another one.", table.name, x.name);
                more.push((x.s, says, format!("Leave out `cascade` for `.{}`. Then nobody can delete that while a row like this belongs to it.", x.name)));
            }
            found.extend(more);
        }
        for (s, says, help) in found {
            // Two lines can go by the same condition.
            if !self.diags.iter().any(|d| d.span == s && d.code == "OP301") {
                self.err("OP301", says, s).help = Some(help);
            }
        }
    }
    /// Refuses a line that is about rows, or accounts, only because a column is empty there:
    /// `where not (.until < time.now())`. Mostly nobody thought of those, so the line has to
    /// say what it means for them.
    pub(super) fn empties(&mut self, t: &'p Table, l: &Line<'p>) {
        let Some(e) = &l.rule.when else { return };
        if self.diags.iter().any(|d| e.s.0 <= d.span.0 && d.span.1 <= e.s.1) {
            return;
        }
        let of = match &l.via {
            Via::Account(..) => self.table("User"),
            Via::Listed { table, .. } => Some(*table),
            _ => Some(t),
        };
        let Some(t) = of else { return };
        let empty = |c: &str| self.col(t, c).is_some_and(|c| matches!(c.ty, Ty::Opt(_)));
        // Those that it speaks about itself: `.until == none or ...`.
        let mut said: Vec<&str> = vec![];
        crate::walk::expr(e, &mut |e| match &e.k {
            E::Bin(Op::Eq | Op::Ne, a, b) => for (a, b) in [(a, b), (b, a)] {
                said.extend(col_of(a).filter(|_| matches!(b.k, E::None)));
            },
            E::Call(f, _) => if let E::Field(on, m, _) = &f.k {
                said.extend(col_of(on).filter(|_| m == "is_some" || m == "is_none"));
            },
            _ => {}
        });
        // Each part that can be about something empty, with what it can be then.
        struct Part<'p>(Free, Vec<Val<'p>>, Option<(&'p str, &'p Expr)>);
        let mut parts: Vec<Part<'p>> = vec![];
        self.may_be(t, e, &mut |atom, e| {
            let Some(key) = key(&atom, e, (&[], false, 0)) else { return };
            let mut cols: Vec<&'p str> = vec![];
            crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { cols.push(c) });
            let about = cols.iter().find(|c| empty(c) && !said.contains(c)).map(|c| (*c, e));
            let vals = match atom {
                Atom::Col(c, _, vals) => self.values(t, c, &vals),
                // Both are empty only where both can be, and the line says nothing about either.
                Atom::Pair(..) => {
                    let both = matches!(&e.k, E::Bin(_, a, b) if [a, b].iter().all(|x| matches!(&x.k, E::Col(c) if empty(c) && !said.contains(&c.as_str()))));
                    COMPARE[..if both { 5 } else if about.is_some() { 4 } else { 3 }].to_vec()
                }
                _ => vec![Val::Bool(true), Val::Bool(false)],
            };
            match parts.iter_mut().find(|p| p.0 == key) {
                Some(p) => vals.into_iter().for_each(|v| if !p.1.contains(&v) { p.1.push(v) }),
                None => parts.push(Part(key, vals, about)),
            }
        });
        let Some(all) = parts.iter().try_fold(1, |n: usize, p| n.checked_mul(p.1.len()).filter(|n| *n <= 1 << 14)) else {
            // Nothing passes only because it is too long to look at.
            let Some((c, part)) = parts.iter().find_map(|p| p.2) else { return };
            self.err("OP301", format!("This line has so many conditions that nothing shows what it means where `.{c}` is `none`."), part.s).help =
                Some(format!("Say it: add `.{c} != none and ...` to leave those out, or `.{c} == none or ...` if they are meant too."));
            return;
        };
        let is = |now: &[Val<'p>]| self.is_true(t, e, &|atom, e| match key(atom, e, (&[], false, 0)) {
            Some(key) => parts.iter().position(|p| p.0 == key).is_some_and(|i| holds(atom, now[i])),
            None => matches!(atom, Atom::Fixed(true)),
        });
        // True when this is empty, and not for something else there, with the rest the same.
        let found = (0..all).find_map(|mut n| {
            let mut now: Vec<Val<'p>> = parts.iter().map(|p| {
                let v = p.1[n % p.1.len()];
                n /= p.1.len();
                v
            }).collect();
            let yes = is(&now);
            (0..parts.len()).filter(|_| yes).find_map(|i| {
                let Part(_, vals, Some(about)) = &parts[i] else { return None };
                let pair = matches!(self.atom(t, about.1), Atom::Pair(..));
                let was = now[i];
                if was != Val::None && !(pair && was == Val::Other) {
                    return None;
                }
                let no = vals.iter().filter(|v| **v != Val::None && !(pair && **v == Val::Other)).any(|v| {
                    now[i] = *v;
                    !is(&now)
                });
                now[i] = was;
                no.then_some(*about)
            })
        });
        let Some((c, part)) = found else { return };
        let what = if t.name == "User" { "accounts" } else { "rows" };
        let d = self.err("OP301", format!("This is also true for {what} where `.{c}` is `none`."), part.s);
        d.help = Some(format!("Say what it means for those: add `.{c} != none and ...` to leave them out, or `.{c} == none or ...` if they are meant too."));
    }
    /// Whether people have rows of their own in a table and the program deletes some there,
    /// or in one that these belong to.
    fn theirs_to_delete(&self, t: &'p str, seen: &mut HashSet<&'p str>) -> bool {
        let Some(t) = self.table(t).filter(|t| t.name != "User" && seen.insert(&t.name)) else { return false };
        let own = self.rights.get(t.name.as_str()).is_some_and(|r| matches!(r.own, Some(Via::Person(_))));
        let bodies = self.p.routes.iter().map(|r| &r.body).chain(self.p.funcs.iter().map(|f| &f.body));
        let mut deletes = false;
        bodies.flatten().filter(|_| own).for_each(|s| crate::walk::stmt(s, &mut |e| deletes |= matches!(&e.k, E::Db(op, q) if op == "delete" && q.table == t.name)));
        deletes || t.cols.iter().filter(|c| c.cascade).any(|c| matches!(bare(&c.ty), Ty::Id(to) if self.theirs_to_delete(to, seen)))
    }
    /// Whether a line lets someone change one of these columns, or a query does that. The
    /// owner needs no line for it.
    fn is_set(&self, t: &Table, r: &Rights, cols: &[&str]) -> bool {
        let mut set = r.lines.iter().any(|l| l.rule.cols.iter().any(|c| cols.contains(&c.0.as_str())));
        let bodies = self.p.routes.iter().map(|r| &r.body).chain(self.p.funcs.iter().map(|f| &f.body));
        for s in bodies.flatten() {
            crate::walk::stmt(s, &mut |e| if let E::Db(op, q) = &e.k {
                set |= op == "update" && q.table == t.name && q.fields.iter().any(|f| cols.contains(&f.0.as_str()));
            });
        }
        set
    }
    /// Refuses that people who may see a row find a code in it with which they can do
    /// more than that.
    pub(super) fn shown_codes(&mut self, t: &'p Table, r: &Rights<'p>) {
        for by in &r.lines {
            let Via::Code(code) = by.via else { continue };
            let shows = |l: &&Line| !l.via.same(&by.via) && l.reads && l.covers(Want::See(&[]), code);
            // What the code gives, it gives where this is true.
            let given = by.when().map(|e| (vec![], Some(e)));
            let more = r.lines.iter().filter(shows).find_map(|l| {
                let mut all = vec![];
                self.those(l, Want::See(&[code]).above(l), &vec![], &given.iter().cloned().collect(), &mut all);
                self.missing(t, by, &Place::Up(vec![]), &all).map(|what| (l.rule.s, what))
            });
            if let Some((s, what)) = more {
                let some: Vec<_> = t.cols.iter().filter(|c| c.name != code).take(2).map(|c| format!(".{}", c.name)).collect();
                let some = if some.is_empty() { ".title".into() } else { some.join(", ") };
                self.err("OP301", format!("Whoever this line is about can also read `.{code}`, and with that anyone may {what}."), s).help =
                    Some(format!("Say which columns they may read, without that one: `read {some} by ...`."));
            }
        }
    }

    /// What the line `l` of the table `t` gives to people in the list `table` that not
    /// everyone may do who is in the line `r` of that list.
    fn lacks(&self, (t, l): (&'p Table, &Line<'p>), (table, r): (&'p Table, &Line<'p>)) -> Option<Lacks<'p>> {
        let mut all = vec![];
        self.those(r, Want::Change(None).above(r), &vec![], &vec![], &mut all);
        let at = match &l.via {
            Via::Listed { link, way, .. } => {
                // Whoever has the thing that a list is for decides who is in there.
                let mut own = vec![];
                self.owners(table, &vec![], &vec![], &mut own);
                let has = |w: &Way| own.iter().any(|o| matches!(&o.who, Who::Person(own) if own == w));
                all.retain(|s| !matches!(&s.who, Who::Person(w) if has(w)));
                let end = vec![*link];
                if way.is_empty() { Place::Up(end) } else { Place::Down(way.iter().map(|w| w.1).collect(), end) }
            }
            _ => Place::Else,
        };
        let what = self.missing(t, l, &at, &all)?;
        let sure = |s: &Someone<'p>, e: &'p Expr| matches!(&s.who, Who::Listed { list, when, .. } if *list == table.name && self.implies(table, when.as_slice(), e));
        let parts = l.rule.when.iter().flat_map(|e| crate::walk::row(Op::And, e));
        Some(Lacks { what, parts: parts.filter(|e| !all.iter().all(|s| sure(s, e))).collect() })
    }
    /// What a line gives in a row at this place, that not all of these people may do.
    fn missing(&self, t: &'p Table, l: &Line<'p>, at: &Place<'p>, all: &[Someone<'p>]) -> Option<String> {
        let r = self.rights.get(t.name.as_str())?;
        let mut gives: Vec<(May, Vec<&str>)> = vec![];
        for m in &l.rule.may {
            match m {
                May::Read if l.rule.reads.is_empty() => gives.push((*m, vec![])),
                May::Read => gives.extend(l.rule.reads.iter().map(|c| (*m, vec![c.0.as_str()]))),
                May::Change => gives.extend(l.rule.cols.iter().map(|c| (*m, vec![c.0.as_str()]))),
                _ => gives.push((*m, vec![])),
            }
        }
        let may = |m: May, cols: &[&str]| {
            let want = match m {
                May::Read if cols.is_empty() => r.parted.as_deref().map_or(Want::Read, Want::See),
                May::Read => Want::See(cols),
                May::Change => Want::Change(Some(cols)),
                May::Add => Want::Add,
                May::Delete => Want::Delete,
            };
            all.len() <= MOST_KINDS && all.iter().all(|s| self.has(s, at, t, want, &mut HashMap::new()))
        };
        gives.iter().find(|(m, cols)| !may(*m, cols)).map(|(m, cols)| match (&cols[..], r.parted.is_some()) {
            ([c], _) => format!("{} `.{c}` of {}", m.word(), an(&t.name)),
            (_, true) if *m == May::Read => format!("read all of {}", an(&t.name)),
            _ => format!("{} {}", m.word(), an(&t.name)),
        })
    }

    /// Everyone who may do this with the row at the end of this way.
    fn whoever(&self, t: &'p Table, want: Want, at: &Way<'p>, given: &Given<'p>, all: &mut Vec<Someone<'p>>) {
        let Some(r) = self.rights.get(t.name.as_str()) else { return };
        if r.own(want).is_some() {
            self.owners(t, at, given, all);
        }
        let want = r.each(want);
        let lines = |c: Option<&str>| r.lines.iter().filter(|l| l.counts(want) && c.is_none_or(|c| l.covers(want, c))).collect::<Vec<_>>();
        // Each column takes a line, so nobody is missing among those of one.
        let lines = match want.cols() {
            Some(cols) => cols.iter().map(|c| lines(Some(c))).min_by_key(Vec::len).unwrap_or_default(),
            None => lines(None),
        };
        for l in lines {
            self.those(l, want.above(l), at, given, all);
        }
    }
    /// Whose that row is.
    fn owners(&self, t: &'p Table, at: &Way<'p>, given: &Given<'p>, all: &mut Vec<Someone<'p>>) {
        match self.rights.get(t.name.as_str()).and_then(|r| r.own.as_ref()) {
            Some(Via::Person(c)) => all.push(Someone { who: Who::Person(on(at, c)), given: given.clone() }),
            Some(Via::Parent(c, to)) => self.owners(to, &on(at, c), given, all),
            _ => {}
        }
    }
    /// Everyone whom one line is about. `up` is what that takes in the row it goes by.
    fn those(&self, l: &Line<'p>, up: Want, at: &Way<'p>, given: &Given<'p>, all: &mut Vec<Someone<'p>>) {
        if all.len() > MOST_KINDS {
            return;
        }
        let mut given = given.clone();
        given.extend(l.when().filter(|_| !matches!(l.via, Via::Listed { .. })).map(|e| (at.clone(), Some(e))));
        let who = match &l.via {
            Via::Everyone => Who::Anyone,
            Via::SignedIn => Who::SignedIn,
            Via::Account(e, _) => Who::Account(e),
            Via::Code(c) => Who::Code(on(at, c)),
            Via::Person(c) => Who::Person(on(at, c)),
            Via::Parent(c, to) => {
                let way = on(at, c);
                given.push((way.clone(), None));
                return self.whoever(to, up, &way, &given, all);
            }
            Via::Listed { table, person, link, way, .. } => Who::Listed { list: &table.name, person, link, way: at.iter().copied().chain(way.iter().map(|w| w.1)).collect(), when: l.when() },
        };
        all.push(Someone { who, given });
    }

    /// Whether someone may do this with the row at this place, as far as the lines say.
    /// `known` has what was found out already.
    fn has(&self, who: &Someone<'p>, at: &Place<'p>, t: &'p Table, want: Want, known: &mut HashMap<String, bool>) -> bool {
        let Some(r) = self.rights.get(t.name.as_str()) else { return true };
        if r.broken {
            return true;
        }
        let want = r.each(want);
        let (what, cols) = (std::mem::discriminant(&want), want.cols().map(|c| c.join(" ")));
        let key = format!("{} {what:?} {cols:?} {}", t.name, match at {
            Place::Up(way) => format!("up {}", way.join(" ")),
            Place::Down(steps, _) => format!("down {}", steps.join(" ")),
            Place::Else => String::new(),
        });
        if let Some(yes) = known.get(&key) {
            return *yes;
        }
        let own = r.own(want).is_some_and(|own| match (own, &who.who) {
            (Via::Person(c), Who::Person(way)) => at.on(c).is(way),
            (Via::Parent(c, to), _) => self.has(who, &at.on(c), to, Want::Own, known),
            _ => false,
        });
        let mut line = |c: Option<&str>| r.lines.iter().any(|l| l.counts(want) && c.is_none_or(|c| l.covers(want, c)) && self.suits(who, at, (t, l), want.above(l), known));
        let yes = own || match want.cols() {
            Some(cols) => cols.iter().all(|c| line(Some(c))),
            None => line(None),
        };
        known.insert(key, yes);
        yes
    }
    /// Whether a line is about this person too.
    fn suits(&self, who: &Someone<'p>, at: &Place<'p>, (t, l): (&'p Table, &Line<'p>), up: Want, known: &mut HashMap<String, bool>) -> bool {
        let listed = matches!(l.via, Via::Listed { .. });
        if let Some(e) = l.when().filter(|_| !listed) {
            let Place::Up(way) = at else { return false };
            let have: Vec<&'p Expr> = who.given.iter().filter(|g| g.0 == *way).filter_map(|g| g.1).collect();
            if !self.implies(t, &have, e) {
                return false;
            }
        }
        match (&l.via, &who.who) {
            (Via::Everyone, _) => true,
            (Via::SignedIn, who) => !matches!(who, Who::Anyone | Who::Code(_)),
            (Via::Account(e, _), Who::Account(have)) => self.table("User").is_some_and(|t| self.implies(t, &[have], e)),
            (Via::Code(c), Who::Code(way)) | (Via::Person(c), Who::Person(way)) => at.on(c).is(way),
            (Via::Parent(c, to), _) => self.is_there(who, at, t, c) && self.has(who, &at.on(c), to, up, known),
            (Via::Listed { table, person, link, way, .. }, Who::Listed { list, person: p, link: k, way: end, when }) => {
                let same = table.name == *list && person == p && link == k && way.iter().fold(at.clone(), |at, w| at.on(w.1)).is(end);
                same && l.when().is_none_or(|e| self.implies(table, when.as_slice(), e))
            }
            _ => false,
        }
    }

    /// Whether a column leads to a row for sure. One that can be empty does where this
    /// person has a right that goes by the same row.
    fn is_there(&self, who: &Someone<'p>, at: &Place<'p>, t: &Table, c: &'p str) -> bool {
        if !matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))) {
            return true;
        }
        let own: &[&str] = match &who.who {
            Who::Code(way) | Who::Person(way) | Who::Listed { way, .. } => way,
            _ => &[],
        };
        match (at, at.on(c)) {
            (Place::Up(_), Place::Up(way)) => own.starts_with(&way) || who.given.iter().any(|g| g.0.starts_with(&way)),
            (_, to) => !matches!(to, Place::Else),
        }
    }

    /// Whether a row that is like all of this is always like `e` as well.
    fn implies(&self, t: &'p Table, have: &[&'p Expr], e: &'p Expr) -> bool {
        let tests: Vec<_> = have.iter().map(|e| Test { e, is: true, after: false, about: None }).chain([Test { e, is: false, after: false, about: None }]).collect();
        !self.can_be(t, &[], &tests, false)
    }
    /// Whether there can be a row, and another one that an update of these columns makes
    /// of it, for which all of these tests are right. With `later`, what is true now does
    /// not have to be true for the next one. It tries all that makes a difference. If
    /// that is too much, it says yes.
    pub(super) fn can_be(&self, t: &'p Table, sets: &[&str], tests: &[Test<'_, 'p>], later: bool) -> bool {
        // What is not about the columns that count is only free for that one test.
        let (mut free, mut own): (Vec<(Free, Vec<Val<'p>>)>, _) = (vec![], vec![vec![]; tests.len()]);
        let when = |i: usize| if later { i + 1 } else { 0 };
        for (i, test) in tests.iter().enumerate() {
            self.may_be(t, test.e, &mut |atom, e| {
                let Some(key) = key(&atom, e, (sets, test.after, when(i))) else { return };
                let free = if counts(test, e) { &mut free } else { &mut own[i] };
                let known = free.iter().position(|f| f.0 == key).unwrap_or_else(|| {
                    free.push((key, vec![]));
                    free.len() - 1
                });
                let more = match atom {
                    Atom::Col(c, _, vals) => self.values(t, c, &vals),
                    Atom::Pair(..) => COMPARE[..if self.never_none(t, e) { 3 } else { 5 }].to_vec(),
                    _ => vec![Val::Bool(true), Val::Bool(false)],
                };
                more.into_iter().for_each(|v| if !free[known].1.contains(&v) { free[known].1.push(v) });
            });
        }
        // Of the choices that no condition names, one is as good as another.
        let many = |free: &[(Free, Vec<Val>)], n| free.iter().try_fold(n, |n: usize, f| n.checked_mul(f.1.len()).filter(|n| *n <= 1 << 14));
        let Some(all) = own.iter().try_fold(1, |n, own| many(own, n)).and_then(|n| many(&free, n).map(|all| all / n)) else { return true };
        let pick = |free: &[(Free, Vec<Val<'p>>)], mut n: usize| -> Vec<Val<'p>> {
            free.iter().map(|f| {
                let v = f.1[n % f.1.len()];
                n /= f.1.len();
                v
            }).collect()
        };
        (0..all).any(|n| {
            let now = pick(&free, n);
            tests.iter().zip(&own).enumerate().all(|(i, (test, own))| {
                let yes = (0..many(own, 1).unwrap_or(1)).any(|n| {
                    let then = pick(own, n);
                    self.is_true(t, test.e, &|atom, e| {
                        let (free, now) = if counts(test, e) { (&free, &now) } else { (own, &then) };
                        match (key(atom, e, (sets, test.after, when(i))), atom) {
                            (_, Atom::Fixed(yes)) => *yes,
                            (Some(key), atom) => free.iter().position(|f| f.0 == key).is_some_and(|f| holds(atom, now[f])),
                            (None, _) => false,
                        }
                    })
                });
                yes == test.is
            })
        })
    }
    /// Calls `f` for everything in a condition that is true or false by itself.
    pub(super) fn may_be(&self, t: &'p Table, e: &'p Expr, f: &mut dyn FnMut(Atom<'p>, &'p Expr)) {
        match &e.k {
            E::Bin(Op::And | Op::Or, a, b) => {
                self.may_be(t, a, f);
                self.may_be(t, b, f);
            }
            E::Not(x) => self.may_be(t, x, f),
            _ => f(self.atom(t, e), e),
        }
    }
    fn is_true(&self, t: &'p Table, e: &'p Expr, is: &dyn Fn(&Atom, &'p Expr) -> bool) -> bool {
        match &e.k {
            E::Bin(Op::And, a, b) => self.is_true(t, a, is) && self.is_true(t, b, is),
            E::Bin(Op::Or, a, b) => self.is_true(t, a, is) || self.is_true(t, b, is),
            E::Not(x) => !self.is_true(t, x, is),
            _ => is(&self.atom(t, e), e),
        }
    }
    /// What a condition compares. Nothing that is `none` is more or less than something.
    pub(super) fn atom(&self, t: &'p Table, e: &'p Expr) -> Atom<'p> {
        let text = |e: &Expr| one_line(self.src, &self.p.comments, e.s);
        match &e.k {
            E::Bool(yes) => Atom::Fixed(*yes),
            E::Col(c) => Atom::Col(c, Op::Eq, vec![Val::Bool(true)]),
            E::Field(_, c, _) if col_of(e).is_some() && self.col(t, c).is_some_and(|c| c.ty == Ty::Bool) => Atom::Col(c, Op::Eq, vec![Val::Bool(true)]),
            E::Bin(op @ (Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge), a, b) => {
                let other = match op {
                    Op::Lt => Op::Gt,
                    Op::Le => Op::Ge,
                    Op::Gt => Op::Lt,
                    Op::Ge => Op::Le,
                    op => *op,
                };
                for (a, b, op) in [(a, b, *op), (b, a, other)] {
                    if let (Some(c), Some(v)) = (col_of(a), self.fixed(b)) {
                        if self.is_plain(t, c, op) {
                            return Atom::Col(c, op, vec![v]);
                        }
                    }
                }
                let (a, b) = (text(a), text(b));
                if a <= b { Atom::Pair(format!("{a} and {b}"), *op) } else { Atom::Pair(format!("{b} and {a}"), other) }
            }
            E::Bin(Op::In, a, b) => match (col_of(a), &b.k) {
                (Some(c), E::List(all)) if self.is_plain(t, c, Op::In) => match all.iter().map(|e| self.fixed(e)).collect() {
                    Some(vals) => Atom::Col(c, Op::In, vals),
                    None => Atom::Text(text(e)),
                },
                _ => Atom::Text(text(e)),
            },
            _ => Atom::Text(text(e)),
        }
    }
    /// The value of something that the program itself says.
    fn fixed(&self, e: &'p Expr) -> Option<Val<'p>> {
        Some(match &e.k {
            E::Int(n) => Val::Num(*n as f64),
            E::Float(n) => Val::Num(n.replace('_', "").parse().ok()?),
            E::Neg(x) => match self.fixed(x)? {
                Val::Num(n) => Val::Num(-n),
                _ => return None,
            },
            E::Bool(yes) => Val::Bool(*yes),
            E::None => Val::None,
            E::Str(_) => Val::Text(literal(e)?),
            E::Field(on, choice, _) if matches!(&on.k, E::Name(n) if self.p.choices(n).is_some()) => Val::Text(choice),
            _ => return None,
        })
    }
    /// Whether a column has values that this knows how to compare. In a table of another
    /// program, texts can be the same with other letters.
    fn is_plain(&self, t: &Table, c: &str, op: Op) -> bool {
        let sorts = !matches!(op, Op::Eq | Op::Ne | Op::In);
        match self.col(t, c).map(|c| bare(&c.ty)) {
            Some(Ty::Bool | Ty::Enum(_)) => !sorts,
            Some(Ty::Text) => !sorts && !t.theirs,
            Some(Ty::Int | Ty::Float | Ty::Decimal(_)) => true,
            _ => false,
        }
    }
    /// All that makes a difference for a column that is compared with these.
    fn values(&self, t: &Table, c: &str, with: &[Val<'p>]) -> Vec<Val<'p>> {
        let ty = self.col(t, c).map(|c| &c.ty);
        let mut all: Vec<Val> = vec![];
        for v in with {
            match (v, ty.map(bare)) {
                (Val::Num(n), Some(Ty::Int)) => all.extend([n - 1.0, *n, n + 1.0].map(Val::Num)),
                // Between two of these there can be another one.
                (Val::Num(n), _) => all.extend([n - n.abs() * 1e-9 - 1e-9, *n, n + n.abs() * 1e-9 + 1e-9].map(Val::Num)),
                (Val::None, _) => {}
                (v, _) => all.push(*v),
            }
        }
        match ty.map(bare) {
            Some(Ty::Bool) => all = vec![Val::Bool(true), Val::Bool(false)],
            Some(Ty::Enum(n)) if self.p.choices(n).is_some_and(|c| c.iter().all(|c| all.contains(&Val::Text(&c.name)))) => {}
            Some(Ty::Int | Ty::Float | Ty::Decimal(_)) if !all.is_empty() => {}
            _ => all.push(Val::Other),
        }
        if matches!(ty, Some(Ty::Opt(_))) {
            all.push(Val::None);
        }
        all
    }
    /// Whether both sides of a comparison are always there.
    fn never_none(&self, t: &Table, e: &Expr) -> bool {
        let sure = |e: &Expr| match &e.k {
            E::Col(c) => self.col(t, c).is_some_and(|c| !matches!(c.ty, Ty::Opt(_))),
            _ => self.is_now(e) || matches!(&e.k, E::Int(_) | E::Float(_) | E::Str(_)),
        };
        matches!(&e.k, E::Bin(_, a, b) if sure(a) && sure(b))
    }
    fn is_now(&self, e: &Expr) -> bool {
        matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(on, m, _) if m == "now" && matches!(&on.k, E::Name(n) if n == "time")))
    }
}
/// The column that this is: `.role`, or `member.role` where a route asks for it.
fn col_of(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Col(c) => Some(c),
        E::Field(on, c, _) if matches!(on.k, E::Name(_)) => Some(c),
        _ => None,
    }
}
/// Whether a part of a condition goes by one of the columns that count.
fn counts(test: &Test, e: &Expr) -> bool {
    let mut any = test.about.is_none();
    crate::walk::expr(e, &mut |e| any |= matches!((&e.k, test.about), (E::Col(c), Some(cols)) if cols.contains(&c.as_str())));
    any
}
/// What a condition goes by: which column or comparison, in the row before or after an
/// update that sets these columns, and at which moment, if it compares with the time.
fn key(atom: &Atom, e: &Expr, (sets, after, when): (&[&str], bool, usize)) -> Option<Free> {
    let text = match atom {
        Atom::Col(c, ..) => format!(".{c}"),
        Atom::Pair(text, _) | Atom::Text(text) => text.clone(),
        Atom::Fixed(_) => return None,
    };
    let (mut changed, mut now) = (false, false);
    crate::walk::expr(e, &mut |e| match &e.k {
        E::Col(_) | E::Field(..) => changed |= col_of(e).is_some_and(|c| sets.contains(&c)),
        E::Call(f, _) => now |= matches!(&f.k, E::Field(_, m, _) if m == "now"),
        _ => {}
    });
    Some((text, changed && after, if now { when } else { 0 }))
}
/// Whom a line is about, as the program says it.
pub(super) fn whom(r: &Rule) -> String {
    match &r.by {
        By::Everyone => "everyone".into(),
        By::SignedIn | By::Account(_) => "signed_in".into(),
        By::Column(c, _) => format!(".{c}{}", r.takes.as_ref().map_or(String::new(), |x| format!(" to {}", x.may.word()))),
        By::Table { name, person, .. } => format!("{name}.{person}"),
    }
}
/// Whether a condition is true if this is what it goes by.
fn holds(atom: &Atom, v: Val) -> bool {
    let sorted = |a: f64, op: &Op, b: f64| match op {
        Op::Lt => a < b,
        Op::Le => a <= b,
        Op::Gt => a > b,
        Op::Ge => a >= b,
        _ => false,
    };
    match atom {
        Atom::Fixed(yes) => *yes,
        Atom::Text(_) => v == Val::Bool(true),
        Atom::Col(_, Op::Ne, with) => !with.contains(&v),
        Atom::Col(_, op @ (Op::Eq | Op::In), with) => with.contains(&v) && !(v == Val::None && *op == Op::In),
        Atom::Col(_, op, with) => matches!((v, &with[..]), (Val::Num(a), [Val::Num(b)]) if sorted(a, op, *b)),
        // Here, `Other` is for where both are `none`.
        Atom::Pair(_, Op::Eq) => matches!(v, Val::Num(0.0) | Val::Other),
        Atom::Pair(_, Op::Ne) => !matches!(v, Val::Num(0.0) | Val::Other),
        Atom::Pair(_, op) => matches!(v, Val::Num(n) if sorted(n, op, 0.0)),
    }
}
