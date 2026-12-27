//! Who may do what with a row: its owner, and whoever a line in its table names,
//! like `read by Share.person`. A query `for user` gets a condition that says so,
//! which the database looks at together with the rest of it.
//!
//! Each source of a right is a condition of its own, on a column that has an
//! index: `owner = $1 OR id = ANY(ARRAY(SELECT paper FROM share ...))`. So Postgres
//! can go by those, or look at row after row where most of them are open to all.
//! Where the query itself says which row it is about, `EXISTS` looks up just that.

use super::*;
use crate::sql::{has_col, Params};

/// Most rows of other tables that one query may look at to know who may do it.
const MOST_ASKED: usize = 64;

/// Where a right comes from, with all names looked up.
enum Via<'p> {
    /// Also who is not signed in.
    Everyone,
    SignedIn,
    /// The person in this column.
    Person(&'p str),
    /// Whoever may do it with the row that this column points to.
    Parent(&'p str, &'p Table),
    /// The people in a column of another table, in the rows where `link` has the
    /// same as the end of this way. Each step is a column, in the row where the
    /// step before led. Without steps, `link` points to the row itself. `on` is the
    /// first of those columns, if it leads to a thing and not to a person.
    Listed { table: &'p Table, person: &'p str, link: &'p str, way: Vec<(&'p Table, &'p str)>, on: Option<&'p str> },
}
impl<'p> Via<'p> {
    /// The column with the thing that a row hangs on, if this goes by that.
    fn above(&self) -> Option<&'p str> {
        match self {
            Via::Parent(c, _) => Some(c),
            Via::Listed { on, .. } => *on,
            _ => None,
        }
    }
    fn same(&self, other: &Via) -> bool {
        match (self, other) {
            (Via::Everyone, Via::Everyone) | (Via::SignedIn, Via::SignedIn) => true,
            (Via::Person(a), Via::Person(b)) | (Via::Parent(a, _), Via::Parent(b, _)) => a == b,
            (Via::Listed { table: a, person: x, .. }, Via::Listed { table: b, person: y, .. }) => a.name == b.name && x == y,
            _ => false,
        }
    }
}
struct Line<'p> {
    rule: &'p Rule,
    via: Via<'p>,
}
/// Everyone who may do something with the rows of a table.
pub(super) struct Rights<'p> {
    own: Option<Via<'p>>,
    lines: Vec<Line<'p>>,
    /// Whether something is wrong with it, which was said already.
    broken: bool,
}
impl<'p> Rights<'p> {
    /// The lines that count for this, without those that say no more than another.
    fn that(&self, want: Want, col: Option<&str>) -> Vec<&Line<'p>> {
        let all: Vec<&Line> = self.lines.iter().filter(|l| counts(l.rule, want) && col.is_none_or(|c| l.rule.cols.iter().any(|k| k.0 == c))).collect();
        let more = |i: usize, j: usize| all[i].says_all(want) && all[i].via.same(&all[j].via) && (!all[j].says_all(want) || i < j);
        (0..all.len()).filter(|j| !(0..all.len()).any(|i| more(i, *j))).map(|i| all[i]).collect()
    }
}
impl Line<'_> {
    /// Whether no other line that goes by the same can add anything to this one.
    fn says_all(&self, want: Want) -> bool {
        // Reading takes less in the row above than changing or deleting.
        let least = !matches!(want, Want::Read) || !matches!(self.via, Via::Parent(..)) || self.rule.may.contains(&May::Read);
        self.rule.when.is_none() && least
    }
}

/// What a query wants to do.
#[derive(Clone, Copy)]
enum Want<'c> {
    /// Whatever only the owner may.
    Own,
    Read,
    /// Change all of these columns, or without a list any of them.
    Change(Option<&'c [&'c str]>),
    Add,
    Delete,
}
impl Want<'_> {
    /// What this takes in the row that a line leads to. A part of something is
    /// changed by whoever may change that.
    fn above(self, rule: &Rule) -> Want<'static> {
        if matches!(self, Want::Read) && rule.may.contains(&May::Read) { Want::Read } else { Want::Change(None) }
    }
}

/// How many people a right can be for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Crowd {
    Nobody,
    Some,
    SignedIn,
    Everyone,
}
/// That, for the rows of a table that others go by.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    own: Crowd,
    read: Crowd,
    change: Crowd,
}

/// Whether someone may, as far as the program itself says.
#[derive(Clone, Debug, PartialEq)]
pub enum Right {
    Always,
    Never,
    /// If one of these is true for the row.
    If(Vec<String>),
}
impl Right {
    fn one(test: String) -> Right {
        Right::If(vec![test])
    }
    /// One of these is enough.
    fn any(all: impl IntoIterator<Item = Right>) -> Right {
        let mut tests: Vec<String> = vec![];
        for r in all {
            match r {
                Right::Always => return r,
                Right::Never => {}
                Right::If(more) => more.into_iter().for_each(|c| if !tests.contains(&c) { tests.push(c) }),
            }
        }
        // What is in the row itself first, because that costs nothing.
        tests.sort_by_key(|c| c.contains("SELECT"));
        if tests.is_empty() { Right::Never } else { Right::If(tests) }
    }
    /// All of these are needed.
    fn all(all: impl IntoIterator<Item = Right>) -> Right {
        let mut tests: Vec<String> = vec![];
        for r in all {
            match r {
                Right::Never => return r,
                r => tests.extend(r.test().filter(|c| !tests.contains(c))),
            }
        }
        tests.sort_by_key(|c| c.contains("SELECT"));
        if tests.is_empty() { Right::Always } else { Right::one(tests.join(" AND ")) }
    }
    /// The SQL, if there is anything left for the database to look at. It can
    /// stand next to an AND.
    pub fn test(self) -> Option<String> {
        match self {
            Right::Always => None,
            Right::Never => Some("false".into()),
            Right::If(all) if all.len() == 1 => all.into_iter().next(),
            Right::If(all) => Some(format!("({})", all.join(" OR "))),
        }
    }
}

/// How SQL calls the columns of a row, and what a query says about them itself.
#[derive(Clone, Default)]
pub struct At {
    /// What stands before a column, like `"paper".`.
    of: String,
    /// Columns that have to be equal to a value, or that a new row gets.
    known: Vec<(String, String)>,
    /// Those with the person who asks, and those with a row that was added just before.
    me: Vec<String>,
    made: Vec<String>,
    /// In a new row, those that say what it hangs on, unless that is `none`.
    set: Vec<String>,
    /// Whether there is only one such row.
    one: bool,
}
impl At {
    /// A row of the table that the query itself is about.
    pub fn table(t: &Table) -> At {
        At { of: format!("\"{}\".", table_name(&t.name)), ..At::default() }
    }
    pub fn col(&self, c: &str) -> String {
        self.known.iter().find(|k| k.0 == c).map_or_else(|| format!("{}\"{c}\"", self.of), |k| k.1.clone())
    }
    /// Whether this column has just one value in all of the query.
    fn single(&self, c: &str) -> bool {
        self.one || self.known.iter().any(|k| k.0 == c)
    }
}
/// The row that a query is about: as it is, and as it gets if it is new, or if it
/// hangs on something else then.
struct Rows {
    old: Option<At>,
    new: Option<At>,
}

