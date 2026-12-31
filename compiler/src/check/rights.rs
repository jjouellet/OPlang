//! Who may do what with a row: its owner, and whoever a line in its table names,
//! like `read by Share.person`. A query `for user` gets a condition that says so,
//! which the database looks at together with the rest of it.
//!
//! Each source of a right is a condition of its own, on a column that has an
//! index: `owner = $1 OR id = ANY(ARRAY(SELECT paper FROM share ...))`. So Postgres
//! can go by those, or look at row after row where most of them are open to all.
//! Where the query itself says which row it is about, `EXISTS` looks up just that.
//!
//! What an account itself says, like `by User where .is_staff`, is known before the
//! database is asked. Then there are two queries: one for who has no such account,
//! which can go by an index, and one for the others.
//!
//! A query can also follow a column to the row that it points to, `.author.name`.
//! Whoever asks needs a right to that row too, or there is `none`.

use super::*;
use crate::sql::{has_col, id_of, Params};

mod climbs;
pub(crate) mod given;

/// Most rows of other tables that one query may look at to know who may do it.
pub const MOST_ASKED: usize = 64;

/// Where a right comes from, with all names looked up.
enum Via<'p> {
    /// Also who is not signed in.
    Everyone,
    SignedIn,
    /// Whoever has an account like that, and how the program spells that.
    Account(&'p Expr, String),
    /// Whoever knows the code in this column.
    Code(&'p str),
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
            (Via::Account(_, a), Via::Account(_, b)) => a == b,
            (Via::Person(a), Via::Person(b)) | (Via::Code(a), Via::Code(b)) | (Via::Parent(a, _), Via::Parent(b, _)) => a == b,
            (Via::Listed { table: a, person: x, .. }, Via::Listed { table: b, person: y, .. }) => a.name == b.name && x == y,
            _ => false,
        }
    }
}
struct Line<'p> {
    rule: &'p Rule,
    via: Via<'p>,
    /// What it takes in the row that it goes by, if it says so.
    takes: Option<(May, Vec<&'p str>)>,
    /// Whether it lets people read something. Whoever may change or delete a row may
    /// also read it, but not where a line says which columns they read.
    reads: bool,
}
/// Everyone who may do something with the rows of a table.
pub(super) struct Rights<'p> {
    own: Option<Via<'p>>,
    lines: Vec<Line<'p>>,
    /// Whether these are accounts.
    account: bool,
    /// All columns, if nobody reads more than what the lines say: they name some of
    /// those, or these are accounts.
    parted: Option<Vec<&'p str>>,
    /// Whether something is wrong with it, which was said already.
    broken: bool,
}
impl<'p> Rights<'p> {
    /// The lines that count for this, without those that say no more than another.
    fn that(&self, want: Want, col: Option<&str>) -> Vec<&Line<'p>> {
        let all: Vec<&Line> = self.lines.iter().filter(|l| l.counts(want) && col.is_none_or(|c| l.covers(want, c))).collect();
        let more = |i: usize, j: usize| all[i].says_all(all[j], want) && (!all[j].says_all(all[i], want) || i < j);
        (0..all.len()).filter(|j| !(0..all.len()).any(|i| more(i, *j))).map(|i| all[i]).collect()
    }
    /// The owner, if they may do this without a line that says so. With `for user`,
    /// an account is only changed by whom a line names. Nobody makes themselves an
    /// admin with a form that is meant for admins.
    fn own(&self, want: Want) -> Option<&Via<'p>> {
        self.own.as_ref().filter(|_| !self.account || want.reads())
    }
    /// What that takes here. Where no line is about some of the columns, reading is all
    /// or nothing. In other tables, all of a row takes a line for each of them.
    fn each<'c>(&'c self, want: Want<'c>) -> Want<'c> {
        match (want, &self.parted) {
            (Want::Read, Some(all)) => Want::See(all),
            (Want::See(_), None) => Want::Read,
            (want, _) => want,
        }
    }
}
impl<'p> Line<'p> {
    /// What has to be true of the row. What an account has to be like is in the `via`.
    fn when(&self) -> Option<&'p Expr> {
        self.rule.when.as_ref().filter(|_| !matches!(self.via, Via::Account(..)))
    }
    /// Whether another line adds nothing to what this one says.
    fn says_all(&self, other: &Line, want: Want) -> bool {
        // Two lines can go by the same row, and take something else there. Whoever
        // may change it also reads it, but not where lines there name the columns.
        let less = match &self.via {
            Via::Parent(_, to) => {
                let (here, there) = (want.above(self), want.above(other));
                here.reads() && !parted(to) || here.reads() == there.reads() && here.cols() == there.cols()
            }
            _ => true,
        };
        self.when().is_none() && self.via.same(&other.via) && less
    }
    /// Whether this line alone is enough, for all the columns that it takes.
    fn enough(&self, want: Want) -> bool {
        self.counts(want) && want.cols().is_none_or(|all| all.iter().all(|c| self.covers(want, c)))
    }
    /// Whether it is about this.
    fn counts(&self, want: Want) -> bool {
        let has = |m| self.rule.may.contains(&m);
        match want {
            Want::Own => false,
            Want::Read => self.reads && self.rule.reads.is_empty(),
            Want::See(_) => self.reads,
            Want::Change(_) => has(May::Change),
            Want::Add => has(May::Add),
            Want::Delete => has(May::Delete),
        }
    }
    /// Whether that goes for this column.
    fn covers(&self, want: Want, c: &str) -> bool {
        let has = |cols: &[(String, Span)]| cols.iter().any(|k| k.0 == c);
        match want {
            Want::Change(_) => has(&self.rule.cols),
            // Whoever has the code knows it, and a person in a column knows who that is.
            Want::See(_) => self.rule.reads.is_empty() || has(&self.rule.reads) || matches!(&self.rule.by, By::Column(k, _) if k == c),
            _ => true,
        }
    }
}

/// What a query wants to do.
#[derive(Clone, Copy)]
enum Want<'c> {
    /// Whatever only the owner may.
    Own,
    /// See all of a row.
    Read,
    /// See these columns of it.
    See(&'c [&'c str]),
    /// Change all of these columns, or without a list any of them.
    Change(Option<&'c [&'c str]>),
    Add,
    Delete,
}
impl<'c> Want<'c> {
    /// What this takes in the row that a line leads to. If the line does not say,
    /// a part of something is read by whoever may read all of that, and changed by
    /// whoever may change it.
    fn above<'l>(self, l: &'l Line) -> Want<'l> {
        match &l.takes {
            Some((May::Read, cols)) if !cols.is_empty() => Want::See(cols),
            Some((May::Read, _)) => Want::Read,
            Some((_, cols)) => Want::Change(Some(&cols[..]).filter(|c| !c.is_empty())),
            None if self.reads() && l.rule.may.contains(&May::Read) => Want::Read,
            None => Want::Change(None),
        }
    }
    fn reads(self) -> bool {
        matches!(self, Want::Read | Want::See(_))
    }
    /// The columns that need a line, each on its own.
    fn cols(self) -> Option<&'c [&'c str]> {
        match self {
            Want::See(cols) | Want::Change(Some(cols)) => Some(cols).filter(|c| !c.is_empty()),
            _ => None,
        }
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
/// Who has a right to something in the rows of a table.
#[derive(Clone, Copy)]
struct Open {
    crowd: Crowd,
    /// Whether a code gives it.
    code: bool,
    /// Whether some accounts have it for all rows.
    account: bool,
}
/// That, for the rows of a table that others go by.
pub(super) struct Reach<'p> {
    own: Crowd,
    /// Who may read all of a row, who something of it, and who may change it.
    by: [Open; 3],
    /// Who may read or change one column, for those that a line asks for.
    cols: HashMap<&'p str, [Open; 2]>,
}
impl Reach<'_> {
    fn of(&self, want: Want) -> Open {
        let i = match want {
            Want::Read => 0,
            Want::See(_) => 1,
            _ => 2,
        };
        let each = want.cols().into_iter().flatten().filter_map(|c| self.cols.get(c)).map(|c| c[usize::from(i == 2)]);
        each.reduce(|a, b| Open { crowd: a.crowd.min(b.crowd), code: a.code || b.code, account: a.account || b.account }).unwrap_or(self.by[i])
    }
    /// Who may see something of a row, and so know its id.
    fn sees(&self) -> Crowd {
        self.by[1].crowd.max(self.own)
    }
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
    /// Those with the person who asks, or the code that they have, and those with a
    /// row that was added just before.
    me: Vec<String>,
    made: Vec<String>,
    /// In a new row, those that say what it hangs on, unless that is `none`.
    set: Vec<String>,
    /// Those with a row that this person was given a moment ago.
    seen: Vec<String>,
    /// Whether there is only one such row.
    one: bool,
}
impl At {
    /// A row of the table that the query itself is about.
    pub fn table(t: &Table) -> At {
        At { of: format!("{}.", t.short()), ..At::default() }
    }
    /// The one row that the column `link` leads to, which the query calls `a`.
    pub fn one(a: &str, link: &str) -> At {
        At { of: format!("{a}."), known: vec![("id".into(), link.into())], one: true, ..At::default() }
    }
    /// How SQL writes this column of `t`, which is the table of the row.
    pub fn col(&self, t: &Table, c: &str) -> String {
        self.known.iter().find(|k| k.0 == c).map_or_else(|| format!("{}\"{}\"", self.of, t.column(c)), |k| k.1.clone())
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
    /// The Rust for their account.
    account: String,
    /// The code that came with the request.
    code: Option<(Ty, String)>,
    /// What they are called in the program.
    name: String,
    to: May,
    /// What the query does, like `update`.
    op: String,
}
/// What the account of whoever asks can be like. For some, a query is another one.
pub struct Role {
    /// As the program spells it, and the Rust that says whether it is.
    text: String,
    pub test: String,
    /// Whether it is, in the query that is being made.
    pub is: bool,
}
/// Most of those in one query.
pub const MOST_ROLES: usize = 5;
/// A row that a query gets to by a column, and what of it whoever asks has to be
/// allowed to see.
#[derive(Clone)]
pub struct Beyond<'p> {
    pub t: &'p Table,
    pub cols: Vec<&'p str>,
    pub at: At,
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
    /// Whom that is about, in a message.
    fn whom(&self) -> &'static str {
        match (&self.who, &self.code) {
            (None, None) => "everyone",
            (None, _) => "whoever has a code",
            _ => "anyone",
        }
    }
    /// How many people have to be able to do something before it is no mistake.
    fn least(&self) -> Crowd {
        if self.who.is_none() { Crowd::Everyone } else { Crowd::Some }
    }
    /// Whether that is the same person with the same code.
    pub(super) fn same(&self, seen: &Seen) -> bool {
        let rust = |v: &Option<(Ty, String)>| v.as_ref().map(|v| v.1.clone());
        seen.0 == rust(&self.who) && seen.1 == rust(&self.code)
    }
}
/// Who was given a row, with which code: the Rust for both.
pub(super) type Seen = (Option<String>, Option<String>);

