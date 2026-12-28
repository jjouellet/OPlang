//! Queries that read all of a table to find a few rows, because no index says
//! where those are. That is fast with a hundred rows, and not with a million.

use super::*;

/// What a query looks for.
#[derive(Clone)]
pub(super) struct Need<'p> {
    table: &'p Table,
    s: Span,
    /// Columns that have to be equal to something, or one of a few values.
    same: Vec<&'p str>,
    /// Columns that lie between two values, or on one side of one.
    range: Vec<&'p str>,
    /// Lists that have to have a value.
    lists: Vec<&'p str>,
    /// Conditions on the day of a time.
    days: Vec<Day<'p>>,
    /// Where one of several things has to be true: `.from == me or .to == me`.
    either: Vec<Vec<Need<'p>>>,
    /// What it looks for in the rows that these columns lead to.
    beyond: Vec<(&'p str, Need<'p>)>,
    order: Vec<(&'p str, bool)>,
    /// What keeps every index from sorting them: a column that can be `none`, in MySQL.
    never: Option<(&'p str, Span)>,
    /// Whether this is one of those, and not a whole query.
    side: bool,
}
impl<'p> Need<'p> {
    fn new(table: &'p Table, s: Span, side: bool) -> Self {
        Need { table, s, same: vec![], range: vec![], lists: vec![], days: vec![], either: vec![], beyond: vec![], order: vec![], never: None, side }
    }
    /// What `range` would be with the times in the place of their days. A column
    /// that has a value on both sides is there twice.
    fn ranges(&self) -> Vec<&'p str> {
        let days = self.days.iter().flat_map(|d| std::iter::repeat_n(d.col, if d.op == Op::Eq { 2 } else { 1 }));
        self.range.iter().copied().chain(days).collect()
    }
}
/// A column that has to lie between two values. That is mostly a small part.
fn between<'p>(range: &[&'p str]) -> Option<&'p str> {
    range.iter().enumerate().find(|(i, c)| range[..*i].contains(c)).map(|c| *c.1)
}
/// `.created.date() == day`, which an index on `.created` does not help with.
#[derive(Clone, Copy)]
struct Day<'p> {
    col: &'p str,
    op: Op,
    day: &'p Expr,
    /// The time zone in `.created.date_in(zone)`.
    zone: Option<&'p Expr>,
    /// The whole condition.
    s: Span,
    /// Whether the day is always there. An empty one has no start.
    sure: bool,
}
/// Columns, each with whether it runs downwards.
type Line<'p> = Vec<(&'p str, bool)>;
/// The indexes that there are, by their table and the column that they begin with.
#[derive(Default)]
struct Indexes<'p> {
    lines: HashMap<(&'p str, &'p str), Vec<Line<'p>>>,
    /// Lists that can be searched for a value.
    lists: Cols<'p>,
}

/// Whether many rows have the same in such a column, so that looking for one
/// value leaves most of the work to be done.
pub(super) fn few_values(t: &Ty) -> bool {
    matches!(bare(t), Ty::Bool | Ty::Enum(_))
}