/// Who asks, and for what.
pub struct Asks {
    /// The type and the Rust of their id. `None` for everyone.
    who: Option<(Ty, String)>,
    /// What they are called in the program.
    name: String,
    to: May,
    /// What the query does, like `update`.
    op: String,
}
/// Where a right comes from, what the line asks next to that, and what it takes in
/// the row that it leads to.
#[derive(Clone, Copy)]
struct Source<'a, 'p> {
    via: &'a Via<'p>,
    when: Option<&'p Expr>,
    up: Want<'a>,
}
impl Asks {
    /// The SQL for their id.
    fn me(&self, ps: &mut Params) -> Option<String> {
        self.who.as_ref().map(|(ty, code)| ps.again(ty, code))
    }
}

/// The columns that an update sets.
fn sets(q: &Query) -> Vec<&str> {
    q.fields.iter().map(|f| f.0.as_str()).chain(q.paths.iter().map(|p| p.names[0].0.as_str())).collect()
}

impl<'p> Gen<'p> {
    /// Whether it says who may do what with the rows of a table.
    pub(crate) fn guarded(&self, t: &Table) -> bool {
        t.owner.is_some() || !t.rules.is_empty()
    }

    // ---- the lines in a table -----------------------------------------------

    /// Looks up the names in what the tables say about owners and others.
    pub(super) fn who_may(&mut self) {
        let tables: Vec<&'p Table> = self.p.tables.iter().filter(|t| t.stored).collect();
        // Who may read a row must not depend on whether they may read it.
        let places: HashMap<&str, usize> = tables.iter().enumerate().rev().map(|(i, t)| (t.name.as_str(), i)).collect();
        let leads = |t: &Table, c: &str| match self.col(t, c).map(|c| bare(&c.ty)) {
            Some(Ty::Id(to)) if to != "User" => places.get(to.as_str()).copied(),
            _ => None,
        };
        let up: Vec<Vec<usize>> = tables.iter().map(|t| {
            let by = t.rules.iter().filter_map(|r| if let By::Column(c, _) = &r.by { Some(c) } else { None });
            t.owner.iter().map(|o| &o.0).chain(by).filter_map(|c| leads(t, c)).collect()
        }).collect();
        let order = callees_first(&up);
        let round: HashSet<usize> = circles(&up, &order).into_iter().collect();
        for (i, t) in tables.iter().enumerate() {
            if t.name == "User" {
                if let Some(r) = t.rules.first() {
                    self.err("OP301", "An account belongs to the person it is for, so this table has no lines about others.", r.s).help =
                        Some("Take it out. A query that needs the account of someone else says `User any_owner`.".into());
                }
                continue;
            }
            if let (Some(s), Some(_)) = (t.nobody, t.rules.first()) {
                let d = self.err("OP301", "`owned by nobody` leaves it to each route who may do what, and the lines in this table say it.", s);
                (d.help, d.edit) = (Some("Leave it out.".into()), Some((s, String::new())));
            }
            let before = self.diags.len();
            let own = t.owner.as_ref().and_then(|(o, s)| self.owner(t, o, *s, round.contains(&i)));
            let mut lines = vec![];
            for r in &t.rules {
                self.changes(t, r);
                let via = self.via(t, r, round.contains(&i));
                let of = if let Some(Via::Listed { table, .. }) = &via { table } else { t };
                if let Some(e) = &r.when {
                    self.fixed_test(of, e);
                }
                lines.extend(via.map(|via| Line { rule: r, via }));
            }
            if self.guarded(t) {
                self.rights.insert(&t.name, Rc::new(Rights { own, lines, broken: self.diags.len() > before }));
            }
        }
        for i in order {
            if let Some(r) = self.rights.get(tables[i].name.as_str()).cloned() {
                let [own, read, change] = [Want::Own, Want::Read, Want::Change(None)].map(|w| self.reach_of(&r, w));
                self.reach.insert(&tables[i].name, Reach { own, read, change });
            }
        }
        for r in self.rights.clone().into_values() {
            r.lines.iter().for_each(|l| self.climbs(l));
        }
    }
    /// Refuses that people in a list can let themselves do more there: by changing
    /// what decides about them, or by adding a row in which they choose that. Such a
    /// line has to say how far that goes, with a condition about the same column.
    fn climbs(&mut self, l: &Line<'p>) {
        let Via::Listed { table, person, .. } = &l.via else { return };
        let to_person = |c: &str| self.leads(table, c).is_some_and(|t| t.name == "User");
        // The columns in the condition of a line.
        let cols = |r: &'p Rule| {
            let mut all: Vec<&'p str> = vec![];
            if let Some(e) = &r.when {
                crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { all.push(c) });
            }
            all
        };
        // Lines for people who can be anyone. Of those who are in there already, a
        // condition says which ones decide.
        let loose = table.rules.iter().filter(|r| match &r.by {
            By::Everyone | By::SignedIn => true,
            By::Column(c, _) => to_person(c),
            By::Table { name, person: p, .. } => r.when.is_none() && *name == table.name && p == person,
        });
        let loose: Vec<(&'p Rule, Vec<&'p str>)> = loose.map(|r| (r, cols(r))).collect();
        // What has to be true before they can change that decides as well.
        let mut used = cols(l.rule);
        let gate = |used: &[&'p str]| loose.iter().filter(|(r, _)| r.cols.iter().any(|c| used.contains(&c.0.as_str()))).flat_map(|l| &l.1).find(|c| !used.contains(c)).copied();
        while let Some(c) = gate(&used) {
            used.push(c);
        }
        // How people can put themselves in there, and what each line keeps from them.
        let joins: Vec<&Vec<&str>> = loose.iter().filter(|(r, _)| r.may.contains(&May::Add) && !matches!(r.by, By::Table { .. })).map(|l| &l.1).collect();
        let src = self.src;
        let text = |e: &Expr| one_line(src, &self.p.comments, e.s);
        let have = l.rule.when.as_ref().map_or(".admin".into(), text);
        let they = format!("by {}.{person} where {have}", table.name);
        let mut found = vec![];
        for (r, named) in &loose {
            // Someone can give their own place to somebody else, and accept what others
            // have asked them for, but not what they have asked for themselves.
            let own = matches!(&r.by, By::Column(c, _) if c == person);
            let theirs = |c: &str| (used.contains(&c) || !own && c == *person) && !named.contains(&c);
            let again = |c: &str| used.contains(&c) && joins.iter().any(|kept| !kept.iter().any(|k| *k != c && named.contains(k)));
            if let Some((c, s)) = r.cols.iter().find(|c| theirs(&c.0)) {
                found.push((*s, c.as_str(), "change it themselves".to_string(), format!("Leave `.{c}` out of this line, or say who may, like `change .{c} {they}`.")));
            } else if let Some((c, s)) = r.cols.iter().find(|c| again(&c.0)) {
                let help = format!("Let others decide one of the two: who gets in there, like `add {they}`, or who may change this, like `change .{c} {they}`.");
                found.push((*s, c.as_str(), "change it after they have added themselves".to_string(), help));
            }
            // Whoever adds a row with themselves in one column can be in the others too.
            let open = |e: &'p Expr| crate::walk::row(Op::Or, e).into_iter().any(|e| {
                let mut free = true;
                crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { free &= !named.contains(&c.as_str()) });
                free
            });
            let when = l.rule.when.as_ref().filter(|e| r.may.contains(&May::Add) && open(e));
            let (Some(when), Some(c)) = (when, used.iter().find(|c| !named.contains(c))) else { continue };
            let not = match &when.k {
                E::Col(_) => format!("not {have}"),
                E::Not(e) => text(e),
                _ => format!("not ({have})"),
            };
            let who = match &r.by {
                By::Everyone => "everyone".into(),
                By::SignedIn => "signed_in".into(),
                By::Column(c, _) => format!(".{c}"),
                By::Table { name, person, .. } => format!("{name}.{person}"),
            };
            let and = if r.when.is_some() { " and ..." } else { "" };
            let help = format!("Say what they cannot choose, like `add by {who} where {not}{and}`. Or say who may add one, like `add {they}`.");
            found.push((r.s, *c, format!("add themselves with any `.{c}`"), help));
        }
        for (s, c, can, help) in found {
            self.err("OP301", format!("`.{c}` decides what people in {} may do, and with this line they can {can}.", table.name), s).help = Some(help);
        }
    }
    /// What `owned by` leads to: a person, or a row that belongs to one.
    fn owner(&mut self, t: &'p Table, o: &'p str, s: Span, round: bool) -> Option<Via<'p>> {
        let ty = self.col(t, o).map(|c| &c.ty);
        let to = match ty {
            Some(Ty::Id(to)) if to == "User" => return Some(Via::Person(o)),
            Some(Ty::Id(to)) => self.table(to).filter(|t| t.stored)?,
            Some(Ty::Opt(of)) if matches!(**of, Ty::Id(_)) => {
                self.err("OP301", format!("`{o}` may be `none`, and then the row would belong to nobody."), s).help = Some("Leave out the `?` after its type.".into());
                return None;
            }
            _ => {
                self.err("OP301", format!("`owned by {o}` needs a column `{o}: Id<User>`."), s).help =
                    Some("Or one that points to a row that belongs to someone, like `table Photo owned by album { album: Id<Album> cascade ... }`.".into());
                return None;
            }
        };
        if round {
            self.err("OP301", format!("Whose the rows of {} are leads back to {} itself.", t.name, t.name), s).help = Some("Give each row the person that it belongs to, or one thing that all of them belong to.".into());
            return None;
        }
        if !self.guarded(to) {
            self.err("OP301", format!("`owned by {o}` says nothing here, because {} does not say whose its own rows are.", to.name), s).help =
                Some(format!("Say it there first, like `table {} owned by ...`.", to.name));
            return None;
        }
        Some(Via::Parent(o, to))
    }
    /// Refuses columns that no line can let others change.
    fn changes(&mut self, t: &'p Table, r: &'p Rule) {
        for (c, s) in &r.cols {
            if c == "id" {
                self.err("OP301", "Nobody can change `id`.", *s);
            } else if t.owner.as_ref().is_some_and(|o| o.0 == *c) {
                self.err("OP301", format!("`.{c}` says whose the row is, so whoever may change that can take it."), *s).help = Some("Leave it out.".into());
            } else {
                self.column(t, c, *s);
            }
        }
    }
    /// Who a line is about.
    fn via(&mut self, t: &'p Table, r: &'p Rule, round: bool) -> Option<Via<'p>> {
        match &r.by {
            By::Everyone => Some(Via::Everyone),
            By::SignedIn => Some(Via::SignedIn),
            By::Column(c, s) => {
                let to = match self.column(t, c, *s) {
                    Ty::Err => return None,
                    Ty::Id(_) if c == "id" => None,
                    ty => match bare(&ty) {
                        Ty::Id(to) if to == "User" => return Some(Via::Person(c)),
                        Ty::Id(to) => self.table(to).filter(|t| t.stored),
                        _ => None,
                    },
                };
                let Some(to) = to else {
                    self.err("OP301", format!("`.{c}` does not lead to a person."), *s).help =
                        Some("Name a column with a person, like `author: Id<User>`, or one that points to a table that says who may do what.".into());
                    return None;
                };
                if round {
                    self.err("OP301", format!("Who may do what with the rows of {} leads back to {} itself.", t.name, t.name), *s).help =
                        Some("Give each row the one thing that all of them belong to, and go by that.".into());
                    return None;
                }
                if !self.guarded(to) {
                    self.err("OP301", format!("`.{c}` points to {}, which does not say who may do what with its rows.", to.name), *s).help =
                        Some(format!("Say it there, like `table {} owned by ...`. Or write `by everyone` here.", to.name));
                    return None;
                }
                Some(Via::Parent(c, to))
            }
            By::Table { name, s, person, ps } => self.listed(t, r, (name, *s), (person, *ps)),
        }
    }
    /// How a table with people in it, like `Share`, belongs to the rows of `t`.
    fn listed(&mut self, t: &'p Table, r: &'p Rule, (name, s): (&'p str, Span), (person, ps): (&'p str, Span)) -> Option<Via<'p>> {
        let Some(l) = self.table(name).filter(|l| l.stored) else {
            let known = self.others(self.p.tables.iter().filter(|t| t.stored).map(|t| &t.name));
            self.unknown("OP101", "table", name, s, &known);
            return None;
        };
        let is = self.column(l, person, ps);
        if is == Ty::Err {
            return None;
        }
        if *bare(&is) != Ty::Id("User".into()) || person == "id" {
            let known = people(l);
            self.err("OP301", format!("`{name}.{person}` is not a person."), ps).help =
                Some(if known.is_empty() { "Name a column that is an `Id<User>`.".into() } else { format!("Name the column that points to the person: {known}.") });
            return None;
        }
        // The nearest thing that both belong to: this row itself, what one of its
        // columns points to, or what that points to.
        let to = |c: &'p Column| if let Ty::Id(to) = bare(&c.ty) { Some(to.as_str()) } else { None };
        let links: Vec<(&'p str, &'p str)> = l.cols.iter().filter(|c| c.name != person).filter_map(|c| Some((c.name.as_str(), to(c)?))).collect();
        let mut found: Vec<(&'p str, Vec<(&'p Table, &'p str)>)> = match &l.owner {
            // In the list itself, that is what the row is in there for.
            Some((o, _)) if l.name == t.name && links.iter().any(|k| k.0 == o) => vec![(o, vec![(t, o)])],
            _ => links.iter().filter(|k| k.1 == t.name).map(|k| (k.0, vec![])).collect(),
        };
        let (mut ways, mut seen) = (vec![(t, vec![])], HashSet::from([t.name.as_str()]));
        while found.is_empty() && !ways.is_empty() {
            let mut next = vec![];
            for (at, way) in ways {
                for c in &at.cols {
                    let Some(end) = to(c) else { continue };
                    let mut way: Vec<(&'p Table, &'p str)> = way.clone();
                    way.push((at, c.name.as_str()));
                    found.extend(links.iter().filter(|k| k.1 == end).map(|k| (k.0, way.clone())));
                    if let Some(end) = self.table(end).filter(|end| end.name != "User" && seen.insert(&end.name)) {
                        next.push((end, way));
                    }
                }
            }
            ways = next;
        }
        let [(link, way)] = &found[..] else {
            match &found[..] {
                [] => {
                    let to = table_name(&t.name);
                    self.err("OP301", format!("Nothing says which {} a row of {name} is about.", t.name), s).help =
                        Some(format!("Give {name} a column that points to it, like `{to}: Id<{}> cascade`, or to something that {} points to as well.", t.name, t.name));
                }
                all => {
                    let mut ways: Vec<String> = all.iter().map(|(link, way)| {
                        let way: Vec<_> = way.iter().map(|w| format!(".{}", w.1)).collect();
                        format!("`{name}.{link}` with `{}`", if way.is_empty() { ".id".into() } else { way.concat() })
                    }).collect();
                    let last = ways.pop().unwrap_or_default();
                    self.err("OP301", format!("A row of {name} could be about this {} in more than one way: {} or {last}.", t.name, ways.join(", ")), s).help =
                        Some("Give it one column that both have, or go by a column of this table: `read by .project`.".into());
                }
            }
            return None;
        };
        // Whoever can add a row there gets in, so that is up to who has the thing
        // that it is about.
        if l.owner.as_ref().is_none_or(|o| o.0 != *link) {
            let why = match &l.owner {
                Some((o, _)) if self.leads(l, o).is_some_and(|to| to.name != "User") => format!("whoever has its `{o}` decides that"),
                Some(_) => "whoever adds one owns it".into(),
                None => "nothing says whose that list is".into(),
            };
            self.err("OP301", format!("With a row in {name} people get in here, and {why}. So they could let themselves in."), s).help =
                Some(format!("Write `table {name} owned by {link}`. Then whoever has that decides who is in there."));
            return None;
        }
        if way.is_empty() && r.may.contains(&May::Add) {
            self.err("OP301", format!("Nobody can be in {name} for a row that is not there yet."), s).help = Some("Leave out `add`. A new row belongs to who adds it.".into());
            return None;
        }
        let on = way.first().map(|w| w.1).filter(|c| self.leads(t, c).is_some_and(|to| to.name != "User"));
        Some(Via::Listed { table: l, person, link, way: way.clone(), on })
    }
    /// Checks the condition of a line. It has to mean the same in every query, so it
    /// has no names of the program in it.
    fn fixed_test(&mut self, t: &'p Table, e: &'p Expr) {
        if let Some(s) = not_fixed(self.p, e) {
            self.err("OP301", "This line has to mean the same for everyone who asks, so it only compares columns with fixed values.", s).help =
                Some("Like `where .published`, `where .role == Role.Admin` or `where .ends > time.now()`. A column with a person comes after `by`: `read by .author`.".into());
            return;
        }
        let (used, place) = (self.used.clone(), self.place.take());
        self.truth(t, e, &mut Params::default(), false);
        (self.used, self.place) = (used, place);
    }

    // ---- what a query asks --------------------------------------------------

    /// Checks that a query says for whom it is, or that it limits itself to what
    /// belongs to the person who asks. Gives who that is, if it says so.
    pub(crate) fn asked(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span) -> Option<Asks> {
        // An account belongs to the person it is for, and creating one crosses
        // nothing.
        let account = t.name == "User";
        let rights = self.rights.get(t.name.as_str()).cloned();
        if let Some(w) = &q.whom {
            return if let Some(a) = q.any_owner {
                let d = self.err("OP301", "`any_owner` finds the rows of everyone, and `for` only those that someone may see or change.", a);
                (d.help, d.edit) = (Some("Keep one of them.".into()), Some((a, String::new())));
                None
            } else if account {
                self.err("OP301", "An account belongs to the person it is for, so nobody else may do something with it.", w.s).help =
                    Some("Write `where .id == user.id` for their own, or `User any_owner` for the account of someone else.".into());
                None
            } else if rights.is_none() {
                // No edit: whoever wrote this meant to limit it.
                self.err("OP301", format!("{} does not say who may do what with its rows, so this means nothing.", t.name), w.s).help =
                    Some("Say it in the table, like `read by everyone`. Or leave this out.".into());
                None
            } else {
                self.asks(op, t, q, w).filter(|_| rights.is_some_and(|r| !r.broken))
            };
        }
        if rights.as_ref().is_some_and(|r| r.broken) {
            return None;
        }
        if rights.is_none() && !account {
            if let Some(a) = q.any_owner {
                let d = self.err("OP301", format!("{} has no owner, so `any_owner` means nothing.", t.name), a);
                d.edit = Some((a, String::new()));
            }
            return None;
        }
        let owner = match rights.as_ref().map(|r| &r.own) {
            None => Some("id"),
            Some(Some(Via::Person(o))) => Some(*o),
            _ => None,
        };
        let (insert, cols) = (op == "insert", sets(q));
        // Whoever is in one of these columns may do this with all of the row.
        let all = |l: &&Line| l.rule.when.is_none() && counts(l.rule, wants(op, None, &cols)) && (op != "update" || cols.iter().all(|c| l.rule.cols.iter().any(|k| k.0 == *c)));
        let others = rights.iter().flat_map(|r| r.lines.iter().filter(all)).filter_map(|l| if let Via::Person(c) = l.via { Some(c) } else { None });
        let people: Vec<&str> = owner.into_iter().chain(others).collect();
        let taken = op == "update" && owner.is_some_and(|o| q.fields.iter().any(|f| f.0 == o && !self.is_me(&f.2)));
        let theirs = match insert {
            true => account || people.iter().any(|c| q.fields.iter().any(|f| f.0 == *c && self.is_me(&f.2)))
                // For a part of something, only that counts.
                || owner.is_none() && rights.as_ref().is_some_and(|r| r.own.is_some()) || self.starts(t),
            false => !taken && people.iter().any(|c| q.filter.as_ref().is_some_and(|f| self.mine(c, f))),
        };
        // Rows that it is added to, or moved to, and that may not be theirs.
        let above = if insert || op == "update" { self.above(t) } else { vec![] };
        let loose = above.into_iter().find(|c| q.fields.iter().any(|f| f.0 == *c && !self.made_here(&f.2) && !matches!(f.2.k, E::None)));
        match q.any_owner {
            Some(a) if theirs && loose.is_none() => {
                let d = self.err("OP301", "`any_owner` is not needed here.", a);
                d.edit = Some((a, String::new()));
            }
            None if !theirs || loose.is_some() => self.nobody_asks(op, t, q, s, owner, loose.filter(|_| theirs)),
            _ => {}
        }
        None
    }
    /// Says that a query on rows that belong to someone does not ask who may do
    /// that. `owner` is the column with that person, and `to` the one with what a
    /// row is added to.
    fn nobody_asks(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span, owner: Option<&str>, to: Option<&str>) {
        // Whoever is signed in here, if there is no doubt about who that is.
        let of = |ty: &Ty| {
            let mut all: Vec<&str> = self.names.all.iter().filter(|n| n.1.ty == *ty).map(|n| n.0).collect();
            all.dedup();
            all
        };
        let all = Some(of(&Ty::SignedIn)).filter(|l| !l.is_empty()).unwrap_or_else(|| of(&opt(Ty::SignedIn)));
        let everyone = all.is_empty() && self.rights.get(t.name.as_str()).is_some_and(|r| self.reach_of(r, wants(op, None, &sets(q))) == Crowd::Everyone);
        let user = match all[..] {
            [one] => one,
            _ if everyone => "everyone",
            _ => "user",
        };
        // Whatever the table lets them do, it is less than what this asks for now.
        let edit = (all.len() == 1 || everyone).then(|| ((q.ts.1, q.ts.1), format!(" for {user}")));
        let name = &t.name;
        if let Some(c) = to {
            let to = self.leads(t, c).map_or(String::new(), |t| an(&t.name));
            let what = if op == "insert" { "adds a row to" } else { "moves a row to" };
            let d = self.err("OP301", format!("This {what} {to} in `{c}` without asking whether `{user}` may do that."), s);
            (d.help, d.edit) = (Some(format!("Write `{name} for {user}`. Then it only happens if they may.")), edit);
            return;
        }
        let account = name == "User";
        let whose = match owner {
            _ if account => "User rows belong to the person they are for".to_string(),
            Some(o) => format!("{name} rows belong to `{o}`"),
            None => format!("The table {name} says who may do what with its rows"),
        };
        let crosses = format!("`{name} any_owner` if this is meant to cross accounts.");
        let nobody = op == "insert" && self.rights.get(name.as_str()).is_some_and(|r| self.reach_of(r, Want::Add) == Crowd::Nobody);
        let (fits, mut help) = match owner {
            Some(o) if op == "insert" => (false, format!("Set `{o}: {user}.id`, or write {crosses}")),
            None if nobody => (false, format!("Say in the table who may add one, like `add by .{}`, and write `{name} for {user}`. Or write {crosses}", person(t))),
            Some(o) if account => (false, format!("Add `.{o} == {user}.id`, or write {crosses}")),
            Some(o) if !everyone && !t.rules.is_empty() => (true, format!("Write `{name} for {user}` for all that the table lets them do. Add `.{o} == {user}.id` for only their own, or write {crosses}")),
            _ => (true, format!("Write `{name} for {user}`, or {crosses}")),
        };
        if fits && t.rules.is_empty() {
            help += " If others may do this too, say who in the table, like `read by everyone where .published`.";
        }
        if all.is_empty() && !everyone {
            help += " The name comes from `access signed_in(user)`, or from a parameter `user: SignedIn`.";
        }
        // Rows with a name say it where they got that, once for all queries.
        let s = if q.named.is_empty() { s } else { q.ts };
        let d = self.err("OP301", format!("{whose}, but this does not {}.", if everyone { "say for whom it is" } else { "limit itself to the signed-in user" }), s);
        (d.help, d.edit) = (Some(help), edit.filter(|_| fits));
    }
    /// Whether `e` is the id of a row that was added a moment ago. Whoever added
    /// that may also add what belongs to it.
    fn made_here(&self, e: &Expr) -> bool {
        matches!(&e.k, E::Field(b, n, _) if n == "id" && matches!(&b.k, E::Name(n) if self.names.find(n).is_some_and(|v| v.made)))
    }
    /// The columns with what a row hangs on, because who may do what goes by those.
    fn above(&self, t: &Table) -> Vec<&'p str> {
        let Some(r) = self.rights.get(t.name.as_str()) else { return vec![] };
        let mut all: Vec<&'p str> = r.own.iter().chain(r.lines.iter().map(|l| &l.via)).filter_map(Via::above).collect();
        all.sort_unstable();
        all.dedup();
        all
    }
    /// The table that a column points to.
    fn leads(&self, t: &Table, c: &str) -> Option<&'p Table> {
        match self.col(t, c).map(|c| bare(&c.ty)) {
            Some(Ty::Id(to)) => self.table(to).filter(|t| t.stored),
            _ => None,
        }
    }
    /// Whether adding a row takes no right: nothing that it belongs to is there
    /// before it, and there is nobody in it, like in a new team.
    fn starts(&self, t: &Table) -> bool {
        let free = |r: &Rights| r.own.is_none() && r.lines.iter().all(|l| !l.rule.may.contains(&May::Add));
        self.rights.get(t.name.as_str()).is_some_and(|r| free(r)) && self.above(t).is_empty() && people(t).is_empty()
    }

    /// Checks `for user to change`, and whether anyone could get anything by it.
    fn asks(&mut self, op: &str, t: &'p Table, q: &'p Query, w: &'p Whom) -> Option<Asks> {
        let mut asks = Asks { who: None, name: "everyone".into(), to: May::Read, op: op.into() };
        if let Some(Expr { k: E::Name(n), s }) = &w.who {
            let Some(v) = self.find(n).cloned() else {
                self.missing_name(n, *s);
                let there = self.names.all.iter().any(|n| *bare(&n.1.ty) == Ty::SignedIn);
                if let Some(d) = self.diags.last_mut().filter(|d| !there && d.span == *s && d.edit.is_none()) {
                    d.help = Some("Take the name from `access signed_in(user)` or `access public(user)`. A function gets it as `user: SignedIn`.".into());
                }
                return None;
            };
            asks.name = n.clone();
            asks.who = Some(match v.ty {
                Ty::SignedIn => (Ty::Id("User".into()), format!("{}.c_id", v.code)),
                Ty::Opt(of) if *of == Ty::SignedIn => (opt(Ty::Id("User".into())), format!("{}.map(|u| u.c_id)", v.code)),
                Ty::Err => return None,
                ty => {
                    self.err("OP301", format!("`for` takes whoever is signed in, and `{n}` is {}.", show(&ty)), *s).help =
                        Some("Take the name from `access signed_in(user)` or `access public(user)`. A function gets it as `user: SignedIn`.".into());
                    return None;
                }
            });
        }
        let does = match op {
            "insert" => Some(May::Add),
            "update" => Some(May::Change),
            "delete" => Some(May::Delete),
            _ => None,
        };
        if let Some((to, s)) = w.to {
            let cut = Some((s, String::new()));
            match (does, to) {
                // Other queries on these rows ask for it.
                (Some(m), to) if !q.named.is_empty() && m == to => {}
                (Some(m), to) if !q.named.is_empty() => {
                    let name = &q.named[0].0;
                    self.err("OP301", format!("`db.{op}` asks whether they may {} a row, and `{name}` is about what they may {}.", m.word(), to.word()), s).help =
                        Some("Leave out the `to`, or write which rows these are in the query itself.".into());
                }
                (Some(_), _) => {
                    let d = self.err("OP301", format!("`db.{op}` always asks whether they may do that."), s);
                    (d.help, d.edit) = (Some("Leave out the `to`.".into()), cut);
                }
                (None, May::Read) => {
                    let d = self.err("OP301", "Whether they may read it is what this asks without `to`.", s);
                    (d.help, d.edit) = (Some("Leave it out.".into()), cut);
                }
                (None, May::Add) => {
                    self.err("OP301", "This looks for rows that are there, and nobody adds those.", s).help =
                        Some("Ask for the row that a new one would belong to: `db.one(Album for user to change where .id == id)`.".into());
                }
                (None, to) => asks.to = to,
            }
        }
        asks.to = does.unwrap_or(asks.to);
        let (cols, everyone) = (sets(q), asks.who.is_none());
        if op == "update" && !self.mixed(t, &cols, w, everyone) {
            return None;
        }
        // Whose a row is, when that is someone else.
        let r = self.rights.get(t.name.as_str()).cloned()?;
        let other = match &r.own {
            Some(Via::Person(o)) if does.is_some() => q.fields.iter().find(|f| f.0 == *o && !self.is_me(&f.2)),
            _ => None,
        };
        let adds = r.lines.iter().any(|l| l.rule.may.contains(&May::Add));
        match other {
            Some(f) if op == "update" => {
                self.err("OP301", format!("`{}` says whose the row is, and nobody can give theirs to someone else like this.", f.0), f.1).help =
                    Some(format!("If the owner may do that, write `{} any_owner where ... and .{} == {}.id`.", t.name, f.0, if everyone { "user" } else { &asks.name }));
                return None;
            }
            Some(f) if !adds && !everyone => {
                self.err("OP301", format!("This row would belong to someone else, and no line in {} lets anyone add one for others.", t.name), f.1).help =
                    Some(format!("Set `{}: {}.id`. Or say in the table who may, like `add by .sender`.", f.0, asks.name));
                return None;
            }
            _ => {}
        }
        let want = wants(op, w.to.map(|t| t.0), &cols);
        let least = if everyone { Crowd::Everyone } else { Crowd::Some };
        if !(asks.to == May::Add && self.starts(t)) && self.reach_of(&r, want) < least {
            let (whom, word) = (if everyone { "everyone" } else { "anyone" }, asks.to.word());
            let what = if asks.to == May::Add { "one".into() } else { an(&t.name) };
            let line = if asks.to == May::Change { format!("change .{} by", cols.first().unwrap_or(&"title")) } else { format!("{word} by") };
            let help = match everyone {
                true => format!("Say it there, like `{line} everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`."),
                false => format!("Say who may, like `{line} Member.person`, `{line} .{}` or `{line} signed_in`.", person(t)),
            };
            self.err("OP301", format!("No line in {} lets {whom} {word} {what}.", t.name), w.s).help = Some(help);
            return None;
        }
        // Nobody adds something to what they cannot see.
        let sees = |to: &Table| self.reach.get(to.name.as_str()).is_some_and(|r| r.read == Crowd::Everyone);
        let must = |c: &&str| self.col(t, c).is_some_and(|c| !matches!(c.ty, Ty::Opt(_))) && !q.fields.iter().any(|f| f.0 == **c && self.made_here(&f.2));
        let hidden = if everyone && op == "insert" { self.above(t).into_iter().filter(must).find_map(|c| Some((c, self.leads(t, c).filter(|to| !sees(to))?))) } else { None };
        if let Some((c, to)) = hidden {
            self.err("OP301", format!("This never works, because not everyone may read the {} in `{c}`, and nobody can add something to what they cannot see.", to.name), w.s).help =
                Some(format!("Say in {} who may read it, like `read by everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`.", to.name));
            return None;
        }
        Some(asks)
    }
    /// Refuses an update of some columns that others may change, and some that
    /// they may not. It would only work for the owner, and nobody would notice.
    fn mixed(&mut self, t: &'p Table, cols: &[&str], w: &Whom, everyone: bool) -> bool {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return true };
        let may = |c: &&&str| r.that(Want::Change(None), Some(c)).iter().any(|l| !everyone || self.crowd(l, Want::Change(None)) == Crowd::Everyone);
        let (can, cannot): (Vec<&str>, Vec<&str>) = cols.iter().partition(may);
        let (Some(can), Some(cannot)) = (can.first(), cannot.first()) else { return true };
        let only = if r.own.is_some() && !everyone { "this only works for the owner" } else { "this never works" };
        let help = match &r.own {
            Some(Via::Person(o)) if !everyone => format!("Add `.{cannot}` to that line in the table. Or if only the owner may do this, write `.{o} == user.id` in the `where`, without `for`."),
            _ => format!("Add `.{cannot}` to that line in the table, or change it in an update of its own."),
        };
        self.err("OP301", format!("A line in {} lets others change `.{can}`, but none lets them change `.{cannot}`, so {only}.", t.name), w.s).help = Some(help);
        false
    }
    /// How many people a line can be about.
    fn crowd(&self, l: &Line, want: Want) -> Crowd {
        match &l.via {
            Via::Everyone => Crowd::Everyone,
            Via::SignedIn => Crowd::SignedIn,
            Via::Parent(_, to) => self.reach.get(to.name.as_str()).map_or(Crowd::Nobody, |r| if matches!(want.above(l.rule), Want::Read) { r.read } else { r.change }),
            _ => Crowd::Some,
        }
    }
    /// How many people may do this with some rows of a table.
    fn reach_of(&self, r: &Rights, want: Want) -> Crowd {
        let own = match &r.own {
            Some(Via::Parent(_, to)) => self.reach.get(to.name.as_str()).map_or(Crowd::Nobody, |r| r.own),
            Some(_) => Crowd::Some,
            None => Crowd::Nobody,
        };
        let most = |col: Option<&str>| r.that(want, col).iter().map(|l| self.crowd(l, want)).max().unwrap_or(Crowd::Nobody);
        own.max(match want {
            Want::Own => Crowd::Nobody,
            Want::Change(Some(cols)) => cols.iter().map(|c| most(Some(c))).min().unwrap_or(Crowd::Nobody),
            _ => most(None),
        })
    }
    /// The conditions of the lines that let more or less everyone do this, or
    /// `None` if there are none. Then the right itself says where the rows are, and
    /// an index finds them by that. Where all rows can be such, it is an empty one.
    pub(super) fn open_to_all(&self, op: &str, t: &Table, q: &Query) -> Option<Vec<Option<&'p Expr>>> {
        let (w, r) = (q.whom.as_ref()?, self.rights.get(t.name.as_str())?);
        let cols = sets(q);
        let want = wants(op, w.to.map(|t| t.0), &cols);
        if self.reach_of(r, want) < Crowd::SignedIn {
            return None;
        }
        let open: Vec<_> = r.that(want, None).into_iter().filter(|l| self.crowd(l, want) >= Crowd::SignedIn).map(|l| l.rule.when.as_ref().filter(|_| l.via.above().is_none())).collect();
        Some(if open.iter().any(Option::is_none) { vec![None] } else { open })
    }

    // ---- the condition for the database -------------------------------------

    /// What the query says about the columns that a right can go by.
    fn row_of(&mut self, t: &'p Table, q: &'p Query, asks: &Asks, ps: &mut Params) -> At {
        let mut at = At::table(t);
        let mut same: HashSet<&str> = HashSet::new();
        for e in q.filter.iter().flat_map(|e| crate::walk::row(Op::And, e)) {
            let E::Bin(Op::Eq, a, b) = &e.k else { continue };
            let (c, e) = match (&a.k, &b.k) {
                (E::Col(c), _) if !has_col(b) => (c, &**b),
                (_, E::Col(c)) if !has_col(a) => (c, &**a),
                _ => continue,
            };
            same.insert(c);
            if self.is_who(e, asks) {
                at.me.push(c.clone());
            }
            let id = if c == "id" { Some(Ty::Id(t.name.clone())) } else { self.col(t, c).map(|c| bare(&c.ty).clone()).filter(|t| matches!(t, Ty::Id(_))) };
            if let (Some(id), Some(_)) = (id, flow::spelled(e)) {
                let (ty, code) = self.quiet(|g| g.expr(e, Some(&id)));
                // The database works out what is the same for all rows only once.
                if let Some(sql) = ps.find(&id, &code).filter(|_| ty == id) {
                    at.known.push((c.clone(), sql));
                }
            }
        }
        at.one = same.iter().any(|c| *c == "id" || self.col(t, c).is_some_and(|c| c.unique)) || t.uniques.iter().any(|l| l.iter().all(|c| same.contains(c.0.as_str())));
        at
    }
    /// Whether `e` is the id of whoever asks.
    fn is_who(&mut self, e: &'p Expr, asks: &Asks) -> bool {
        matches!(&e.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if *n == asks.name)) && self.is_me(e)
    }
    /// What a query needs next to its `where`, so that it only finds what whoever
    /// asks may see or change. `new` has the SQL for what the columns get.
    pub(crate) fn right(&mut self, t: &'p Table, q: &'p Query, s: Span, asks: &Asks, new: &[(&String, String)], ps: &mut Params) -> Right {
        let op = asks.op.as_str();
        if op == "insert" && self.starts(t) {
            return Right::Always;
        }
        let cols = sets(q);
        let moves = op == "insert" || op == "update" && self.above(t).iter().any(|c| cols.contains(c));
        let rows = Rows { old: (op != "insert").then(|| self.row_of(t, q, asks, ps)), new: moves.then(|| self.new_row(t, q, asks, new)) };
        let may = self.allowed(t, wants(op, Some(asks.to), &cols), &rows, asks, ps);
        if ps.tables() > MOST_ASKED {
            self.err("OP301", format!("To know who may do this, the database would look at more than {MOST_ASKED} rows of other tables."), s).help =
                Some("Let the lines in the tables go by fewer steps, or by fewer other tables.".into());
        }
        may
    }
    /// The columns of a row as it gets. What an update leaves alone stays what it is.
    fn new_row(&mut self, t: &'p Table, q: &'p Query, asks: &Asks, new: &[(&String, String)]) -> At {
        let mut at = At { one: true, ..At::table(t) };
        for (c, _, e) in &q.fields {
            let to = [(self.is_who(e, asks), &mut at.me), (self.made_here(e), &mut at.made), (!matches!(e.k, E::None), &mut at.set)];
            to.into_iter().filter(|t| t.0).for_each(|t| t.1.push(c.clone()));
        }
        for c in &t.cols {
            // Without a type, the database would guess one for a fixed value.
            let sql = match new.iter().find(|n| *n.0 == c.name) {
                Some((_, sql)) if sql.starts_with('$') => sql.clone(),
                Some((_, sql)) => format!("({sql})::{}", sql::cast(&c.ty)),
                None if asks.op == "insert" => format!("NULL::{}", sql::cast(&c.ty)),
                None => continue,
            };
            at.known.push((c.name.clone(), sql));
        }
        at
    }

    /// Who may do this with these rows: the owner, and whom a line names.
    fn allowed(&mut self, t: &'p Table, want: Want, rows: &Rows, asks: &Asks, ps: &mut Params) -> Right {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return Right::Never };
        let lines = |g: &mut Self, col: Option<&str>, ps: &mut Params| -> Vec<Right> {
            r.that(want, col).into_iter().map(|l| g.from(t, Source { via: &l.via, when: l.rule.when.as_ref(), up: want.above(l.rule) }, rows, asks, ps)).collect()
        };
        // Whoever may change an album is also its owner.
        let own = r.own.as_ref().filter(|own| matches!(want, Want::Own | Want::Change(Some(_))) || !r.that(want, None).iter().any(|l| l.says_all(want) && l.via.same(own)));
        let own = own.map(|own| self.from(t, Source { via: own, when: None, up: Want::Own }, rows, asks, ps));
        let others = match want {
            Want::Own => vec![],
            Want::Change(Some(cols)) => {
                // Each column needs a line, and those of the same lines need them once.
                let by = |c: &str| -> Vec<usize> { (0..r.lines.len()).filter(|i| r.lines[*i].rule.cols.iter().any(|k| k.0 == c)).collect() };
                let mut each: Vec<(Vec<usize>, &str)> = cols.iter().map(|c| (by(c), *c)).collect();
                each.sort_unstable();
                each.dedup_by(|a, b| a.0 == b.0);
                let all: Vec<Right> = if each.iter().any(|e| e.0.is_empty()) { vec![Right::Never] } else { each.iter().map(|e| Right::any(lines(self, Some(e.1), ps))).collect() };
                vec![Right::all(all)]
            }
            _ => lines(self, None, ps),
        };
        Right::any(own.into_iter().chain(others))
    }
    /// Whether one source lets them do it with these rows. For a new row, and for
    /// one that hangs on something else then, that has to be theirs to use as well.
    fn from(&mut self, t: &'p Table, source: Source<'_, 'p>, rows: &Rows, asks: &Asks, ps: &mut Params) -> Right {
        let (via, mut all) = (source.via, vec![]);
        if let Some(old) = &rows.old {
            all.push(self.by(t, source, old, asks, ps));
        }
        if let Some(new) = &rows.new {
            if rows.old.is_none() || via.above().is_some_and(|c| new.set.iter().any(|s| s == c)) {
                all.push(self.by(t, source, new, asks, ps));
            }
            all.push(self.hangs(t, via.above(), new, asks, ps));
        }
        Right::all(all)
    }
    /// Whether they may at least read what a new row hangs on, other than by the
    /// column that gives them the right.
    fn hangs(&mut self, t: &'p Table, but: Option<&str>, new: &At, asks: &Asks, ps: &mut Params) -> Right {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return Right::Never };
        let mut all = vec![];
        for c in self.above(t) {
            let is = |l: &[String]| l.iter().any(|s| s == c);
            if but == Some(c) || !is(&new.set) || is(&new.made) {
                continue;
            }
            let may = match self.leads(t, c) {
                Some(to) if self.guarded(to) => self.by(t, Source { via: &Via::Parent(c, to), when: None, up: Want::Read }, new, asks, ps),
                // Nobody has it, so it is for who is in one of the lists for it.
                _ => Right::any(r.lines.iter().filter(|l| l.via.above() == Some(c)).map(|l| self.by(t, Source { via: &l.via, when: None, up: Want::Read }, new, asks, ps)).collect::<Vec<_>>()),
            };
            let empty = matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))).then(|| Right::one(format!("{} IS NULL", new.col(c))));
            all.push(Right::any(empty.into_iter().chain([may])));
        }
        Right::all(all)
    }
    /// One source of a right, as a condition on the row `at` of `t`.
    fn by(&mut self, t: &'p Table, Source { via, when, up }: Source<'_, 'p>, at: &At, asks: &Asks, ps: &mut Params) -> Right {
        let from = |t: &Table, a: &str| format!("\"{}\" {a}", table_name(&t.name));
        // Whoever has just added a row may also add what belongs to it.
        let made = via.above().is_some_and(|c| at.made.iter().any(|m| m == c));
        let may = match via {
            _ if ps.tables() > MOST_ASKED => return Right::Never,
            Via::Everyone => Right::Always,
            Via::SignedIn => match &asks.who {
                None => Right::Never,
                Some((Ty::Opt(_), _)) => Right::one(format!("{} IS NOT NULL", asks.me(ps).unwrap_or_default())),
                Some(_) => Right::Always,
            },
            Via::Person(c) => match asks.who {
                None => Right::Never,
                Some(_) if at.me.iter().any(|m| m == c) => Right::Always,
                Some(_) => Right::one(format!("{} = {}", at.col(c), asks.me(ps).unwrap_or_default())),
            },
            Via::Parent(..) if made => Right::Always,
            Via::Parent(c, to) => {
                let (x, a) = (at.col(c), ps.alias());
                // Most rows can be open to all, and then a list of them is long.
                let row = at.single(c) || self.rights.get(to.name.as_str()).is_some_and(|r| self.reach_of(r, up) >= Crowd::SignedIn);
                let known = if row { vec![("id".into(), x.clone())] } else { vec![] };
                let inside = Rows { old: Some(At { of: format!("{a}."), known, one: row, ..At::default() }), new: None };
                match self.allowed(to, up, &inside, asks, ps) {
                    Right::Always if matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))) => Right::one(format!("{x} IS NOT NULL")),
                    Right::If(test) => {
                        let test = Right::If(test).test().unwrap_or_default();
                        Right::one(match row {
                            true => format!("EXISTS (SELECT FROM {} WHERE {a}.id = {x} AND {test})", from(to, &a)),
                            false => format!("{x} = ANY(ARRAY(SELECT {a}.id FROM {} WHERE {test}))", from(to, &a)),
                        })
                    }
                    known => known,
                }
            }
            Via::Listed { .. } if made => return Right::Always,
            Via::Listed { table, person, link, way, .. } => {
                let Some(me) = asks.me(ps) else { return Right::Never };
                let first = way.first().map_or("id", |w| w.1);
                let (x, a) = (at.col(first), ps.alias());
                // From the list to where the way starts, one table for each step but the first.
                let (mut tables, mut end) = (from(table, &a), format!("{a}.\"{link}\""));
                for (of, c) in way.iter().skip(1).rev() {
                    let b = ps.alias();
                    _ = write!(tables, " JOIN {} ON {b}.\"{c}\" = {end}", from(of, &b));
                    end = format!("{b}.id");
                }
                let mut test = format!("{a}.\"{person}\" = {me}");
                if let Some(e) = when {
                    _ = write!(test, " AND {}", self.test(table, e, At { of: format!("{a}."), ..At::default() }, ps));
                }
                return Right::one(match at.single(first) {
                    true => format!("EXISTS (SELECT FROM {tables} WHERE {end} = {x} AND {test})"),
                    false => format!("{x} = ANY(ARRAY(SELECT {end} FROM {tables} WHERE {test}))"),
                });
            }
        };
        match when {
            Some(e) if may != Right::Never => {
                let test = self.test(t, e, at.clone(), ps);
                Right::all([may, Right::one(test)])
            }
            _ => may,
        }
    }
    /// The condition of a line, as SQL about the row `at`. What is wrong with it
    /// was said already.
    fn test(&mut self, t: &'p Table, e: &'p Expr, at: At, ps: &mut Params) -> String {
        let (names, used) = (std::mem::take(&mut self.names), self.used.clone());
        let place = self.place.replace(at);
        let sql = self.quiet(|g| g.truth(t, e, ps, false));
        (self.names, self.used, self.place) = (names, used, place);
        sql
    }
}

