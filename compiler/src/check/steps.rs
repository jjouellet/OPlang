//! Which choice of an enum may follow which, like `Approved then Paid`. A new row
//! starts with a choice that is written in the program. From there on, the database
//! only lets a change through that is one of those steps, by what the row has at that
//! moment. A change that never is one is an error here already.

use super::*;

/// What a column can have: one of the choices, or `none`.
type Has<'p> = Option<&'p str>;

/// All that a value can be, if those are choices that are written there: `Status.Paid`,
/// or `if ok { Status.Approved } else { Status.Rejected }`.
fn choices_in(e: &Expr) -> Option<Vec<Has<'_>>> {
    fn all<'p>(of: impl Iterator<Item = &'p Expr>) -> Option<Vec<Has<'p>>> {
        Some(of.map(choices_in).collect::<Option<Vec<_>>>()?.concat())
    }
    match &e.k {
        E::None => Some(vec![None]),
        E::Field(on, n, _) if matches!(&on.k, E::Name(t) if t.starts_with(|c: char| c.is_ascii_uppercase())) => Some(vec![Some(n)]),
        // In a condition, this is a list of what it can be.
        E::List(these) => all(these.iter()),
        E::If(yes, no) => all(yes.iter().map(|y| &y.1).chain([&**no])),
        E::Match(_, arms) => all(arms.iter().map(|a| &a.2)),
        _ => None,
    }
}
/// Whether a value only comes out of columns, like `.status` or `.order.status ??
/// Status.Draft`.
fn copied(e: &Expr) -> bool {
    match &e.k {
        E::Col(_) => true,
        E::Bin(Op::Else, a, b) => copied(a) && (copied(b) || choices_in(b).is_some()),
        E::Field(on, ..) => copied(on),
        _ => false,
    }
}
/// What a column can have in the rows that a query finds, if its condition names
/// that: `.status == Status.Draft`, or `.status in [Status.Draft, Status.Sent]`.
fn named<'p>(e: &'p Expr, col: &str) -> Option<Vec<Has<'p>>> {
    let it = |e: &Expr| matches!(&e.k, E::Col(c) if c == col);
    match &e.k {
        E::Bin(Op::And, a, b) => match (named(a, col), named(b, col)) {
            (Some(a), Some(b)) => Some(a.into_iter().filter(|x| b.contains(x)).collect()),
            (a, b) => a.or(b),
        },
        E::Bin(Op::Or, a, b) => Some([named(a, col)?, named(b, col)?].concat()),
        E::Bin(Op::Eq, a, b) if it(a) => choices_in(b),
        E::Bin(Op::Eq, a, b) if it(b) => choices_in(a),
        E::Bin(Op::In, a, b) if it(a) => choices_in(b),
        _ => None,
    }
}

/// The choices inside of the record that `ty` is, or that a list has, each with the type
/// that it is a field of.
fn choices_inside<'p>(p: &'p Program, ty: &'p Ty, seen: &mut HashSet<&'p str>, found: &mut Vec<(&'p Table, &'p Column)>) {
    let item = if let Ty::List(of) = bare(ty) { bare(of) } else { bare(ty) };
    let Ty::Row(n) = item else { return };
    let Some(t) = p.tables.iter().find(|t| !t.stored && t.name == *n && seen.insert(&t.name)) else { return };
    for c in &t.cols {
        if let Ty::Enum(_) = bare(&c.ty) {
            found.push((t, c));
        } else {
            choices_inside(p, &c.ty, seen, found);
        }
    }
}
/// The same for all records that an update of `t` changes, and where it does.
pub(crate) fn in_records<'p>(p: &'p Program, t: &'p Table, q: &'p Query) -> Vec<(&'p Table, &'p Column, Span)> {
    // With `.log = .log.concat([entry])`, all that was in the list stays as it is.
    let more = |to: &str, e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(on, m, _) if (m == "concat" || m == "without") && matches!(&on.k, E::Col(c) if c == to)));
    let col = |t: &'p Table, n: &str| t.cols.iter().find(|c| c.name == n);
    let mut out = vec![];
    let mut whole = |c: &'p Column, s: Span| {
        let mut found = vec![];
        choices_inside(p, &c.ty, &mut HashSet::new(), &mut found);
        out.extend(found.into_iter().map(|(t, c)| (t, c, s)));
    };
    q.fields.iter().filter(|f| !more(&f.0, &f.2)).filter_map(|f| Some((col(t, &f.0)?, f.2.s))).for_each(|(c, s)| whole(c, s));
    for path in &q.paths {
        let last = path.names.iter().try_fold((t, None), |(at, was): (_, Option<&'p Column>), (n, _)| {
            let at = match was.map(|c| bare(&c.ty)) {
                Some(Ty::Row(of)) => p.tables.iter().find(|t| !t.stored && t.name == *of)?,
                Some(_) => return None,
                None => at,
            };
            Some((at, Some(col(at, n)?)))
        });
        if let Some((of, Some(c))) = last {
            let mut found = vec![];
            if let Ty::Enum(_) = bare(&c.ty) { found.push((of, c)) } else { choices_inside(p, &c.ty, &mut HashSet::new(), &mut found) }
            out.extend(found.into_iter().map(|(t, c)| (t, c, path.value.s)));
        }
    }
    out
}