/// `.created` and the zone in `.created.date_in(zone)`. If that is a column, each
/// row has a day of its own.
fn day_of(e: &Expr) -> Option<(&str, Option<&Expr>)> {
    let E::Call(f, args) = &e.k else { return None };
    match &f.k {
        E::Field(on, m, _) if (m == "date" || m == "date_in") && !args.iter().any(sql::has_col) => if let E::Col(c) = &on.k { Some((c, args.first())) } else { None },
        _ => None,
    }
}
/// Finds the table that a column leads to.
type Leads<'a, 'p> = &'a dyn Fn(&Table, &str) -> Option<&'p Table>;
fn conditions<'p>(e: &'p Expr, need: &mut Need<'p>, leads: Leads<'_, 'p>) {
    let col = |e: &'p Expr| if let E::Col(n) = &e.k { Some(n.as_str()) } else { None };
    // `.author.name == name` says something about a row of the other table.
    let far = |e: &'p Expr| sql::steps(e).filter(|s| s.len() > 1);
    if let E::Bin(op, a, b) = &e.k {
        let found = match op {
            Op::Eq | Op::In | Op::Lt | Op::Le | Op::Gt | Op::Ge if !sql::has_col(b) => far(a).map(|s| (s, *op != Op::Eq && *op != Op::In)),
            Op::Eq | Op::Lt | Op::Le | Op::Gt | Op::Ge if !sql::has_col(a) => far(b).map(|s| (s, *op != Op::Eq)),
            _ => None,
        };
        if let Some((steps, range)) = found {
            let (end, links) = steps.split_last().unwrap();
            let mut at = need;
            for (link, _) in links {
                let Some(to) = leads(at.table, link) else { return };
                let i = at.beyond.iter().position(|b| b.0 == *link).unwrap_or_else(|| {
                    at.beyond.push((link, Need::new(to, e.s, true)));
                    at.beyond.len() - 1
                });
                at = &mut at.beyond[i].1;
            }
            if range { &mut at.range } else { &mut at.same }.push(end.0);
            return;
        }
    }
    match &e.k {
        E::Bin(Op::And, a, b) => {
            conditions(a, need, leads);
            conditions(b, need, leads);
        }
        E::Bin(Op::Or, ..) => {
            need.either.push(crate::walk::row(Op::Or, e).into_iter().map(|e| {
                let mut side = Need::new(need.table, e.s, true);
                conditions(e, &mut side, leads);
                side
            }).collect());
        }
        E::Bin(op @ (Op::Eq | Op::Lt | Op::Le | Op::Gt | Op::Ge), a, b) if day_of(a).or(day_of(b)).is_some() => {
            let turned = match op {
                Op::Lt => Op::Gt,
                Op::Le => Op::Ge,
                Op::Gt => Op::Lt,
                Op::Ge => Op::Le,
                _ => Op::Eq,
            };
            match (day_of(a), day_of(b)) {
                (Some((col, zone)), None) if !sql::has_col(b) => need.days.push(Day { col, op: *op, day: b, zone, s: e.s, sure: false }),
                (None, Some((col, zone))) if !sql::has_col(a) => need.days.push(Day { col, op: turned, day: a, zone, s: e.s, sure: false }),
                _ => {}
            }
        }
        E::Bin(op, a, b) => match (op, col(a), col(b)) {
            (Op::Eq, Some(c), _) if !sql::has_col(b) => need.same.push(c),
            (Op::Eq, _, Some(c)) if !sql::has_col(a) => need.same.push(c),
            (Op::In, Some(c), _) if !sql::has_col(b) => need.same.push(c),
            (Op::In, _, Some(c)) => need.lists.push(c),
            (Op::Lt | Op::Le | Op::Gt | Op::Ge, Some(c), _) if !sql::has_col(b) => need.range.push(c),
            (Op::Lt | Op::Le | Op::Gt | Op::Ge, _, Some(c)) if !sql::has_col(a) => need.range.push(c),
            _ => {}
        },
        // With `any`, this has to be true for one of the values. With `all`, it is
        // about all of them at once, and no index knows that.
        E::Holds(false, c) => {
            let days = need.days.len();
            c.cond.iter().chain([&c.value]).for_each(|e| conditions(e, need, leads));
            need.days.truncate(days);
        }
        // A Bool on its own, and `.tags.has_any(list)`.
        E::Col(c) => need.same.push(c),
        E::Not(x) => need.same.extend(col(x)),
        E::Call(f, _) => if let E::Field(on, m, _) = &f.k {
            if m == "has_any" || m == "has_all" {
                need.lists.extend(col(on));
            }
        },
        _ => {}
    }
}