/// What a query does, with what comes after `to` and the columns that it sets.
fn wants<'c>(op: &str, to: Option<May>, cols: &'c [&'c str]) -> Want<'c> {
    match (op, to) {
        ("insert", _) => Want::Add,
        ("update", _) => Want::Change(Some(cols)),
        ("delete", _) | (_, Some(May::Delete)) => Want::Delete,
        (_, Some(May::Change)) => Want::Change(None),
        _ => Want::Read,
    }
}

/// Whether a line lets someone do this. Whoever may change or delete a row may
/// also see it.
fn counts(rule: &Rule, want: Want) -> bool {
    let has = |m| rule.may.contains(&m);
    match want {
        Want::Own => false,
        Want::Read => has(May::Read) || has(May::Change) || has(May::Delete),
        Want::Change(_) => has(May::Change),
        Want::Add => has(May::Add),
        Want::Delete => has(May::Delete),
    }
}
/// A column of a table with a person in it, for an example.
fn person(t: &Table) -> &str {
    t.cols.iter().find(|c| matches!(bare(&c.ty), Ty::Id(to) if to == "User")).map_or("author", |c| &c.name)
}
/// `a Paper`, `an Album`.
fn an(name: &str) -> String {
    format!("{} {name}", if name.starts_with(['A', 'E', 'I', 'O', 'U']) { "an" } else { "a" })
}
/// The first part of the condition in a line that is not a column or a fixed
/// value, and not made of those.
fn not_fixed(p: &Program, e: &Expr) -> Option<Span> {
    match &e.k {
        E::Int(_) | E::Float(_) | E::Bool(_) | E::None | E::Col(_) => None,
        E::Str(_) if literal(e).is_some() => None,
        E::Neg(x) | E::Not(x) => not_fixed(p, x),
        E::Bin(_, a, b) => not_fixed(p, a).or_else(|| not_fixed(p, b)),
        E::List(all) => all.iter().find_map(|e| not_fixed(p, e)),
        E::Field(on, ..) if matches!(&on.k, E::Name(n) if p.choices(n).is_some()) => None,
        E::Call(f, args) => match &f.k {
            E::Field(on, m, _) if m == "all" && matches!(&on.k, E::Name(n) if p.choices(n).is_some()) => None,
            E::Name(n) if ["date", "time_of_day", "zone", "language"].contains(&n.as_str()) => None,
            E::Field(on, m, _) if m == "now" && matches!(&on.k, E::Name(n) if n == "time") => None,
            E::Field(on, ..) => not_fixed(p, on).or_else(|| args.iter().find_map(|e| not_fixed(p, e))),
            _ => Some(e.s),
        },
        _ => Some(e.s),
    }
}