/// What the database looks at before it changes a column.
pub(crate) struct Step {
    /// True if the change is a step that may be made.
    pub test: String,
    /// A number, but working it out fails. The runtime knows the error.
    pub no: String,
}

/// What a program does with the columns that have a choice in them.
#[derive(Default)]
pub(crate) struct Moves<'p> {
    /// Some `db.update` sets them.
    set: Cols<'p>,
    /// It takes that from somewhere else than from other columns.
    given: Cols<'p>,
    /// They get a first choice that is written in the program, or one that has been
    /// through all of this in another column.
    begun: Cols<'p>,
}

impl<'p> Gen<'p> {
    /// Checks a column that says `in any order`.
    pub(super) fn any_order(&mut self, ty: &Ty, s: Span) {
        let of = if let Ty::Enum(n) = ty { self.p.find_enum(n) } else { None };
        if of.is_some_and(Enum::has_steps) {
            return;
        }
        let d = self.err("OP103", "Here, `in any order` is only for an enum that says which choice may follow which.", s);
        d.help = Some(match of {
            Some(Enum { free: Some(_), name, .. }) => format!("`enum {name}` says that already, for all columns."),
            Some(of) => format!("Say it for all columns: `enum {} in any order {{`.", of.name),
            None => "Leave it out.".into(),
        });
    }
    /// Checks what an enum says about the choices that may follow `from`.
    pub(super) fn steps_of(&mut self, of: &'p Enum, from: &'p Choice) {
        let mut seen = HashSet::new();
        for (n, s) in &from.then {
            if !self.p.has_choice(&of.name, n) {
                let known = self.others(of.choices.iter().map(|c| &c.name));
                self.unknown("OP101", &format!("choice in {}", of.name), n, *s, &known);
            } else if !seen.insert(n) {
                self.err("OP102", format!("`{n}` is listed twice."), *s);
            }
        }
        if let (Some(_), [(_, s), ..]) = (of.free, &from.then[..]) {
            self.err("OP102", format!("`enum {} in any order` lets each choice follow every other one, so this says nothing.", of.name), *s).help = Some("Leave out one of the two.".into());
        }
    }