impl<'p> Gen<'p> {
    /// Remembers what this query looks for. Which index helps is decided when
    /// all of them are known.
    pub fn searches(&mut self, op: &str, t: &'p Table, q: &'p Query, s: Span) {
        // What someone may see is found by their right to it, other than what is
        // for everyone. That is found by the condition of such a line.
        let open = match q.whom {
            Some(_) => self.open_to_all(op, t, q).unwrap_or_default(),
            None => vec![None],
        };
        let limits = open.iter().all(Option::is_some) || q.whom.is_some() && open.is_empty();
        for when in open {
            let mut need = Need::new(t, s, false);
            q.filter.iter().chain(when).for_each(|e| conditions(e, &mut need, &|t, c| self.leads(t, c)));
            if op == "one" || op == "all" {
                // No index of this table has the columns of another one.
                need.order = q.order.iter().map_while(|o| if let E::Col(c) = &o.0.k { Some((c.as_str(), o.1)) } else { None }).collect();
                // There, an index has `none` at the other end.
                let ends = need.order.iter().position(|o| self.unlike(t, o.0)).map_or(need.order.len(), |i| i + 1);
                need.never = q.order[..ends].iter().filter(|_| self.p.away(t).is_some()).find_map(|(e, _)| {
                    let E::Col(c) = &e.k else { return None };
                    let empty = self.col(t, c).is_some_and(|c| matches!(c.ty, Ty::Opt(_)));
                    (empty && !self.leaves_out_none(q, e)).then_some((c.as_str(), e.s))
                });
            }
            for d in need.days.iter_mut().chain(need.either.iter_mut().flatten().flat_map(|n| &mut n.days)) {
                d.sure = self.quiet(|g| g.expr(d.day, None)).0 == Ty::Date;
            }
            if !self.is_right(&need) {
                continue;
            }
            // An update looks at each of its own rows, and then at where that leads.
            if op == "update" || op == "delete" {
                let sides = std::mem::take(&mut need.either);
                let (own, other): (Vec<_>, Vec<_>) = sides.into_iter().partition(|sides| sides.iter().all(|s| self.here(&need, s).is_some()));
                need.either = own;
                let mut beyond = std::mem::take(&mut need.beyond);
                if beyond.is_empty() && !limits && !self.looks_up(&need) {
                    if let Some(sides) = other.first() {
                        self.over_several(&need, sides);
                        continue;
                    }
                }
                if !beyond.is_empty() && !limits && !self.looks_up(&need) {
                    let (link, there) = beyond.swap_remove(0);
                    let col = there.same.iter().chain(&there.range).next().copied().unwrap_or("id");
                    let name = table_name(&there.table.name);
                    self.err("OP406", format!("This reads all of {}, because no index of it knows what is in {}.", t.name, there.table.name), there.s).help =
                        Some(format!("Load that row first, like `let {name} = db.one({} where .{col} == ...)?`, and compare with its id: `.{link} == {name}.id`.", there.table.name));
                    continue;
                }
            }
            self.needs.push(need);
        }
    }
    /// Says that the sides of an `or` look for something in other tables. An
    /// index knows one of them, so all rows are gone through.
    fn over_several(&mut self, n: &Need<'p>, sides: &[Need<'p>]) {
        for s in sides.iter().filter(|s| self.here(n, s).is_none()).collect::<Vec<_>>() {
            let Some((link, there)) = s.beyond.iter().find(|b| self.by_value(&b.1)) else { continue };
            let is = one_line(self.src, &self.p.comments, there.s).replace(&format!(".{link}."), ".");
            let is = is.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(&is);
            self.err("OP406", format!("This reads all of {}, because no index of it knows what is in {}.", n.table.name, there.table.name), there.s).help =
                Some(format!("With `or`, find the ids there first, like `let ids = [x.id for x in db.all({} where {is} limit 1_000)]`, and write `.{link} in ids`.", there.table.name));
        }
    }
    /// Whether it has all of these columns. If not, that was said already.
    fn is_right(&self, n: &Need<'p>) -> bool {
        let known = |c: &str| c == "id" || self.col(n.table, c).is_some_and(|c| *bare(&c.ty) != Ty::Password);
        let list = |c: &str| self.col(n.table, c).is_some_and(|c| matches!(&c.ty, Ty::List(t) if !sql::is_json(t)));
        let one = n.same.iter().chain(&n.range).copied().chain(n.order.iter().map(|o| o.0)).chain(n.days.iter().map(|d| d.col));
        one.into_iter().all(known) && n.lists.iter().all(|c| list(c)) && n.either.iter().flatten().chain(n.beyond.iter().map(|b| &b.1)).all(|n| self.is_right(n))
    }

    /// Whether many rows can have the same in this column.
    fn vague(&self, t: &Table, c: &str) -> bool {
        self.col(t, c).is_some_and(|c| few_values(&c.ty))
    }
    /// Whether no two rows have the same in this column.
    pub fn unlike(&self, t: &Table, c: &str) -> bool {
        c == "id" || self.col(t, c).is_some_and(|c| c.unique && !matches!(c.ty, Ty::Opt(_)))
    }
    /// How far a query has to be sorted by an index: up to the first column that
    /// tells most rows apart. What is equal in all of them needs no sorting. MySQL sorts
    /// all rows again if anything is left to sort.
    fn sorted_by(&self, n: &Need<'p>) -> Line<'p> {
        if n.never.is_some() {
            return vec![];
        }
        let away = self.p.away(n.table).is_some();
        let order: Line = n.order.iter().copied().filter(|o| !n.same.contains(&o.0)).collect();
        let far = order.iter().position(|o| if away { self.unlike(n.table, o.0) } else { !self.vague(n.table, o.0) }).map_or(order.len(), |i| i + 1);
        order[..far].to_vec()
    }
    /// Whether an index on these columns finds the rows of a query.
    fn helps(&self, line: &[(&str, bool)], n: &Need<'p>) -> bool {
        let used = line.iter().take_while(|c| n.same.contains(&c.0)).count();
        if line[..used].iter().any(|c| !self.vague(n.table, c.0)) {
            return true;
        }
        let rest = &line[used..];
        if rest.first().is_some_and(|c| between(&n.range) == Some(c.0)) {
            return true;
        }
        // One value of many has to be looked up, and going through the rest in
        // some order does not find it.
        if self.looks_up(n) {
            return false;
        }
        let by = self.sorted_by(n);
        // There, each index has the id at its end.
        let id = [("id", false)].into_iter().filter(|id| self.p.away(n.table).is_some() && !rest.contains(id));
        let line: Vec<_> = rest.iter().copied().chain(id).collect();
        let same_way = by.len() <= line.len() && {
            let turned: Vec<bool> = line.iter().zip(&by).map(|(a, b)| a.1 != b.1).collect();
            line.iter().zip(&by).all(|(a, b)| a.0 == b.0) && turned.windows(2).all(|w| w[0] == w[1])
        };
        rest.first().is_some_and(|c| n.range.contains(&c.0)) || !by.is_empty() && same_way
    }
    /// Whether a query asks for a few rows out of many, with one value for them,
    /// or two that they lie between.
    fn looks_up(&self, n: &Need<'p>) -> bool {
        self.by_value(n) || between(&n.ranges()).is_some() || n.either.iter().any(|sides| sides.iter().all(|s| self.looks_up(s)))
    }
    /// The same, for what has to be true in any case, and that an index helps with.
    fn by_value(&self, n: &Need<'p>) -> bool {
        n.same.iter().any(|c| !self.vague(n.table, c)) || !n.lists.is_empty() || between(&n.range).is_some() || n.beyond.iter().any(|b| self.by_value(&b.1))
    }
    /// Whether one of these indexes finds the rows of a query.
    fn found(&self, all: &Indexes<'p>, n: &Need<'p>) -> bool {
        let t = n.table.name.as_str();
        let begins = n.same.iter().chain(&n.range).copied().chain(n.order.iter().map(|o| o.0));
        n.lists.iter().any(|c| all.lists.contains(&(t, *c)))
            || begins.filter_map(|c| all.lines.get(&(t, c))).flatten().any(|l| self.helps(l, n))
            // Where it leads there is one, and a column with an id always has one.
            || n.beyond.iter().any(|(_, n)| self.by_value(n) && self.found(all, n))
            // With `or`, each side needs one, and all of them in the same table.
            || n.either.iter().any(|sides| {
                sides.iter().all(|s| self.here(n, s).is_some_and(|s| self.found(all, &s))) || self.all_there(sides).is_some_and(|n| self.found(all, &n))
            })
    }
    /// One side of an `or`, if an index of this table can find its rows, and not
    /// only one of a table that it leads to.
    fn here(&self, n: &Need<'p>, side: &Need<'p>) -> Option<Need<'p>> {
        let all = self.with(n, side);
        let here = Need { beyond: vec![], ..all.clone() };
        (self.looks_up(&here) || !self.looks_up(&all)).then_some(here)
    }
    /// What all sides of an `or` look for in one other table.
    fn all_there(&self, sides: &[Need<'p>]) -> Option<Need<'p>> {
        sides.first()?.beyond.iter().find_map(|(link, first)| {
            let there: Option<Vec<_>> = sides.iter().map(|s| Some(s.beyond.iter().find(|b| b.0 == *link)?.1.clone())).collect();
            Some(Need { either: vec![there?], ..Need::new(first.table, first.s, true) })
        })
    }
    /// One side of an `or`, with all that has to be true as well.
    fn with(&self, n: &Need<'p>, side: &Need<'p>) -> Need<'p> {
        let both = |a: &[&'p str], b: &[&'p str]| [a, b].concat();
        Need {
            same: both(&n.same, &side.same),
            range: both(&n.range, &side.range),
            lists: both(&n.lists, &side.lists),
            days: [&n.days[..], &side.days].concat(),
            beyond: n.beyond.iter().chain(&side.beyond).cloned().collect(),
            ..Need::new(n.table, side.s, true)
        }
    }
    /// The index that would find the rows of a query, if there can be one.
    fn best(&self, n: &Need<'p>) -> Option<Line<'p>> {
        let list = n.lists.first().filter(|_| n.same.iter().all(|c| self.vague(n.table, c)));
        list.map(|c| vec![(*c, false)]).or_else(|| self.wanted(n))
    }
    /// The columns that an index for this query has. Nothing if there can be none,
    /// or if it would not help.
    fn wanted(&self, n: &Need<'p>) -> Option<Line<'p>> {
        let t = n.table;
        // A long text does not fit into an index, and a record means nothing in one.
        let room = |c: &str| match self.col(t, c) {
            Some(c) if sql::is_json(&c.ty) || matches!(c.ty, Ty::List(_)) => MOST_INDEXED + 1,
            Some(c) if *bare(&c.ty) == Ty::Text => c.limits.max.as_ref().map_or(0, |n| n.parse().unwrap_or(0)),
            _ => 0,
        };
        let mut left = MOST_INDEXED;
        let mut fits = |c: &str| {
            let size = room(c);
            let ok = size <= left;
            left -= if ok { size } else { 0 };
            ok
        };
        let mut line: Line = vec![];
        for c in &n.same {
            if !line.iter().any(|l| l.0 == *c) && fits(c) {
                line.push((c, false));
            }
        }
        if line.iter().all(|c| self.vague(t, c.0)) && n.same.iter().any(|c| !self.vague(t, c)) {
            return None;
        }
        let by = self.sorted_by(n);
        // With one value for a column, more about it says nothing new.
        let range: Vec<&str> = n.range.iter().copied().filter(|c| !n.same.contains(c)).collect();
        let between = between(&range).filter(|c| by.first().is_none_or(|b| b.0 != *c));
        if let Some(c) = between {
            line.extend(fits(c).then_some((c, false)));
        } else if by.is_empty() {
            line.extend(range.iter().filter(|c| fits(c)).take(1).map(|c| (*c, false)));
        } else {
            // All that it is sorted by, as far as that fits.
            line.extend(n.order.iter().copied().filter(|o| !n.same.contains(&o.0)).take_while(|o| fits(o.0)));
        }
        Some(line).filter(|l| l.iter().any(|c| !self.vague(t, c.0)))
    }

    /// Asks for an index for every query that has none, one for all that it helps.
    pub(super) fn indexes(&mut self) {
        let mut all = std::mem::take(&mut self.needs);
        // In another database, a query cannot do these at all, and that was said.
        all.retain(|n| self.p.away(n.table).is_none() || n.lists.is_empty() && n.days.iter().all(|d| d.zone.is_none()));
        let (mut ready, mut there) = (Indexes::default(), HashSet::new());
        for t in &self.p.tables {
            let own = t.cols.iter().filter(|c| c.unique || matches!(bare(&c.ty), Ty::Id(_))).map(|c| vec![(c.name.as_str(), false)]);
            let more = t.indexes.iter().chain(&t.uniques).map(|l| l.iter().map(|c| (c.0.as_str(), c.2)).collect());
            for l in own.chain(more).chain([vec![("id", false)]]) {
                there.insert((t.name.as_str(), l[0].0));
                ready.lines.entry((&t.name, l[0].0)).or_default().push(l);
            }
            ready.lists.extend(t.indexes.iter().map(|l| (t.name.as_str(), l[0].0.as_str())));
        }
        all.retain(|n| !self.found(&ready, n));
        // Those with the most columns first, because they can also help others.
        let mut lines: Vec<(Need, Line)> = vec![];
        let mut by_day: Vec<Need> = vec![];
        // What it looks for in another table alone is found by an index there.
        let mut all: Vec<Need> = all.into_iter().map(|n| self.where_it_looks(n)).collect();
        all.retain(|n| !self.found(&ready, n));
        for n in all {
            if let Some((c, s)) = n.never.filter(|_| !self.looks_up(&n) && n.range.is_empty()) {
                let (name, id) = (&n.table.name, if n.table.key.kind == Kind::None { "" } else { " order .id" });
                self.err("OP406", format!("This reads all of {name}. An index of MySQL does not help to sort by `.{c}`, because that can be `none`."), s).help =
                    Some(format!("Leave out those rows with `.{c} != none` in the `where`. If the table stays small, sort its rows here, like `[x for x in db.all({name}{id} limit 1_000) order x.{c}]`."));
                continue;
            }
            // What has to be true in any case is the best to go by.
            let plain = n.either.is_empty() && n.days.is_empty();
            if plain || self.by_value(&n) || !self.looks_up(&n) && !n.order.is_empty() {
                // With long texts, not all that it is sorted by fits.
                lines.extend(self.best(&n).filter(|l| !n.lists.is_empty() || self.helps(l, &n)).map(|line| (n, line)));
                continue;
            }
            let sides = n.either.iter().find_map(|sides| {
                let all = sides.iter().map(|s| self.here(&n, s)).filter(|n| !n.as_ref().is_some_and(|n| self.found(&ready, n))).map(|n| {
                    let n = n?;
                    let good = |l: &Line| !n.lists.is_empty() || self.helps(l, &n);
                    let line = if n.days.is_empty() || self.by_value(&n) { Some(self.best(&n).filter(good)?) } else { None };
                    Some((n, line))
                });
                all.collect::<Option<Vec<_>>>()
            });
            match sides {
                Some(sides) => sides.into_iter().for_each(|(n, line)| match line {
                    Some(line) => lines.push((n, line)),
                    None => by_day.push(n),
                }),
                None if !n.days.is_empty() => by_day.push(n),
                None => match n.either.iter().find(|sides| sides.iter().all(|s| self.looks_up(s))) {
                    Some(sides) if sides.iter().any(|s| self.here(&n, s).is_none()) => self.over_several(&n, sides),
                    _ => lines.extend(self.best(&n).filter(|l| self.helps(l, &n)).map(|line| (n, line))),
                },
            }
        }
        lines.sort_by_key(|(n, line)| (std::cmp::Reverse(line.len()), n.s));
        for (n, line) in lines {
            let (t, list) = (n.table, n.lists.contains(&line[0].0));
            // One that was asked for already.
            if self.found(&ready, &n) {
                continue;
            }
            let cols: Vec<_> = line.iter().map(|c| format!(".{}{}", c.0, if c.1 { " desc" } else { "" })).collect();
            let text = format!("index {}", cols.join(", "));
            let open = line.iter().filter_map(|l| self.col(t, l.0)).find(|c| matches!(bare(&c.ty), Ty::Text) && c.limits.max.is_none() && !t.theirs);
            let mut help = format!("Add `{text}` to the table.");
            if t.theirs {
                help += " That only says that the database has it. If it does not, `migrate` tells how to make it.";
                // An index can be read from its end as well. Then all of it runs the other way.
                let way = n.order.first().is_some_and(|o| o.1);
                let turned = Need { order: n.order.iter().map(|o| (o.0, way)).collect(), ..n.clone() };
                if self.found(&ready, &turned) {
                    let order: Vec<_> = turned.order.iter().map(|o| format!(".{}{}", o.0, if o.1 { " desc" } else { "" })).collect();
                    help += &format!(" For `order {}`, there is one already.", order.join(", "));
                }
            } else if let Some(c) = open {
                help += &format!(" `.{}` also needs a `max` then, because a long text does not fit in an index.", c.name);
            } else if let ([(c, _)], false) = (&line[..], list) {
                if n.same.contains(c) {
                    help += &format!(" If no two rows can have the same `.{c}`, write `unique` after its type instead.");
                }
            }
            let edit = open.is_none().then(|| self.new_line(t, &text));
            let rows = if n.side { format!("the rows where `{}`", one_line(self.src, &self.p.comments, n.s)) } else { "these rows".into() };
            // With an index on a status, it does not read those with another one.
            let some = n.same.iter().find(|c| there.contains(&(t.name.as_str(), **c)));
            let why = match some {
                Some(c) => format!("This reads every row of {} with that `.{c}`, because no index helps with the rest.", t.name),
                None => format!("This reads all of {}, because no index helps to find {rows}.", t.name),
            };
            let d = self.err("OP406", why, n.s);
            (d.help, d.edit) = (Some(help), edit);
            let begins = (t.name.as_str(), line[0].0);
            if list {
                ready.lists.insert(begins);
            } else {
                ready.lines.entry(begins).or_default().push(line);
            }
        }
        for n in by_day {
            // It could be found with one, if that was written in another way.
            let better = Need { range: n.ranges(), days: vec![], ..n };
            let line = if self.found(&ready, &better) { None } else { self.best(&better) };
            let first = n.days[0];
            let mut help = format!("Compare with the start of that day: `{}`.", self.by_time(first));
            if let Some(line) = line {
                let cols: Vec<_> = line.iter().map(|c| format!(".{}{}", c.0, if c.1 { " desc" } else { "" })).collect();
                help += &format!(" Then `index {}` in the table helps.", cols.join(", "));
            }
            let part = if first.zone.is_some() { "date_in(...)" } else { "date()" };
            let edit = first.sure.then(|| (first.s, self.by_time(first)));
            let d = self.err("OP406", format!("This reads all of {}, because an index does not help with `.{}.{part}`.", n.table.name, first.col), first.s);
            (d.help, d.edit) = (Some(help), edit);
        }
    }
    /// What such a query looks for in another table, if only that finds its rows.
    fn where_it_looks(&self, mut n: Need<'p>) -> Need<'p> {
        while let Some(i) = n.beyond.iter().position(|b| self.by_value(&b.1)) {
            let there = n.beyond.swap_remove(i).1;
            n.beyond.clear();
            if self.looks_up(&n) {
                break;
            }
            n = there;
        }
        // All sides of an `or` can look in the same one.
        let own = Need { either: vec![], ..n.clone() };
        match n.either.iter().filter_map(|sides| self.all_there(sides)).find(|there| self.looks_up(there)) {
            Some(there) if !self.looks_up(&own) => self.where_it_looks(there),
            _ => n,
        }
    }
    /// The same condition on the time itself.
    fn by_time(&self, d: Day<'p>) -> String {
        let text = |e: &Expr| {
            let text = one_line(self.src, &self.p.comments, e.s);
            if matches!(e.k, E::Name(_) | E::Field(..) | E::Call(..)) { text } else { format!("({text})") }
        };
        let (c, day) = (d.col, text(d.day));
        let start = |day: &str| match d.zone {
            Some(z) => format!("{day}.at(time_of_day(\"00:00\"), {})", text(z)),
            None => format!("{day}.start()"),
        };
        let (from, to) = (start(&day), start(&format!("{day}.plus_days(1)")));
        match d.op {
            Op::Lt => format!(".{c} < {from}"),
            Op::Le => format!(".{c} < {to}"),
            Op::Gt => format!(".{c} >= {to}"),
            Op::Ge => format!(".{c} >= {from}"),
            _ => format!(".{c} >= {from} and .{c} < {to}"),
        }
    }
    /// An edit that adds a line to a table, before its `}`.
    fn new_line(&self, t: &Table, line: &str) -> (Span, String) {
        let before = &self.src[..t.end];
        let start = before.rfind('\n').map_or(0, |n| n + 1);
        let blank = &before[start..];
        if blank.trim().is_empty() && start > t.s.0 {
            return ((start, start), format!("{blank}  {line}\n"));
        }
        let space = if before.ends_with(' ') { "" } else { " " };
        ((t.end, t.end), format!("{space}{line} "))
    }
}