/// The columns that an update sets.
fn sets(q: &Query) -> Vec<&str> {
    q.fields.iter().map(|f| f.0.as_str()).chain(q.paths.iter().map(|p| p.names[0].0.as_str())).collect()
}
/// Everything in a query that is worked out with columns.
pub(crate) fn worked<'p>(op: &str, q: &'p Query) -> impl Iterator<Item = &'p Expr> {
    // The rows of `db.group` are sorted by the fields of its type.
    let order = if op == "group" { &[][..] } else { &q.order[..] };
    q.filter.iter().chain(&q.of).chain(q.fields.iter().map(|f| &f.2)).chain(order.iter().map(|o| &o.0))
}
/// What a query that changes something always asks for.
fn does(op: &str) -> Option<May> {
    match op {
        "insert" => Some(May::Add),
        "update" => Some(May::Change),
        "delete" => Some(May::Delete),
        _ => None,
    }
}
/// What a query does, and which columns that is about.
struct About<'p> {
    op: String,
    to: May,
    /// Those that it sets.
    sets: Vec<&'p str>,
    /// Those that it looks at. `None` if it gives whole rows.
    looks: Option<Vec<&'p str>>,
    /// The sides of each `or` in its `where`, with what only that side looks at. For
    /// whoever may not see that, it is not true.
    sides: Vec<(&'p Expr, Vec<&'p str>)>,
}
impl<'p> About<'p> {
    fn new(op: &str, to: May, q: &'p Query) -> Self {
        let whole = matches!(op, "one" | "all") && q.into.is_none();
        let (mut looks, mut sides) = (vec![], vec![]);
        for e in worked(op, q) {
            // Without `for`, all of it has to be theirs.
            let test = q.whom.is_some() && q.filter.as_ref().is_some_and(|f| std::ptr::eq(f, e));
            for e in if test { crate::walk::row(Op::And, e) } else { vec![e] } {
                match crate::walk::row(Op::Or, e) {
                    all if test && all.len() > 1 => sides.extend(all.into_iter().map(|e| (e, looked(&[e], true)))),
                    _ => looks.push(e),
                }
            }
        }
        About { op: op.into(), to, sets: sets(q), looks: (!whole).then(|| looked(&looks, q.whom.is_some())), sides }
    }
    fn want<'c>(&'c self, r: &'c Rights) -> Want<'c> {
        match (self.op.as_str(), self.to) {
            ("insert", _) => Want::Add,
            ("update", _) => Want::Change(Some(&self.sets)),
            ("delete", _) | (_, May::Delete) => Want::Delete,
            (_, May::Change) => Want::Change(None),
            _ => self.sees(r),
        }
    }
    fn sees<'c>(&'c self, r: &'c Rights) -> Want<'c> {
        match (&self.looks, &r.parted) {
            (Some(looks), _) => Want::See(looks),
            // Every column needs a line then.
            (None, Some(all)) => Want::See(all),
            (None, None) => Want::Read,
        }
    }
    /// All of what someone needs for this. Whoever may change a row may also see
    /// it, but not where the lines of the table say which columns that is about.
    fn needs<'c>(&'c self, r: &'c Rights) -> Vec<Want<'c>> {
        let looks = self.looks.as_ref().is_none_or(|l| !l.is_empty());
        let more = r.parted.is_some() && looks && self.op != "insert" && !self.want(r).reads();
        [Some(self.want(r)), more.then(|| self.sees(r))].into_iter().flatten().collect()
    }
    /// Whether each side of an `or` takes a right of its own.
    fn splits(&self, r: &Rights) -> bool {
        r.parted.is_some() && self.looks.is_some() && !self.sides.is_empty()
    }
}
/// The columns that something looks at. Who may not see one that leads somewhere
/// finds nothing behind it, and that is no reason to leave out the row. Whoever may
/// see something of a row may know which one that is.
fn looked<'p>(all: &[&'p Expr], but_ways: bool) -> Vec<&'p str> {
    let mut found: Vec<&str> = vec![];
    all.iter().for_each(|e| crate::sql::ways(e, &mut |way| if way.len() == 1 || !but_ways { found.push(way[0].0) }));
    found.sort_unstable();
    found.dedup();
    found.retain(|c| *c != "id");
    found
}
/// What makes a query look at other tables that say who may see their rows.
struct Else<'p> {
    s: Span,
    t: &'p Table,
    /// The column that it fills with an id. Without one, it follows a column to
    /// there.
    link: Option<&'p str>,
}

impl<'p> Gen<'p> {
    /// Whether it says who may do what with the rows of a table.
    pub(crate) fn guarded(&self, t: &Table) -> bool {
        t.owner.is_some() || !t.rules.is_empty()
    }

    /// Who gets this column out of rows of `t` that a query finds, or without a column
    /// something of them, unless those are only people who have a right to it by their
    /// account. Better one too many than one too few.
    pub(crate) fn sight(&mut self, t: &Table, q: &'p Query, col: Option<&str>) -> Option<Sight> {
        let account = t.name == "User";
        let loose = !self.guarded(t) && !account;
        let all = Sight { anyone: true, code: false, loose };
        if loose || q.any_owner.is_some() {
            return Some(all);
        }
        // Without `for`, it only finds what belongs to whoever is signed in.
        let whom = q.whom.as_ref()?;
        if whom.who.as_ref().is_some_and(|e| self.quiet(|g| g.expr(e, None)).0 == Ty::SignedIn) {
            return None;
        }
        let rights = self.rights.get(t.name.as_str()).cloned()?;
        match self.reach_of(&rights, Want::See(col.as_slice()), false) {
            Crowd::Everyone => Some(all),
            _ => whom.code.as_ref().map(|_| Sight { code: true, ..all }),
        }
    }

    // ---- the lines in a table -----------------------------------------------