    /// The columns that a value comes out of, if it only comes out of some.
    fn sources(&self, t: &'p Table, e: &'p Expr) -> Option<Vec<(&'p Table, &'p Column)>> {
        match &e.k {
            E::Col(n) => Some(vec![(t, self.col(t, n)?)]),
            E::Bin(Op::Else, a, b) => {
                let or = if choices_in(b).is_some() { vec![] } else { self.sources(t, b)? };
                Some([self.sources(t, a)?, or].concat())
            }
            E::Field(on, n, _) => {
                let [(_, Column { ty, .. })] = self.sources(t, on)?[..] else { return None };
                let to = if let Ty::Id(to) = bare(ty) { self.table(to)? } else { return None };
                Some(vec![(to, self.col(to, n)?)])
            }
            _ => None,
        }
    }
    fn moves(&mut self) -> &Moves<'p> {
        if self.moved.is_none() {
            let (p, mut all) = (self.p, vec![]);
            for s in p.routes.iter().flat_map(|r| &r.body).chain(p.funcs.iter().flat_map(|f| &f.body)) {
                crate::walk::stmt(s, &mut |e| match &e.k {
                    // What a query shows with `into` is not in the table.
                    E::Db(op, q) if op == "update" || op == "insert" => all.extend(q.fields.iter().map(|f| ((q.table.as_str(), f.0.as_str()), &f.2, op == "update"))),
                    _ => {}
                });
            }
            let set: Cols = all.iter().filter(|a| a.2).map(|a| a.0).collect();
            let given = all.iter().filter(|a| a.2 && !copied(a.1)).map(|a| a.0).collect();
            let first = |(at, e, _): &((&str, &str), &'p Expr, bool)| match choices_in(e) {
                Some(all) => all.iter().any(Option::is_some),
                None => self.table(at.0).is_some_and(|t| self.checked(&set, t, e)),
            };
            let begun = all.iter().filter(|a| first(a)).map(|a| a.0).collect();
            self.moved = Some(Moves { set, given, begun });
        }
        self.moved.get_or_insert_default()
    }
    /// Whether a value only comes out of columns that go by the steps as well. Others
    /// can have whatever a visitor has put there.
    fn checked(&self, set: &Cols<'p>, t: &'p Table, e: &'p Expr) -> bool {
        self.sources(t, e).is_some_and(|all| all.iter().all(|(t, c)| c.free.is_none() && set.contains(&(t.name.as_str(), c.name.as_str()))))
    }
    /// A new row cannot start just anywhere, or a visitor would say that it is paid.
    /// Where nothing changes the column later, it only notes something, like what
    /// another row had.
    pub(crate) fn first_choice(&mut self, t: &'p Table, c: &'p Column, e: &'p Expr) {
        let Ty::Enum(n) = bare(&c.ty) else { return };
        // A test is about rows that got there somehow, and no visitor chooses for it.
        let Some(of) = self.p.find_enum(n).filter(|of| of.has_steps() && c.free.is_none() && self.ret != Ret::Test) else { return };
        if choices_in(e).is_none() && self.moves().set.contains(&(t.name.as_str(), c.name.as_str())) {
            let first = of.choices.first().map_or("", |c| &c.name);
            self.err("OP408", format!("A new row starts with a choice that is written here, because `enum {n}` says which one may follow which."), e.s).help =
                Some(format!("Write it, like `{}: {n}.{first}`, or leave it out if the column has a default. If it can be one of several, pick it with `if` or `match`.", c.name));
        }
    }

    /// Whether a change ends the request when the row has had it already, because no
    /// choice that it gets follows itself. Where the query only finds other rows, it
    /// changes none.
    pub(super) fn steps_once(&self, t: &Table, col: &str, e: &Expr, q: &Query) -> bool {
        let Some(c) = self.col(t, col).filter(|c| c.free.is_none()) else { return false };
        let of = if let Ty::Enum(n) = bare(&c.ty) { self.p.find_enum(n) } else { None };
        let Some(of) = of.filter(|of| of.has_steps() && of.free.is_none()) else { return false };
        let again = |n: &str| of.choices.iter().any(|c| c.name == n && c.then.iter().any(|t| t.0 == n));
        q.filter.as_ref().and_then(|f| named(f, col)).is_none() && choices_in(e).is_some_and(|all| all.iter().all(|n| n.is_some_and(|n| !again(n))))
    }

    /// What has to be true for a change of `c` in a row that the query finds. `old`
    /// and `new` are what it has and what it gets, as SQL.
    pub(crate) fn step(&mut self, (t, c): (&'p Table, &'p Column), (e, q): (&'p Expr, &'p Query), (old, new): (&str, &str), away: bool) -> Option<Step> {
        let Ty::Enum(n) = bare(&c.ty) else { return None };
        let of = self.p.find_enum(n)?;
        let (to, from) = (choices_in(e), q.filter.as_ref().and_then(|f| named(f, &c.name)));
        // Such a row has nothing there yet, and starts like a new one. And a test only
        // adds rows, so this is an error of its own.
        if of.free.or(c.free).is_some() || to.is_some() && from.as_ref().is_some_and(|f| f.iter().all(Option::is_none)) || self.ret == Ret::Test {
            return None;
        }
        if !of.has_steps() {
            self.ask_steps(of, c, e, &to, &from);
            return None;
        }
        let at = (t.name.as_str(), c.name.as_str());
        if !self.moves().given.contains(&at) {
            // Nobody can tell a note from a status like this, and one of them must not jump.
            if self.unsaid.insert(at) {
                self.err("OP408", format!("`.{}` only ever gets what another column has, so the table has to say whether it only notes that.", c.name), e.s).help = Some(format!(
                    "If so, like for what was there before, write `{}: {} in any order` in the table. If it says where the row stands, load the row with `lock`, and set the value from that. Then the steps of `enum {n}` count for it.",
                    c.name, show(&c.ty),
                ));
            }
            return None;
        }
        let steps: Vec<(&str, &str)> = of.choices.iter().flat_map(|a| a.then.iter().map(|b| (a.name.as_str(), b.0.as_str()))).collect();
        let text = |n: &str| crate::sql::text(of.choices.iter().find(|c| c.name == n).map_or(n, Choice::text));
        let maybe = matches!(c.ty, Ty::Opt(_)) && from.as_ref().is_none_or(|f| f.contains(&None));
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(a, b)| format!("({}, {})", text(a), text(b))).collect::<Vec<_>>().join(", ");
        let test = match &to {
            Some(to) => {
                let known = |n: &str| self.p.has_choice(&of.name, n);
                if to.iter().chain(from.iter().flatten()).flatten().any(|n| !known(n)) {
                    // That is an error already.
                    return None;
                }
                if to.contains(&None) {
                    self.err("OP408", format!("A row that has a choice of `enum {n}` never goes back to `none`."), e.s).help =
                        Some(format!("Give the enum a choice for that, and say there what it may follow. Or if this column only notes something, write `{}: {} in any order` in the table.", c.name, show(&c.ty)));
                    return None;
                }
                let to: Vec<&str> = to.iter().flatten().copied().collect();
                for b in &to {
                    if !maybe && !steps.iter().any(|s| s.1 == *b) {
                        let a = of.choices.iter().map(|c| c.name.as_str()).find(|a| a != b).unwrap_or(b);
                        self.err("OP408", format!("`enum {n}` does not say what {b} may follow, so no row ever gets it."), e.s).help =
                            Some(format!("Say it where the choices are, like `{a} then {b}`. A choice that rows only start with needs no update."));
                        return None;
                    }
                }
                let may = |a: &Has, b: &str| a.is_none_or(|a| steps.contains(&(a, b)));
                if let Some(from) = &from {
                    if let Some(a) = from.iter().flatten().find(|a| !to.iter().any(|b| may(&Some(a), b))) {
                        let leads: Vec<_> = of.choices.iter().filter(|a| to.iter().any(|b| may(&Some(&a.name), b))).map(|a| format!("{n}.{}", a.name)).collect();
                        let rows = match &leads[..] {
                            [] => String::new(),
                            [one] => format!("Only change rows that it may follow, with `.{} == {one}` in the `where`. ", c.name),
                            all => format!("Only change rows that it may follow, with `.{} in [{}]` in the `where`. ", c.name, all.join(", ")),
                        };
                        let then: Vec<&str> = steps.iter().filter(|s| s.0 == *a).map(|s| s.1).chain([to[0]]).collect();
                        self.err("OP408", format!("`enum {n}` does not let {} follow {a}, and this is for rows that have {a}.", to.join(" or ")), e.s).help =
                            Some(format!("{rows}If this is right as it is, say so where the choices are: `{a} then {}`.", then.join(" or ")));
                        return None;
                    }
                    if from.iter().all(|a| to.iter().all(|b| may(a, b))) {
                        return None;
                    }
                }
                let these: Vec<_> = steps.into_iter().filter(|s| to.contains(&s.1)).collect();
                let test = match &to[..] {
                    _ if these.is_empty() => "false".into(),
                    [_] => format!("{old} IN ({})", these.iter().map(|s| text(s.0)).collect::<Vec<_>>().join(", ")),
                    _ => format!("({old}, {new}) IN ({})", pairs(&these)),
                };
                if maybe { format!("{old} IS NULL OR {test}") } else { test }
            }
            // Whoever saves a form again changes nothing about it.
            None => {
                let start = maybe && self.moved.as_ref().is_some_and(|m| self.checked(&m.set, t, e));
                let begun = t.theirs || c.default.as_ref().is_some_and(|d| !matches!(d.k, E::None)) || self.moves().begun.contains(&at);
                if maybe && !start && !begun && self.unsaid.insert(at) {
                    self.err("OP408", format!("`.{0}` starts with `none`, and nothing in this program gives it a first choice. So this only works for what has `none` already.", c.name), e.s).help =
                        Some(format!("After `none`, only a choice that is written in the program can follow. Start it like that somewhere, with `set .{0} = {n}.{1}` where `.{0} == none`.", c.name, of.choices.first().map_or("", |c| &c.name)));
                }
                format!("{new} {} {old} OR {}({old}, {new}) IN ({})", if away { "<=>" } else { "IS NOT DISTINCT FROM" }, if start { format!("{old} IS NULL OR ") } else { String::new() }, pairs(&steps))
            }
        };
        // MySQL takes the type of the new value from what else can be there, so that has to be a text too.
        let no = if away { format!("CAST(CAST(CONCAT('op_step ', coalesce({old}, '')) AS SIGNED) AS CHAR)") } else { format!("('op_step ' || coalesce({old}, ''))::bigint") };
        Some(Step { test, no })
    }
    /// The database keeps a record as one value and does not look into it, so no choice
    /// in there goes by steps. Whoever writes the program has to know that.
    pub(crate) fn unwatched(&mut self, t: &'p Table, q: &'p Query) {
        // A test only adds rows, so this is an error of its own.
        let all = if self.ret == Ret::Test { vec![] } else { in_records(self.p, t, q) };
        for (within, c, s) in all {
            let Ty::Enum(n) = bare(&c.ty) else { continue };
            let Some(of) = self.p.find_enum(n).filter(|of| of.free.or(c.free).is_none()) else { continue };
            let steps = of.has_steps();
            if !self.unsaid.insert(if steps { (&within.name, &c.name) } else { (&of.name, "") }) {
                continue;
            }
            let free = if steps {
                format!("If it only notes something, say so in the type: `{}: {} in any order`.", c.name, show(&c.ty))
            } else {
                format!("If the order never matters, like for a size or a color, write `enum {n} in any order {{`.")
            };
            self.err("OP408", format!("This changes `.{}` inside of `{}`, where nothing looks at which choice may follow which.", c.name, within.name), s).help =
                Some(format!("If it says where something stands, give the table a column for it. {free}"));
        }
    }
    /// Says that an enum has to have steps, once for each.
    fn ask_steps(&mut self, of: &'p Enum, c: &'p Column, e: &'p Expr, to: &Option<Vec<Has<'p>>>, from: &Option<Vec<Has<'p>>>) {
        if !self.unsaid.insert((&of.name, "")) {
            return;
        }
        let one = |l: &Option<Vec<Has<'p>>>| l.iter().flatten().flatten().next().copied();
        // Without that, what fits here is for whoever knows what the choices mean.
        let like = one(from).zip(one(to)).map_or("`Sent then Paid or Lost`".into(), |(a, b)| format!("`{a} then {b}` for this one, with `or` between several"));
        self.err("OP408", format!("This changes `.{}`, but `enum {}` does not say which choice may follow which.", c.name, of.name), e.s).help = Some(format!(
            "Say it where the choices are, after each one that others may follow, like {like}. One that is the end has no `then`. Only if the order never matters, like for a role or a priority, write `enum {} in any order {{`.", of.name,
        ));
    }
}