    /// Refuses what no line in `User` can say. Everybody has an account, and in
    /// each of them there is an address.
    fn about_accounts(&mut self, r: &'p Rule) {
        let role = matches!(r.by, By::Account(_));
        if let Some((c, s)) = r.cols.iter().find(|c| !role && self.col(self.table("User").unwrap(), &c.0).is_some_and(|c| *bare(&c.ty) == Ty::Email)) {
            self.err("OP301", "Whoever may change the address of someone can ask for a new password there, and get in as that person.", *s).help =
                Some(format!("Leave it out, or let only some accounts do that, like `change .{c} by User where .is_staff`."));
        }
        if r.may.contains(&May::Add) {
            self.err("OP301", "An account is added by whoever signs up, so no line says who may.", r.s).help = Some("Leave out `add`.".into());
        } else if !role && r.may.contains(&May::Read) && r.reads.is_empty() {
            self.err("OP301", "With this line others may read all of an account, with the email address.", r.s).help =
                Some("Say which columns they may read, like `read .name by signed_in`. Only `by User where ...` can be about all of an account.".into());
        }
    }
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
            let account = t.name == "User";
            if let (Some(s), Some(_)) = (t.nobody, t.rules.first()) {
                let d = self.err("OP301", "`owned by nobody` leaves it to each route who may do what, and the lines in this table say it.", s);
                (d.help, d.edit) = (Some("Leave it out.".into()), Some((s, String::new())));
            }
            let before = self.diags.len();
            let own = if account { Some(Via::Person("id")) } else { t.owner.as_ref().and_then(|(o, s)| self.owner(t, o, *s, round.contains(&i))) };
            let parted = parted(t).then(|| t.cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>());
            let mut lines = vec![];
            for r in &t.rules {
                if account {
                    self.about_accounts(r);
                }
                self.columns_of(t, r);
                let via = self.via(t, r, round.contains(&i));
                if let Some(e) = &r.when {
                    match &via {
                        Some(Via::Account(..)) => self.fixed_test(None, e),
                        Some(Via::Listed { table, .. }) => self.fixed_test(Some(table), e),
                        _ => self.fixed_test(Some(t), e),
                    }
                }
                let reads = r.may.contains(&May::Read) || parted.is_none() && (r.may.contains(&May::Change) || r.may.contains(&May::Delete));
                let takes = via.as_ref().and_then(|via| self.takes(r, via));
                lines.extend(via.map(|via| Line { rule: r, via, takes, reads }));
            }
            if account || self.guarded(t) {
                self.rights.insert(&t.name, Rc::new(Rights { own, lines, account, parted, broken: self.diags.len() > before }));
            }
        }
        let asked: HashSet<&str> = tables.iter().flat_map(|t| &t.rules).filter_map(|r| r.takes.as_ref()).flat_map(|t| &t.cols).map(|c| c.0.as_str()).collect();
        for i in order {
            if let Some(r) = self.rights.get(tables[i].name.as_str()).cloned() {
                let open = |w: Want| Open { crowd: self.reach_of(&r, w, false), code: self.by_code(&r, w), account: self.by_account(&r, w) };
                let whole = r.parted.as_deref().map_or(Want::Read, Want::See);
                let by = [whole, Want::See(&[]), Want::Change(None)].map(open);
                let cols = tables[i].cols.iter().map(|c| c.name.as_str()).filter(|c| asked.contains(c));
                let cols = cols.map(|c| (c, [Want::See(&[c]), Want::Change(Some(&[c]))].map(open))).collect();
                let own = self.reach_of(&r, Want::Own, false);
                self.reach.insert(&tables[i].name, Reach { own, by, cols });
            }
        }
        for t in tables {
            if let Some(r) = self.rights.get(t.name.as_str()).cloned() {
                r.lines.iter().for_each(|l| self.too_many(l));
                r.lines.iter().for_each(|l| self.empties(t, l));
                r.lines.iter().for_each(|l| self.climbs(t, l));
                self.shown_codes(t, &r);
            }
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
        if self.far_from(t, to, s) { None } else { Some(Via::Parent(o, to)) }
    }
    /// Refuses that the rows of `t` go by those of a table in another database. No
    /// query can look at both.
    fn far_from(&mut self, t: &'p Table, to: &'p Table, s: Span) -> bool {
        let far = self.p.away(t) != self.p.away(to);
        if far {
            self.err("OP301", format!("{} is in another database than {}, and a query on one cannot look at the other.", to.name, t.name), s).help =
                Some("Go by a column with a person in this table, like `owned by person` with `person: Id<User>`, or by a table that is in the same database.".into());
        }
        far
    }
    /// Refuses columns that no line can be about.
    fn columns_of(&mut self, t: &'p Table, r: &'p Rule) {
        for (c, s) in &r.reads {
            if c == "id" {
                self.err("OP301", "Whoever may read something of a row may always know its `id`.", *s).help = Some("Leave it out.".into());
            } else if *bare(&self.column(t, c, *s)) == Ty::Password {
                self.err("OP302", "Nobody can read a password.", *s).help = Some("Leave it out.".into());
            }
        }
        for (c, s) in &r.cols {
            if c == "id" {
                self.err("OP301", "Nobody can change `id`.", *s);
            } else if t.owner.as_ref().is_some_and(|o| o.0 == *c) {
                let to = self.leads(t, c).map(|to| to.name.as_str()).filter(|to| *to != "User");
                let more = to.map_or(String::new(), |to| format!(" If people should be able to move rows from one {to} to another, take out `owned by {c}`, and say it with lines, like `read, add, change, delete by .{c}`."));
                self.err("OP301", format!("`.{c}` says whose the row is, so whoever may change that can take it."), *s).help = Some(format!("Leave it out.{more}"));
            } else if *bare(&self.column(t, c, *s)) == Ty::Password {
                self.err("OP301", "Whoever may change the password of someone can sign in as that person.", *s).help =
                    Some("Leave it out. To help someone who lost theirs, send a link with `auth.token` to their own address.".into());
            }
        }
    }
    /// What a line asks for in the row that it goes by. Where the lines there let
    /// some people do more than others, it has to say which of them it means.
    fn takes(&mut self, r: &'p Rule, via: &Via<'p>) -> Option<(May, Vec<&'p str>)> {
        let Via::Parent(by, to) = via else {
            if let Some(x) = &r.takes {
                self.err("OP301", "This line names who may do it, and not a row that they need a right to.", x.s).help = Some("Leave out the `to`.".into());
            }
            return None;
        };
        if let Some(x) = &r.takes {
            for (c, s) in &x.cols {
                if c == "id" {
                    self.err("OP301", "Whoever may read something of a row may always know its `id`.", *s).help = Some("Name another column.".into());
                } else if *bare(&self.column(to, c, *s)) == Ty::Password {
                    self.err("OP302", "Nobody can read a password.", *s).help = Some("Name another column.".into());
                }
            }
            return Some((x.may, x.cols.iter().map(|c| c.0.as_str()).collect()));
        }
        let name = an(&to.name);
        let alone = if r.may.len() > 1 { " a line of its own for that" } else { "" };
        // A column that is not for everyone, if there is one.
        let wide = |r: &&Rule| matches!(r.by, By::Everyone | By::SignedIn);
        let first = |of: &dyn Fn(&'p Rule) -> &'p [(String, Span)]| {
            let all = |is: bool| to.rules.iter().filter(move |r| wide(r) == is).flat_map(of);
            all(false).chain(all(true)).next().map_or("title", |c| c.0.as_str())
        };
        if r.may.contains(&May::Read) && parted(to) {
            let c = first(&|r| &r.reads);
            let own = if alone.is_empty() { "Write".into() } else { format!("Write{alone},") };
            self.err("OP301", format!("Not everyone who may read something of {name} may read all of it, so this has to say what it takes."), r.s).help =
                Some(format!("{own} `read by .{by} to read`, for whoever may read all of it. Or `to read .{c}`, for whoever may read that column there."));
        }
        let mut changes = to.rules.iter().filter(|r| r.may.contains(&May::Change)).map(|r| r.cols.iter().map(|c| c.0.as_str()).collect::<BTreeSet<_>>());
        let one = changes.next();
        if let (Some(m), true) = (r.may.iter().find(|m| **m != May::Read), changes.any(|c| Some(c) != one)) {
            let c = first(&|r| &r.cols);
            let what = r.cols.first().filter(|_| *m == May::Change).map_or(String::new(), |c| format!(" .{}", c.0));
            self.err("OP301", format!("Not everyone who may change something in {name} may change the same columns, so this has to say what it takes."), r.s).help =
                Some(format!("Write `{}{what} by .{by} to change .{c}`, with a column that they have to be allowed to change there. Or only `to change`, for whoever may change something in it.", m.word()));
        }
        None
    }
    /// Refuses a line that is for whoever may change something in another row, if that
    /// is everyone. Mostly that is about one column, like `.likes`.
    fn too_many(&mut self, l: &Line<'p>) {
        let Via::Parent(by, to) = l.via else { return };
        let Some(m) = l.rule.may.iter().find(|m| **m != May::Read).filter(|_| l.takes.is_none()) else { return };
        let crowd = self.reach.get(to.name.as_str()).map_or(Crowd::Nobody, |r| r.of(Want::Change(None)).crowd);
        let Some(r) = self.rights.get(to.name.as_str()).cloned().filter(|_| crowd >= Crowd::SignedIn) else { return };
        if r.broken || self.diags.iter().any(|d| d.span == l.rule.s) {
            return;
        }
        let few = |c: &&'p Column| self.reach_of(&r, Want::Change(Some(&[&c.name])), false) < Crowd::SignedIn;
        let named = |c: &&'p Column| r.lines.iter().any(|l| l.rule.cols.iter().any(|k| k.0 == c.name));
        let plain = |c: &&'p Column| !matches!(bare(&c.ty), Ty::Id(_) | Ty::Password);
        let c = to.cols.iter().filter(few).find(named).or_else(|| to.cols.iter().filter(few).find(plain)).map_or("title", |c| &c.name);
        let who = if crowd == Crowd::Everyone { "Everyone" } else { "Everyone who is signed in" };
        let what = l.rule.cols.first().filter(|_| *m == May::Change).map_or(String::new(), |c| format!(" .{}", c.0));
        self.err("OP301", format!("{who} may change something in {}, so this has to say what it takes.", an(&to.name)), l.rule.s).help =
            Some(format!("Write `{}{what} by .{by} to change .{c}`, with a column that not everyone may change there. Or only `to change`, if this is for all of them.", m.word()));
    }
    /// Who a line is about.
    fn via(&mut self, t: &'p Table, r: &'p Rule, round: bool) -> Option<Via<'p>> {
        match &r.by {
            By::Everyone => Some(Via::Everyone),
            By::SignedIn => Some(Via::SignedIn),
            By::Account(s) => {
                self.needs_user(*s);
                let e = r.when.as_ref().filter(|_| self.table("User").is_some())?;
                Some(Via::Account(e, one_line(self.src, &self.p.comments, e.s)))
            }
            By::Column(c, s) => {
                let to = match self.column(t, c, *s) {
                    Ty::Err => return None,
                    Ty::Id(_) if c == "id" => None,
                    ty => match bare(&ty) {
                        Ty::Id(to) if to == "User" => return Some(Via::Person(c)),
                        Ty::Id(to) => self.table(to).filter(|t| t.stored),
                        Ty::Text => return self.by_a_code(t, r, c, *s),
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
                if self.far_from(t, to, *s) { None } else { Some(Via::Parent(c, to)) }
            }
            By::Table { name, s, person, ps } => self.listed(t, r, (name, *s), (person, *ps)),
        }
    }
    /// `read by .code`: whoever was given that code, mostly in a link.
    fn by_a_code(&mut self, t: &'p Table, r: &'p Rule, c: &'p str, s: Span) -> Option<Via<'p>> {
        let col = self.col(t, c)?;
        let like = |more: &str| format!("Let the program fill it with `random.token()` wherever it adds a row or changes it, and declare it like `{c}: Text max 100 unique`.{more}");
        if !self.picks.get_or_insert_with(|| Picks::new(self.p)).is_code(t, c) {
            self.err("OP301", format!("`.{c}` leads to nobody, and it is no code that nobody can guess."), s).help =
                Some(like(" Or name a column with a person, like `author: Id<User>`, or one that points to a table that says who may do what."));
        } else if col.default.is_some() {
            self.err("OP301", format!("A row that is added without `.{c}` gets one that anybody can read in the program."), s).help = Some("Leave out its default.".into());
        } else if !col.unique {
            let help = if t.theirs { format!("If the database has a rule for that, write `unique` after the type of `{c}`. `migrate` looks whether it does.") } else { like("") };
            self.err("OP301", format!("Nothing says that a `.{c}` is only for one row."), s).help = Some(help);
        } else if r.may.contains(&May::Add) {
            self.err("OP301", "Nobody has the code of a row that is not there yet.", s).help = Some("Leave out `add`.".into());
        } else {
            return Some(Via::Code(c));
        }
        None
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
        if self.far_from(t, l, s) {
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
                    if let Some(end) = self.table(end).filter(|end| end.name != "User" && self.p.away(end) == self.p.away(t) && seen.insert(&end.name)) {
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
    /// has no names of the program in it. Without a table, it is about an account.
    fn fixed_test(&mut self, t: Option<&'p Table>, e: &'p Expr) {
        if let Some(s) = not_fixed(self.p, e) {
            self.err("OP301", "This line has to mean the same for everyone who asks, so it only compares columns with fixed values.", s).help =
                Some("Like `where .published`, `where .role == Role.Admin` or `where .ends > time.now()`. A column with a person comes after `by`: `read by .author`.".into());
            return;
        }
        let Some(t) = t else {
            let mut found = None;
            crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k {
                if self.col(self.table("User").unwrap(), c).is_some_and(|c| *bare(&c.ty) == Ty::Email) {
                    found = Some(e.s);
                }
            });
            match found {
                Some(s) => self.err("OP301", "Anyone can sign up with an address that is not theirs, so that does not say who someone is.", s).help =
                    Some("Go by a column that people cannot set themselves, like `is_staff: Bool = false`: `by User where .is_staff`.".into()),
                None => _ = self.like(e, "u"),
            }
            return;
        };
        let (used, place) = (self.used.clone(), self.place.take());
        self.truth(t, e, &mut Params::new(self.p, t), false);
        (self.used, self.place) = (used, place);
    }
    /// Rust that says whether an account is like this. The program has all of it
    /// since the request began.
    fn like(&mut self, e: &'p Expr, account: &str) -> String {
        let (names, used) = (std::mem::take(&mut self.names), self.used.clone());
        let old = self.account.replace(account.into());
        let code = self.want(e, &Ty::Bool);
        (self.names, self.used, self.account) = (names, used, old);
        code
    }

    // ---- what a query asks --------------------------------------------------

    /// Checks that a query says for whom it is, or that it limits itself to what
    /// belongs to the person who asks. Gives who that is, if it says so.
    pub(crate) fn asked(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span) -> Option<Asks> {
        // An account belongs to the person it is for, and creating one crosses
        // nothing.
        let account = t.name == "User";
        if self.ret == Ret::Test {
            // The rows are there for everyone's pages, and those are what a test looks at.
            for (word, s) in q.whom.iter().map(|w| ("for", w.s)).chain(q.any_owner.map(|a| ("any_owner", a))) {
                let d = self.err("OP301", format!("Nobody asks for this in a test, so `{word}` means nothing here."), s);
                (d.help, d.edit) = (Some("Leave it out. A test can add any row, and then a page shows who gets to see it.".into()), Some((s, String::new())));
            }
            return None;
        }
        let rights = self.rights.get(t.name.as_str()).cloned();
        let all = self.elsewhere(op, t, q);
        if let Some(far) = all.iter().find(|e| q.any_owner.is_none() && self.p.away(e.t) != self.p.away(t)) {
            let (to, c) = (&far.t.name, far.link.unwrap_or_default());
            let whom = self.signed_in().0;
            self.err("OP301", format!("This saves the id of {} without asking whether they may see that, and it is in another database.", an(to)), far.s).help =
                Some(format!("Load it first, and take the id from there: `let found = db.one({to} for {whom} where .id == ...)?`, and `{c}: found.id`. Or write `{} any_owner` if this is meant to cross accounts.", t.name));
            return None;
        }
        let other = all.into_iter().next();
        if let Some(w) = &q.whom {
            return if let Some(a) = q.any_owner {
                let d = self.err("OP301", "`any_owner` finds the rows of everyone, and `for` only those that someone may see or change.", a);
                (d.help, d.edit) = (Some("Keep one of them.".into()), Some((a, String::new())));
                None
            } else if account && op == "insert" {
                let d = self.err("OP301", "An account is added by whoever signs up, so this asks nobody.", w.s);
                (d.help, d.edit) = (Some("Leave it out.".into()), Some((w.s, String::new())));
                None
            } else if account && t.rules.is_empty() && other.is_none() {
                self.err("OP301", "An account belongs to the person it is for, and no line in User lets anybody else do something with it.", w.s).help =
                    Some("Write `where .id == user.id` for their own, without `for`. Say in User what others may do, like `read .name by signed_in`. Or write `User any_owner` for the account of someone else.".into());
                None
            } else if rights.is_none() && other.is_none() {
                // No edit: whoever wrote this meant to limit it.
                self.err("OP301", format!("{} does not say who may do what with its rows, so this means nothing.", t.name), w.s).help =
                    Some("Say it in the table, like `read by everyone`. Or leave this out.".into());
                None
            } else {
                self.asks(op, t, q, w)
            };
        }
        if rights.as_ref().is_some_and(|r| r.broken) {
            return None;
        }
        let Some(rights) = rights else {
            match (q.any_owner, other) {
                (Some(a), None) => {
                    let d = self.err("OP301", format!("{} has no owner, so `any_owner` means nothing.", t.name), a);
                    d.edit = Some((a, String::new()));
                }
                (None, Some(other)) => self.nobody_looks(op, t, q, s, &other),
                _ => {}
            }
            return None;
        };
        let owner = if let Some(Via::Person(o)) = rights.own { Some(o) } else { None };
        let insert = op == "insert";
        // Whoever is in one of these columns may do this with all of the row.
        let about = About::new(op, does(op).unwrap_or(May::Read), q);
        let all = |l: &&Line| l.when().is_none() && about.needs(&rights).into_iter().all(|w| l.enough(w));
        let others = rights.lines.iter().filter(all).filter_map(|l| if let Via::Person(c) = l.via { Some(c) } else { None });
        let people: Vec<&str> = owner.into_iter().chain(others).collect();
        let taken = op == "update" && owner.is_some_and(|o| q.fields.iter().any(|f| f.0 == o && !self.is_me(&f.2)));
        let theirs = match insert {
            true => account || people.iter().any(|c| q.fields.iter().any(|f| f.0 == *c && self.is_me(&f.2)))
                // For a part of something, only that counts.
                || owner.is_none() && rights.own.is_some() || self.starts(t),
            false => !taken && people.iter().any(|c| q.filter.as_ref().is_some_and(|f| self.mine(c, f))),
        };
        // Rows that it is added to, or moved to, and that may not be theirs.
        let above = if insert || op == "update" { self.above(t) } else { vec![] };
        let loose = above.into_iter().find(|c| q.fields.iter().any(|f| f.0 == *c && !self.made_here(&f.2) && !matches!(f.2.k, E::None)));
        match q.any_owner {
            Some(a) if theirs && loose.is_none() && other.is_none() => {
                let d = self.err("OP301", "`any_owner` is not needed here.", a);
                d.edit = Some((a, String::new()));
            }
            None if !theirs || loose.is_some() => self.nobody_asks(op, t, q, s, owner, loose.filter(|_| theirs)),
            None => other.iter().for_each(|other| self.nobody_looks(op, t, q, s, other)),
            _ => {}
        }
        None
    }
    /// What a query asks of rows in other tables that say who may see them: it
    /// follows a column to one, or saves the id of one that it knows nothing about.
    fn elsewhere(&mut self, op: &str, t: &'p Table, q: &'p Query) -> Vec<Else<'p>> {
        let mut paths = vec![];
        worked(op, q).for_each(|e| crate::sql::paths(e, &mut |all| paths.push(all)));
        let mut found = vec![];
        for path in paths {
            let mut of = t;
            for (c, s) in &path[..path.len() - 1] {
                // Into another database, there is no way at all.
                let Some(to) = self.leads(of, c).filter(|to| *c != "id" && self.p.away(to) == self.p.away(of)) else { break };
                if to.name == "User" || self.guarded(to) {
                    found.push(Else { s: *s, t: to, link: None });
                    break;
                }
                of = to;
            }
        }
        if op == "insert" || op == "update" {
            found.extend(self.points(t, q));
        }
        found
    }
    /// The columns that get the id of a row about which the program knows nothing,
    /// like one from a form, where that row says who may see it. What the lines of
    /// this table go by is not among them.
    fn points(&mut self, t: &'p Table, q: &'p Query) -> Vec<Else<'p>> {
        let above = self.above(t);
        let mut found = vec![];
        for (c, s, e) in &q.fields {
            let to = self.leads(t, c).filter(|to| self.guarded(to) && to.name != "User" && !above.contains(&c.as_str()));
            if let Some(t) = to.filter(|_| !self.known_id(e)) {
                found.push(Else { s: *s, t, link: Some(c) });
            }
        }
        found
    }
    /// Whether `e` is an id that comes from a row in the database, so that the
    /// program has seen it there, or copies what is there already.
    pub(super) fn known_id(&mut self, e: &'p Expr) -> bool {
        match &e.k {
            E::None | E::Col(_) => true,
            E::Name(n) => self.names.find(n).is_some_and(|v| v.known),
            E::Field(..) if crate::sql::steps(e).is_some() => true,
            E::Field(b, ..) => match self.quiet(|g| g.expr(b, None)).0 {
                Ty::SignedIn => true,
                Ty::Row(t) => self.table(&t).is_some_and(|t| t.stored) || self.known_id(b),
                _ => false,
            },
            // What a query puts in another type, unless that is an id from somewhere else.
            E::Db(op, q) if op == "one" || op == "all" => {
                let Some(to) = q.into.as_ref().and_then(|i| self.table(&i.0)) else { return false };
                q.fields.iter().all(|f| !self.col(to, &f.0).is_some_and(|c| holds_ids(&c.ty)) || self.known_id(&f.2))
            }
            E::Call(f, _) => matches!(&f.k, E::Field(on, m, _) if ["first", "last", "get"].contains(&m.as_str()) && self.known_id(on)),
            E::Try(x) => self.known_id(x),
            E::Bin(Op::Else, a, b) => self.known_id(a) && self.known_id(b),
            E::If(all, no) => all.iter().all(|a| self.known_id(&a.1)) && self.known_id(no),
            E::Match(_, arms) => arms.iter().all(|a| self.known_id(&a.2)),
            _ => false,
        }
    }
    /// Whoever is signed in here, and whether there is no doubt about who that is.
    pub(crate) fn signed_in(&self) -> (String, bool) {
        let of = |ty: &Ty| {
            let mut all: Vec<&str> = self.names.all.iter().filter(|n| n.1.ty == *ty).map(|n| n.0).collect();
            all.dedup();
            all
        };
        let all = Some(of(&Ty::SignedIn)).filter(|l| !l.is_empty()).unwrap_or_else(|| of(&opt(Ty::SignedIn)));
        match all[..] {
            [one] => (one.into(), true),
            _ => ("user".into(), false),
        }
    }
    /// Says that a query does not ask whether someone may see what it looks at, or
    /// points to, in another table.
    fn nobody_looks(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span, other: &Else<'p>) {
        let (name, to) = (&t.name, an(&other.t.name));
        let open = self.reach.get(other.t.name.as_str()).is_some_and(|r| r.sees() == Crowd::Everyone);
        let (user, sure) = match self.signed_in() {
            (_, false) if open => ("everyone".into(), true),
            found => found,
        };
        let whose = if user == "everyone" { "everyone".into() } else { format!("`{user}`") };
        let (what, then) = match other.link {
            Some(c) => (format!("This {} {to} in `{c}` without asking whether {whose} may see that.", if op == "insert" { "adds a row that points to" } else { "lets a row point to" }), "Then it only happens if they may."),
            None => (format!("This looks at {to} without asking whether {whose} may see that."), "Then it is `none` where they may not."),
        };
        let mut help = format!("Write `{name} for {user}`. {then} Or write `{name} any_owner` if this is meant to cross accounts.");
        if !sure {
            help += " The name comes from `access signed_in(user)`, or from a parameter `user: SignedIn`.";
        }
        // Rows with a name say it where they got that, once for all queries.
        let at = if other.link.is_none() { other.s } else { s };
        let d = self.err("OP301", what, if q.named.is_empty() { at } else { q.ts });
        (d.help, d.edit) = (Some(help), sure.then(|| ((q.ts.1, q.ts.1), format!(" for {user}"))));
    }
    /// Says that a query on rows that belong to someone does not ask who may do
    /// that. `owner` is the column with that person, and `to` the one with what a
    /// row is added to.
    fn nobody_asks(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span, owner: Option<&str>, to: Option<&str>) {
        let about = About::new(op, does(op).unwrap_or(May::Read), q);
        let rights = self.rights.get(t.name.as_str()).cloned();
        let (user, one) = self.signed_in();
        let nobody = !self.names.all.iter().any(|n| *bare(&n.1.ty) == Ty::SignedIn);
        let everyone = nobody && rights.as_ref().is_some_and(|r| about.needs(r).into_iter().all(|w| self.reach_of(r, w, false) == Crowd::Everyone));
        let user = if everyone { "everyone".into() } else { user };
        // Whatever the table lets them do, it is less than what this asks for now.
        let edit = (one || everyone).then(|| ((q.ts.1, q.ts.1), format!(" for {user}")));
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
        let none = op == "insert" && rights.as_ref().is_some_and(|r| self.reach_of(r, Want::Add, false) == Crowd::Nobody);
        // Whether a line lets others do this with accounts.
        let lines = account && rights.as_ref().is_some_and(|r| about.needs(r).into_iter().all(|w| self.reach_of(r, w, false) > Crowd::Nobody && !r.that(w, w.cols().map(|c| c[0])).is_empty()));
        let (fits, mut help) = match owner {
            Some(o) if op == "insert" => (false, format!("Set `{o}: {user}.id`, or write {crosses}")),
            None if none => (false, format!("Say in the table who may add one, like `add by .{}`, and write `{name} for {user}`. Or write {crosses}", person(t))),
            Some(o) if account && !lines => (false, format!("Add `.{o} == {user}.id`, or write {crosses}")),
            Some(o) if !everyone && !t.rules.is_empty() => (true, format!("Write `{name} for {user}` for all that the table lets them do. Add `.{o} == {user}.id` for only their own, or write {crosses}")),
            _ => (true, format!("Write `{name} for {user}`, or {crosses}")),
        };
        if fits && t.rules.is_empty() {
            help += " If others may do this too, say who in the table, like `read by everyone where .published`.";
        }
        if nobody && !everyone {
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
    pub(super) fn leads(&self, t: &Table, c: &str) -> Option<&'p Table> {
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
        let mut asks = Asks { who: None, account: String::new(), code: None, name: "everyone".into(), to: May::Read, op: op.into() };
        if let Some(Expr { k: E::Name(n), s }) = &w.who {
            let Some(v) = self.find(n).cloned() else {
                self.missing_name(n, *s);
                let there = self.names.all.iter().any(|n| *bare(&n.1.ty) == Ty::SignedIn);
                if let Some(d) = self.diags.last_mut().filter(|d| !there && d.span == *s && d.edit.is_none()) {
                    d.help = Some("Take the name from `access signed_in(user)` or `access public(user)`. A function gets it as `user: SignedIn`.".into());
                }
                return None;
            };
            (asks.name, asks.account) = (n.clone(), v.code.clone());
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
        if let Some(e) = &w.code {
            match self.expr(e, None) {
                (Ty::Err, _) => return None,
                (ty, code) if *bare(&ty) == Ty::Text => asks.code = Some((ty, code)),
                (ty, _) => {
                    self.err("OP301", format!("`with` takes the code that came with a request, and this is {}.", show(&ty)), e.s).help =
                        Some("Take it as a text, like `query { code: Text max 100 }`, and write `with query.code`.".into());
                    return None;
                }
            }
        }
        let does = does(op);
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
        let everyone = asks.who.is_none();
        let coded = asks.code.is_some();
        // What else it looks at has to be open to them too, or this never works.
        let others = self.elsewhere(op, t, q);
        let rights = self.rights.get(t.name.as_str()).cloned();
        // One of its lines is wrong, and that has been said.
        if rights.as_ref().is_some_and(|r| r.broken) {
            return None;
        }
        if let Some(e) = &w.code {
            let about = About::new(op, asks.to, q);
            let sides = about.sides.iter().map(|s| Want::See(&s.1));
            let links = self.hidden(op, t, q);
            let links = links.iter().map(|c| Want::See(std::slice::from_ref(c)));
            let here = rights.as_ref().is_some_and(|r| about.needs(r).into_iter().chain(sides).chain(links).any(|w| self.by_code(r, w)));
            // It can also be what lets them see the thing that the row gets.
            let hangs = self.above(t).into_iter().filter(|c| matches!(op, "insert" | "update") && q.fields.iter().any(|f| f.0 == **c)).filter_map(|c| self.leads(t, c));
            // Or something of a row that this one leads to.
            let mut far = vec![];
            worked(op, q).for_each(|e| crate::sql::paths(e, &mut |way| {
                let mut of = Some(t);
                for (c, _) in &way[..way.len() - 1] {
                    of = of.and_then(|t| self.leads(t, c));
                    far.extend(of);
                }
            }));
            if !here && !others.iter().map(|o| o.t).chain(hangs).chain(far).any(|t| self.reach.get(t.name.as_str()).is_some_and(|r| r.by[1].code)) {
                let d = self.err("OP301", format!("No line in {} is about whoever has a code, so this means nothing.", t.name), e.s);
                d.help = Some(format!("Say it there, like `{} by .code`, with a column that the program fills with `random.token()`. Or leave out the `with`.", if asks.to == May::Change { "change .title" } else { asks.to.word() }));
                return None;
            }
        }
        for o in others.iter().filter(|o| o.link.is_some()) {
            let sees = self.reach.get(o.t.name.as_str()).is_some_and(|r| r.sees() >= asks.least() || coded && r.by[1].code);
            // It can still point to nothing.
            let empty = |g: &mut Self, c: &str| {
                let value = q.fields.iter().find(|f| f.0 == c).map(|f| g.quiet(|g| g.expr(&f.2, None)).0);
                g.col(t, c).is_some_and(|c| matches!(c.ty, Ty::Opt(_))) && matches!(value, Some(Ty::Opt(_)))
            };
            if !sees && !o.link.is_some_and(|c| empty(self, c)) {
                let nobody = match asks.whom() {
                    "everyone" => "not everyone may".to_string(),
                    "anyone" => "nobody may".to_string(),
                    who => format!("{who} may not"),
                };
                self.err("OP301", format!("This never works, because {nobody} see {} that this points to.", an(&o.t.name)), o.s).help =
                    Some(format!("Say in {} who may read it, like `read by everyone`, with a `where` if that is not for all of them.", o.t.name));
                return None;
            }
        }
        // Everyone may do everything with it, and only what it leads to says more.
        let Some(r) = rights else { return Some(asks) };
        let about = About::new(op, asks.to, q);
        let mut wants = about.needs(&r);
        // Who says in the `where` that it is their own row knows that it only
        // works for the owner.
        let mut theirs = |e: &'p Expr| matches!(&r.own, Some(Via::Person(o)) if self.mine(o, e));
        let said = q.filter.as_ref().is_some_and(&mut theirs);
        if about.splits(&r) {
            wants.extend(about.sides.iter().filter(|s| !s.1.is_empty() && !theirs(s.0)).map(|s| Want::See(&s.1)));
        }
        if !said && !self.mixed(t, &r, (&about, &wants), w, &asks) {
            return None;
        }
        // Whose a row is, when that is someone else.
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
        let few = |w: Want| self.reach_of(&r, w, coded) < asks.least();
        if let Some(want) = wants.iter().copied().filter(|_| !(asks.to == May::Add && self.starts(t))).find(|w| few(*w)) {
            let whom = asks.whom();
            let word = if want.reads() { "read" } else { asks.to.word() };
            // The first column that no line is about, if this is about some of them.
            let col = want.cols().filter(|_| r.parted.is_some() || !want.reads()).and_then(|all| all.iter().find(|c| few(if want.reads() { Want::See(std::slice::from_ref(*c)) } else { Want::Change(Some(std::slice::from_ref(*c))) })));
            let what = match col {
                _ if asks.to == May::Add => "one".into(),
                Some(c) => format!("`.{c}`"),
                None => an(&t.name),
            };
            let line = match col {
                Some(c) => format!("{word} .{c} by"),
                None if word == "change" => "change .title by".into(),
                None => format!("{word} by"),
            };
            let codes = !coded && wants.iter().all(|w| self.by_code(&r, *w));
            let help = match everyone {
                _ if codes => format!("A line there is about whoever has a code. Take that from the address, and write `{} with query.code`.", t.name),
                true => format!("Say it there, like `{line} everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`."),
                false if t.name == "User" => format!("Say who may, like `{line} User where .admin`."),
                false => format!("Say who may, like `{line} Member.person`, `{line} .{}` or `{line} signed_in`.", person(t)),
            };
            self.err("OP301", format!("No line in {} lets {whom} {word} {what}.", t.name), w.s).help = Some(help);
            return None;
        }
        // Nobody adds something to what they cannot see.
        let all = |x: Open| x.crowd == Crowd::Everyone || coded && x.code;
        let sees = |to: &Table| self.reach.get(to.name.as_str()).is_some_and(|r| all(r.by[1]));
        // Or everyone may change something there, and that is what a line goes by.
        let goes = |c: &str, to: &Table| self.reach.get(to.name.as_str()).is_some_and(|x| {
            r.lines.iter().any(|l| l.rule.may.contains(&May::Add) && matches!(&l.via, Via::Parent(by, _) if *by == c) && all(x.of(Want::Add.above(l))))
        });
        let must = |c: &&str| self.col(t, c).is_some_and(|c| !matches!(c.ty, Ty::Opt(_))) && !q.fields.iter().any(|f| f.0 == **c && self.made_here(&f.2));
        let hidden = if everyone && op == "insert" { self.above(t).into_iter().filter(must).find_map(|c| Some((c, self.leads(t, c).filter(|to| !sees(to) && !goes(c, to))?))) } else { None };
        if let Some((c, to)) = hidden {
            self.err("OP301", format!("This never works, because not everyone may read the {} in `{c}`, and nobody can add something to what they cannot see.", to.name), w.s).help =
                Some(format!("Say in {} who may read it, like `read by everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`.", to.name));
            return None;
        }
        Some(asks)
    }
    /// Refuses a query about some columns that others may see or change, and some
    /// that they may not. It would only work for the owner, and nobody would notice.
    fn mixed(&mut self, t: &'p Table, r: &Rights<'p>, (about, wants): (&About, &[Want]), w: &Whom, asks: &Asks) -> bool {
        let everyone = asks.who.is_none();
        // What this takes, column by column.
        let mut all: Vec<(Want, Option<&str>, &str)> = vec![];
        for want in wants {
            let (each, word) = match want {
                Want::Read | Want::See(_) => (Want::See(&[]), "read"),
                Want::Change(_) => (Want::Change(None), "change"),
                Want::Delete => (Want::Delete, "delete"),
                _ => continue,
            };
            match want.cols() {
                Some(cols) => all.extend(cols.iter().map(|c| (each, Some(*c), word))),
                None => all.push((each, None, word)),
            }
        }
        let (whole, want) = (r.parted.is_some() && about.looks.is_none(), wants[0]);
        let may = |(each, c, _): &(Want, Option<&str>, &str)| r.that(*each, *c).iter().any(|l| !everyone || self.crowd(l, *each, asks.code.is_some()) == Crowd::Everyone);
        let (yes, no): (Vec<_>, Vec<_>) = all.into_iter().partition(may);
        let (Some((_, can, does)), Some((_, cannot, not))) = (yes.first(), no.first()) else { return true };
        let text = |word: &str, c: &Option<&str>| c.map_or_else(|| format!("{word} {}", an(&t.name)), |c| format!("{word} `.{c}`"));
        let (yes, no) = (text(does, can), text(not, cannot));
        let (can, cannot) = (can.unwrap_or("title"), cannot.unwrap_or("title"));
        let only = match r.own(want) {
            Some(_) if !everyone && r.account => "this only works for their own account",
            Some(_) if !everyone => "this only works for the owner",
            _ => "this never works",
        };
        let user = &asks.name;
        let add = match whole {
            true => format!("Load only what they may read: `db.all({} for {user} into Line {{ {can}: .{can} }} ...)`, with a `type Line` that has those fields.", t.name),
            false if does == not => format!("Add `.{cannot}` to that line in the table."),
            false => format!("Say there that they may {no} too."),
        };
        let help = match r.own(want) {
            Some(Via::Person(o)) if !everyone => format!("{add} Or if only {} may do this, write `.{o} == {user}.id` in the `where`, without `for`.", if r.account { "the person it is for" } else { "the owner" }),
            _ if whole || does != not => add,
            _ => format!("Add `.{cannot}` to that line in the table, or {does} it in a query of its own."),
        };
        self.err("OP301", format!("A line in {} lets others {yes}, but none lets them {no}, so {only}.", t.name), w.s).help = Some(help);
        false
    }
    /// How many people a line can be about. With a code, someone was given that.
    fn crowd(&self, l: &Line, want: Want, coded: bool) -> Crowd {
        match &l.via {
            Via::Everyone => Crowd::Everyone,
            Via::SignedIn => Crowd::SignedIn,
            Via::Code(_) => if coded { Crowd::Everyone } else { Crowd::Nobody },
            Via::Parent(_, to) => self.reach.get(to.name.as_str()).map_or(Crowd::Nobody, |r| match r.of(want.above(l)) {
                x if coded && x.code => Crowd::Everyone,
                x => x.crowd,
            }),
            _ => Crowd::Some,
        }
    }
    /// How many people may do this with some rows of a table.
    fn reach_of(&self, r: &Rights, want: Want, coded: bool) -> Crowd {
        let own = match r.own(want) {
            Some(Via::Parent(_, to)) => self.reach.get(to.name.as_str()).map_or(Crowd::Nobody, |r| r.own),
            Some(_) => Crowd::Some,
            None => Crowd::Nobody,
        };
        let most = |col: Option<&str>| r.that(want, col).iter().map(|l| self.crowd(l, want, coded)).max().unwrap_or(Crowd::Nobody);
        own.max(match want.cols() {
            Some(cols) => cols.iter().map(|c| most(Some(c))).min().unwrap_or(Crowd::Nobody),
            None => most(None),
        })
    }
    /// Whether one of the lines that let someone do this is such a one, for each of
    /// the columns that it is about.
    fn lines_like(&self, r: &Rights, want: Want, is: &dyn Fn(&Line) -> bool) -> bool {
        let any = |col: Option<&str>| r.that(want, col).iter().any(|l| is(l));
        match want.cols() {
            Some(cols) => cols.iter().any(|c| any(Some(c))),
            None => any(None),
        }
    }
    /// Whether a code can give someone this right.
    fn by_code(&self, r: &Rights, want: Want) -> bool {
        self.lines_like(r, want, &|l| match &l.via {
            Via::Code(_) => true,
            Via::Parent(_, to) => self.reach.get(to.name.as_str()).is_some_and(|r| r.of(want.above(l)).code),
            _ => false,
        })
    }
    /// Whether some accounts can do this with all rows.
    fn by_account(&self, r: &Rights, want: Want) -> bool {
        self.lines_like(r, want, &|l| match &l.via {
            Via::Account(..) => true,
            Via::Parent(_, to) => self.reach.get(to.name.as_str()).is_some_and(|r| r.of(want.above(l)).account),
            _ => false,
        })
    }
    /// The column with the person that a row belongs to, and whether nobody else sees
    /// any of these rows. Then `for user` says as much as `.owner == user.id`.
    pub(super) fn person_of(&self, t: &Table) -> Option<(&'p str, bool)> {
        let Some(Via::Person(c)) = self.rights.get(t.name.as_str())?.own else { return None };
        Some((c, self.only_theirs(t)))
    }
    /// Whether `for user` only finds what is of that person, also through what they own: the
    /// payments of their orders.
    pub(super) fn only_theirs(&self, t: &Table) -> bool {
        let up = |r: &&Rc<Rights<'p>>| if let Some(Via::Parent(_, up)) = r.own { self.rights.get(up.name.as_str()) } else { None };
        let all: Vec<_> = std::iter::successors(self.rights.get(t.name.as_str()), up).take(MOST_ASKED).collect();
        all.last().is_some_and(|r| matches!(r.own, Some(Via::Person(_)))) && all.iter().all(|r| r.lines.iter().all(|l| !l.reads && l.rule.may == [May::Add]))
    }
    /// The conditions of the lines that let more or less everyone do this, or
    /// `None` if there are none. Then the right itself says where the rows are, and
    /// an index finds them by that. Where all rows can be such, it is an empty one.
    pub(super) fn open_to_all(&self, op: &str, t: &Table, q: &Query) -> Option<Vec<Option<&'p Expr>>> {
        let w = q.whom.as_ref()?;
        // Nothing says who may see these rows, so everyone does.
        let Some(r) = self.rights.get(t.name.as_str()) else { return Some(vec![None]) };
        let about = About::new(op, does(op).or(w.to.map(|t| t.0)).unwrap_or(May::Read), q);
        let want = about.want(r);
        // For some accounts, all rows are.
        if self.by_account(r, want) {
            return Some(vec![None]);
        }
        if self.reach_of(r, want, false) < Crowd::SignedIn {
            return None;
        }
        let open: Vec<_> = r.that(want, None).into_iter().filter(|l| l.enough(want) && self.crowd(l, want, false) >= Crowd::SignedIn).map(|l| l.when().filter(|_| l.via.above().is_none())).collect();
        Some(if open.iter().any(Option::is_none) { vec![None] } else { open })
    }

    // ---- the condition for the database -------------------------------------

    /// What the conditions of a query say about the columns that a right can go by.
    fn row_of(&mut self, t: &'p Table, tests: &[&'p Expr], asks: &Asks, ps: &mut Params<'p>) -> At {
        let mut at = At::table(t);
        let mut same: HashSet<&str> = HashSet::new();
        for e in tests.iter().flat_map(|e| crate::walk::row(Op::And, e)) {
            let E::Bin(Op::Eq, a, b) = &e.k else { continue };
            let (c, e) = match (&a.k, &b.k) {
                (E::Col(c), _) if !has_col(b) => (c, &**b),
                (_, E::Col(c)) if !has_col(a) => (c, &**a),
                _ => continue,
            };
            same.insert(c);
            if self.is_who(e, asks) || asks.code.as_ref().is_some_and(|code| self.quiet(|g| g.expr(e, None)) == *code) {
                at.me.push(c.clone());
            }
            if does(&asks.op).is_none() && self.was_given(e, asks) {
                at.seen.push(c.clone());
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
    /// Whether `e` is the id of a row that the same person was given a moment ago.
    /// To read what belongs to that, nobody has to ask again.
    fn was_given(&self, e: &Expr, asks: &Asks) -> bool {
        matches!(&e.k, E::Field(b, n, _) if n == "id" && matches!(&b.k, E::Name(n) if self.names.find(n).is_some_and(|v| v.seen.as_ref().is_some_and(|s| asks.same(s)))))
    }
    /// For whom `e` loads one whole row, with which code. That says nothing if those
    /// can be others later, or if their right can be gone by then.
    pub(super) fn given(&mut self, e: &'p Expr) -> Option<Seen> {
        let e = if let E::Try(e) = &e.k { e } else { e };
        let w = match &e.k {
            E::Db(op, q) if op == "one" && q.into.is_none() => q.whom.as_ref()?,
            _ => return None,
        };
        let mut same = !self.writes;
        w.who.iter().chain(&w.code).for_each(|e| crate::walk::expr(e, &mut |e| if let E::Name(n) = &e.k { same &= self.find(n).is_none_or(|v| !v.var) }));
        if !same {
            return None;
        }
        let mut rust = |e: &'p Expr| self.quiet(|g| g.expr(e, None));
        let who = w.who.as_ref().map(|e| match rust(e) {
            (Ty::Opt(_), code) => format!("{code}.map(|u| u.c_id)"),
            (_, code) => format!("{code}.c_id"),
        });
        Some((who, w.code.as_ref().map(|e| rust(e).1)))
    }
    /// What a query needs next to its `where`, so that it only finds what whoever
    /// asks may see or change. `new` has the SQL for what the columns get.
    pub(crate) fn right(&mut self, t: &'p Table, q: &'p Query, asks: &Asks, new: &[(&String, String)], ps: &mut Params<'p>) -> Right {
        let op = asks.op.as_str();
        let about = About::new(op, asks.to, q);
        let points = if op == "insert" || op == "update" { self.points(t, q) } else { vec![] };
        let moves = op == "insert" || op == "update" && (!points.is_empty() || self.above(t).iter().any(|c| about.sets.contains(c)));
        let tests: Vec<_> = q.filter.iter().collect();
        let mut rows = Rows { old: (op != "insert").then(|| self.row_of(t, &tests, asks, ps)), new: moves.then(|| self.new_row(t, q, asks, new, ps)) };
        let mut all = vec![];
        if let Some(r) = self.rights.get(t.name.as_str()).cloned().filter(|_| !(op == "insert" && self.starts(t))) {
            let wants = about.needs(&r);
            all.push(self.allowed(t, wants[0], &rows, asks, ps));
            // What it looks at is the row as it is now.
            let new = rows.new.take();
            // Each side of an `or` has a right of its own next to it, and if not, all of
            // the query takes that.
            let sides = about.sides.iter().filter(|s| about.splits(&r) && !s.1.is_empty() && !ps.splits(s.0)).map(|s| Want::See(&s.1));
            let more: Vec<_> = wants[1..].iter().copied().chain(sides).collect();
            all.extend(more.into_iter().map(|w| self.allowed(t, w, &rows, asks, ps)).collect::<Vec<_>>());
            rows.new = new;
        }
        for (Else { t: to, link, .. }, new) in points.iter().zip(rows.new.iter().cycle()) {
            // Whoever sees something of a row knows its id, and can point to it.
            let c = link.unwrap_or("id");
            let may = self.by(t, Source { via: &Via::Parent(c, to), when: None, up: Want::See(&[]) }, new, asks, ps);
            let empty = matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))).then(|| Right::one(format!("{} IS NULL", new.col(t, c))));
            all.push(Right::any(empty.into_iter().chain([may])));
        }
        Right::all(all)
    }
    /// Whether each side of an `or` in this query needs a right of its own.
    pub(crate) fn splits(&self, op: &str, t: &Table, q: &'p Query) -> bool {
        self.rights.get(t.name.as_str()).is_some_and(|r| About::new(op, May::Read, q).splits(r))
    }
    /// What has to be true of a row before whoever asks may see what one side of an
    /// `or` looks at. If that calculates, it is not known yet what else that side says.
    pub(crate) fn side(&mut self, t: &'p Table, q: &'p Query, (e, late): (&'p Expr, bool), asks: &Asks, ps: &mut Params<'p>) -> Right {
        let cols = looked(&[e], true);
        if cols.is_empty() {
            return Right::Always;
        }
        let tests: Vec<_> = q.filter.iter().chain((!late).then_some(e)).collect();
        let old = Some(self.row_of(t, &tests, asks, ps));
        self.allowed(t, Want::See(&cols), &Rows { old, new: None }, asks, ps)
    }
    /// What has to be true of a row that a query gets to by a column, before whoever
    /// asks may see this of it.
    pub(crate) fn beyond(&mut self, b: &Beyond<'p>, asks: &Asks, ps: &mut Params<'p>) -> Right {
        self.allowed(b.t, Want::See(&b.cols), &Rows { old: Some(b.at.clone()), new: None }, asks, ps)
    }
    /// Whether that takes no right: everyone may see that table, or whoever sees the
    /// row before it sees this one too, because that is where their right comes from.
    pub(crate) fn is_open(&self, from: &Table, link: &str, to: &Table) -> bool {
        if to.name != "User" && !self.guarded(to) {
            return true;
        }
        let (Some(r), Some(above)) = (self.rights.get(from.name.as_str()), self.rights.get(to.name.as_str())) else { return false };
        let there = |v: &Via| matches!(v, Via::Parent(c, _) if *c == link);
        let (want, all) = ([link], above.parted.is_none());
        let want = Want::See(&want);
        let lines = r.that(want, Some(link));
        let whole = |l: &&Line| there(&l.via) && (all || matches!(want.above(l), Want::Read));
        (r.own.is_some() || !lines.is_empty()) && r.own.iter().all(there) && lines.iter().all(whole)
    }
    /// The columns that a query follows to other rows, and that not everyone may see
    /// who finds a row with it.
    pub(crate) fn hidden(&self, op: &str, t: &'p Table, q: &'p Query) -> Vec<&'p str> {
        let parted = self.rights.get(t.name.as_str()).is_some_and(|r| r.parted.is_some());
        let Some(looks) = About::new(op, May::Read, q).looks.filter(|_| parted) else { return vec![] };
        let mut all = vec![];
        worked(op, q).for_each(|e| crate::sql::paths(e, &mut |way| {
            let (c, here) = (way[0].0, self.lines_about(t, way[0].0));
            let sure = looks.iter().any(|x| self.lines_about(t, x).iter().all(|i| here.contains(i)));
            if !sure && !all.contains(&c) {
                all.push(c);
            }
        }));
        all
    }
    /// Which lines of a table let others see this column. The same ones, the same
    /// people.
    pub(crate) fn lines_about(&self, t: &Table, c: &str) -> Vec<usize> {
        let see = Want::See(&[]);
        let all = self.rights.get(t.name.as_str()).filter(|r| r.parted.is_some());
        all.map_or(vec![], |r| (0..r.lines.len()).filter(|i| r.lines[*i].counts(see) && r.lines[*i].covers(see, c)).collect())
    }
    /// Refuses a way to something that whoever asks can never see.
    pub(crate) fn can_see(&mut self, t: &'p Table, c: &str, s: Span, asks: &Asks) -> bool {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return true };
        if r.broken {
            return false;
        }
        let want = Want::See(std::slice::from_ref(&c));
        let lines = !r.that(want, Some(c)).is_empty() || c == "id";
        if self.reach_of(&r, want, asks.code.is_some()) >= asks.least() && (lines || !r.account) {
            return true;
        }
        let whom = if asks.who.is_none() { asks.whom() } else { "others" };
        let so = if r.account && asks.who.is_some() { ", so this is only there for their own account" } else { "" };
        let help = match asks.who {
            None if r.account => format!("`read .{c} by everyone`"),
            None => "`read by everyone`, with a `where` if that is not for all of them".into(),
            Some(_) => format!("`read .{c} by signed_in` or `read .{c} by everyone`"),
        };
        self.err("OP301", format!("No line in {} lets {whom} read `.{c}`{so}.", t.name), s).help = Some(format!("Leave it out. Or if they may know it, say it there, like {help}."));
        false
    }
    /// The columns of a row as it gets. What an update leaves alone stays what it is.
    fn new_row(&mut self, t: &'p Table, q: &'p Query, asks: &Asks, new: &[(&String, String)], ps: &Params<'p>) -> At {
        let mut at = At { one: true, ..At::table(t) };
        for (c, _, e) in &q.fields {
            let to = [(self.is_who(e, asks), &mut at.me), (self.made_here(e), &mut at.made), (!matches!(e.k, E::None), &mut at.set)];
            to.into_iter().filter(|t| t.0).for_each(|t| t.1.push(c.clone()));
        }
        for c in &t.cols {
            // Without a type, the database would guess one for a fixed value.
            let sql = match new.iter().find(|n| *n.0 == c.name) {
                Some((_, sql)) if sql.starts_with('$') => sql.clone(),
                Some((_, sql)) => format!("({sql}){}", ps.says(&c.ty)),
                None if asks.op == "insert" => format!("NULL{}", ps.says(&c.ty)),
                None => continue,
            };
            at.known.push((c.name.clone(), sql));
        }
        at
    }

    /// Who may do this with these rows: the owner, and whom a line names.
    fn allowed(&mut self, t: &'p Table, want: Want, rows: &Rows, asks: &Asks, ps: &mut Params<'p>) -> Right {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return Right::Never };
        let want = r.each(want);
        let lines = |g: &mut Self, col: Option<&str>, ps: &mut Params<'p>| -> Vec<Right> {
            r.that(want, col).into_iter().map(|l| g.from(t, Source { via: &l.via, when: l.when(), up: want.above(l) }, rows, asks, ps)).collect()
        };
        // Whoever owns an album may also change it.
        let all = |own: &Via, col: Option<&str>| r.that(want, col).iter().any(|l| l.when().is_none() && l.via.same(own));
        let own = r.own(want).filter(|own| match (want, want.cols()) {
            (Want::Own | Want::Change(_), _) if want.cols().is_some() || matches!(want, Want::Own) => true,
            (_, Some(cols)) => !cols.iter().all(|c| all(own, Some(c))),
            _ => !all(own, None),
        });
        let own = own.map(|own| self.from(t, Source { via: own, when: None, up: Want::Own }, rows, asks, ps));
        let others = match (want, want.cols()) {
            (Want::Own, _) => vec![],
            (_, Some(cols)) => {
                // Each column needs a line, and those of the same lines need them once.
                let by = |c: &str| -> Vec<usize> { (0..r.lines.len()).filter(|i| r.lines[*i].counts(want) && r.lines[*i].covers(want, c)).collect() };
                let mut each: Vec<(Vec<usize>, &str)> = cols.iter().map(|c| (by(c), *c)).collect();
                each.sort_unstable();
                each.dedup_by(|a, b| a.0 == b.0);
                // What is enough for one column can be enough for another one too.
                let less = |a: &[usize], b: &[usize]| a.len() < b.len() && a.iter().all(|i| b.contains(i));
                let sets: Vec<Vec<usize>> = each.iter().map(|e| e.0.clone()).collect();
                each.retain(|e| !sets.iter().any(|s| less(s, &e.0)));
                let all: Vec<Right> = if each.iter().any(|e| e.0.is_empty()) { vec![Right::Never] } else { each.iter().map(|e| Right::any(lines(self, Some(e.1), ps))).collect() };
                vec![Right::all(all)]
            }
            _ => lines(self, None, ps),
        };
        Right::any(own.into_iter().chain(others))
    }
    /// Whether one source lets them do it with these rows. For a new row, and for
    /// one that hangs on something else then, that has to be theirs to use as well.
    fn from(&mut self, t: &'p Table, source: Source<'_, 'p>, rows: &Rows, asks: &Asks, ps: &mut Params<'p>) -> Right {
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
    /// Whether they may at least see something of what a new row hangs on, other
    /// than by the column that gives them the right.
    fn hangs(&mut self, t: &'p Table, but: Option<&str>, new: &At, asks: &Asks, ps: &mut Params<'p>) -> Right {
        let Some(r) = self.rights.get(t.name.as_str()).cloned() else { return Right::Never };
        let mut all = vec![];
        for c in self.above(t) {
            let is = |l: &[String]| l.iter().any(|s| s == c);
            if but == Some(c) || !is(&new.set) || is(&new.made) {
                continue;
            }
            let may = match self.leads(t, c) {
                Some(to) if self.guarded(to) => self.by(t, Source { via: &Via::Parent(c, to), when: None, up: Want::See(&[]) }, new, asks, ps),
                // Nobody has it, so it is for who is in one of the lists for it.
                _ => Right::any(r.lines.iter().filter(|l| l.via.above() == Some(c)).map(|l| self.by(t, Source { via: &l.via, when: None, up: Want::Read }, new, asks, ps)).collect::<Vec<_>>()),
            };
            let empty = matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))).then(|| Right::one(format!("{} IS NULL", new.col(t, c))));
            all.push(Right::any(empty.into_iter().chain([may])));
        }
        Right::all(all)
    }
    /// One source of a right, as a condition on the row `at` of `t`.
    fn by(&mut self, t: &'p Table, Source { via, when, up }: Source<'_, 'p>, at: &At, asks: &Asks, ps: &mut Params<'p>) -> Right {
        let from = |t: &Table, a: &str| format!("{} {a}", t.sql());
        // A column in the table `t` that is called `a` here.
        let col = |t: &Table, a: &str, c: &str| format!("{a}.\"{}\"", t.column(c));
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
            Via::Account(e, text) => {
                let Some((ty, _)) = &asks.who else { return Right::Never };
                let i = ps.roles.iter().position(|r| r.text == *text).unwrap_or_else(|| {
                    let test = match ty {
                        Ty::Opt(_) => format!("{}.is_some_and(|u| {})", asks.account, self.quiet(|g| g.like(e, "u"))),
                        _ => self.quiet(|g| g.like(e, &asks.account)),
                    };
                    ps.roles.push(Role { text: text.clone(), test, is: false });
                    ps.roles.len() - 1
                });
                if ps.roles[i].is { Right::Always } else { Right::Never }
            }
            Via::Code(c) => match &asks.code {
                None => Right::Never,
                // A row can have a short one that somebody chose, from another program or
                // from an older version of this one. Rows that nobody has shared often
                // have an empty one.
                Some((Ty::Text, _)) if !t.theirs && at.me.iter().any(|m| m == c) => Right::one(format!("char_length({}) >= {SHORTEST_KEY}", at.col(t, c))),
                Some((ty, code)) => {
                    let (col, code) = (at.col(t, c), ps.again(ty, code));
                    Right::one(format!("({} AND char_length({col}) >= {SHORTEST_KEY})", ps.same((t, c), &col, &code)))
                }
            },
            Via::Person(c) => match asks.who {
                None => Right::Never,
                Some(_) if at.me.iter().any(|m| m == c) => Right::Always,
                Some(_) => Right::one(format!("{} = {}", at.col(t, c), asks.me(ps).unwrap_or_default())),
            },
            Via::Parent(..) if made => Right::Always,
            Via::Parent(c, _) if up.reads() && at.seen.iter().any(|s| s == c) => Right::Always,
            Via::Parent(c, to) => {
                let (x, a) = (at.col(t, c), ps.alias());
                // Most rows can be open to all, and then a list of them is long.
                let row = at.single(c) || self.rights.get(to.name.as_str()).is_some_and(|r| self.reach_of(r, up, false) >= Crowd::SignedIn);
                let known = if row { vec![("id".into(), x.clone())] } else { vec![] };
                let inside = Rows { old: Some(At { of: format!("{a}."), known, one: row, ..At::default() }), new: None };
                match self.allowed(to, up, &inside, asks, ps) {
                    Right::Always if matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))) => Right::one(format!("{x} IS NOT NULL")),
                    Right::If(test) => {
                        let test = Right::If(test).test().unwrap_or_default();
                        Right::one(match row {
                            true => format!("EXISTS (SELECT{} FROM {} WHERE {} AND {test})", ps.one(), from(to, &a), ps.same((t, c), &id_of(to, &a), &x)),
                            false => ps.among((t, c), &x, &id_of(to, &a), &format!("FROM {} WHERE {test}", from(to, &a))),
                        })
                    }
                    known => known,
                }
            }
            Via::Listed { .. } if made => return Right::Always,
            Via::Listed { table, person, link, way, .. } => {
                let Some(me) = asks.me(ps) else { return Right::Never };
                let first = way.first().map_or("id", |w| w.1);
                let (x, a) = (at.col(t, first), ps.alias());
                // From the list to where the way starts, one table for each step but the first.
                let (mut tables, mut end) = (from(table, &a), col(table, &a, link));
                for (of, c) in way.iter().skip(1).rev() {
                    let b = ps.alias();
                    _ = write!(tables, " JOIN {} ON {}", from(of, &b), ps.same((of, c), &col(of, &b, c), &end));
                    end = id_of(of, &b);
                }
                let mut test = format!("{} = {me}", col(table, &a, person));
                if let Some(e) = when {
                    _ = write!(test, " AND {}", self.test(table, e, At { of: format!("{a}."), ..At::default() }, ps));
                }
                return Right::one(match at.single(first) {
                    true => format!("EXISTS (SELECT{} FROM {tables} WHERE {} AND {test})", ps.one(), ps.same((t, first), &end, &x)),
                    false => ps.among((t, first), &x, &end, &format!("FROM {tables} WHERE {test}")),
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
    fn test(&mut self, t: &'p Table, e: &'p Expr, at: At, ps: &mut Params<'p>) -> String {
        let (names, used) = (std::mem::take(&mut self.names), self.used.clone());
        // Another program can have a choice there that this one does not know. What that
        // means is not known either, so nobody gets a right by it.
        let mut known = vec![];
        crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k {
            if let Some(Ty::Enum(n)) = self.col(t, c).filter(|_| t.theirs).map(|c| bare(&c.ty)) {
                let col = at.col(t, c);
                let none = if matches!(self.col(t, c).map(|c| &c.ty), Some(Ty::Opt(_))) { format!("{col} IS NULL OR ") } else { String::new() };
                let is = format!(" AND ({none}{col} IN ({}))", crate::sql::choices(self.p, n));
                if !known.contains(&is) {
                    known.push(is);
                }
            }
        });
        let place = self.place.replace(at);
        let sql = self.quiet(|g| g.truth(t, e, ps, false));
        (self.names, self.used, self.place) = (names, used, place);
        if known.is_empty() { sql } else { format!("({sql}{})", known.concat()) }
    }
}

/// A column of a table with a person in it, for an example.
fn person(t: &Table) -> &str {
    t.cols.iter().find(|c| matches!(bare(&c.ty), Ty::Id(to) if to == "User")).map_or("author", |c| &c.name)
}
/// Whether nobody reads more of a table than what its lines say.
fn parted(t: &Table) -> bool {
    t.name == "User" || t.rules.iter().any(|r| !r.reads.is_empty())
}
/// `a Paper`, `an Album`.
fn an(name: &str) -> String {
    // "User" and "Unit" are spoken with a "you".
    let you = name.starts_with("Us") || name.starts_with("Uni");
    format!("{} {name}", if name.starts_with(['A', 'E', 'I', 'O', 'U']) && !you { "an" } else { "a" })
}
/// Whether there can be an id in a value, also of a row in another table.
fn holds_ids(t: &Ty) -> bool {
    match bare(t) {
        Ty::Id(_) => true,
        Ty::List(t) | Ty::Map(_, t) => holds_ids(t),
        Ty::Row(_) => true,
        _ => false,
    }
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
