//! Database queries. SQL text is assembled here from names the compiler has
//! checked. Every value becomes a numbered parameter.

use crate::check::{list, opt, show, table_name, Gen};
use crate::syntax::*;
use std::fmt::Write;

fn pg(t: &Ty) -> &'static str {
    match t {
        Ty::Int | Ty::Id(_) => "bigint",
        Ty::Float => "double precision",
        Ty::Bool => "boolean",
        Ty::Time => "timestamp with time zone",
        Ty::Date => "date",
        Ty::Opt(t) => pg(t),
        Ty::List(t) => match **t {
            Ty::Int | Ty::Id(_) => "bigint[]",
            Ty::Float => "double precision[]",
            Ty::Bool => "boolean[]",
            Ty::Time => "timestamp with time zone[]",
            Ty::Date => "date[]",
            _ => "text[]",
        },
        _ => "text",
    }
}

/// Rust that reads column `i` of a row.
pub fn read(t: &Ty, i: usize) -> String {
    match t {
        Ty::Text | Ty::Email => format!("rt::col_text(a, r, {i})"),
        Ty::Password => format!("rt::col_password(a, r, {i})"),
        Ty::Enum(e) => format!("E_{e}::parse(r.get(({i}))).expect(\"unknown choice in the database\")"),
        Ty::Opt(t) => match &**t {
            Ty::Text | Ty::Email => format!("rt::col_opt_text(a, r, {i})"),
            Ty::Password => format!("rt::col_opt_text(a, r, {i}).map(|_| rt::col_password(a, r, {i}))"),
            Ty::Enum(e) => format!("r.get::<_, Option<&str>>({i}).and_then(E_{e}::parse)"),
            _ => format!("r.get({i})"),
        },
        _ => format!("r.get({i})"),
    }
}

/// Turns a value into something the driver can bind.
fn bind(t: &Ty, c: &str) -> String {
    match t {
        Ty::Enum(_) => format!("({c}).name()"),
        Ty::Password => format!("rt::password_param({c})"),
        Ty::List(t) if matches!(**t, Ty::Enum(_)) => {
            format!("{{ let mut l = cx.list(); for v in ({c}).iter() {{ l.push(v.name()); }} &*l.into_bump_slice() }}")
        }
        Ty::Opt(t) => match **t {
            Ty::Enum(_) => format!("({c}).map(|v| v.name())"),
            Ty::Password => format!("({c}).map(rt::password_param)"),
            _ => c.into(),
        },
        _ => c.into(),
    }
}

pub fn default(p: &Program, t: &Ty, e: &Expr) -> Option<String> {
    Some(match (&e.k, t) {
        (E::Name(n), Ty::Time) if n == "now" => "now()".into(),
        (E::Name(n), Ty::Date) if n == "today" => "(now() AT TIME ZONE 'UTC')::date".into(),
        (E::Int(n), Ty::Int) => n.to_string(),
        (E::Neg(x), Ty::Int) => match x.k {
            E::Int(n) => format!("-{n}"),
            _ => return None,
        },
        (E::Float(n), Ty::Float) => format!("{n:?}"),
        (E::Bool(b), Ty::Bool) => b.to_string(),
        (E::Str(parts), Ty::Text) => match parts.as_slice() {
            [] => "''".into(),
            [Part::Lit(s)] => format!("'{}'", s.replace('\'', "''")),
            _ => return None,
        },
        (E::Field(b, v, _), Ty::Enum(n)) => match &b.k {
            E::Name(m) if m == n && p.enums.iter().any(|e| e.0 == *n && e.2.iter().any(|x| x.0 == *v)) => format!("'{v}'"),
            _ => return None,
        },
        _ => return None,
    })
}

pub fn schema(p: &Program) -> String {
    let mut out = String::new();
    for t in p.tables.iter().filter(|t| t.stored) {
        _ = writeln!(out, "Table {{ name: {:?}, columns: &[", table_name(&t.name));
        for c in &t.cols {
            let base = if let Ty::Opt(t) = &c.ty { t } else { &c.ty };
            let q = format!("\"{}\"", c.name);
            let mut checks = vec![];
            let size = if *base == Ty::Text { format!("char_length({q})") } else { q.clone() };
            c.min.iter().for_each(|n| checks.push(format!("{size} >= {n}")));
            c.max.iter().for_each(|n| checks.push(format!("{size} <= {n}")));
            if let Ty::Enum(n) = base {
                let all: Vec<_> = p.enums.iter().filter(|e| e.0 == *n).flat_map(|e| &e.2).map(|v| format!("'{}'", v.0)).collect();
                checks.push(format!("{q} IN ({})", all.join(", ")));
            }
            let check = if checks.is_empty() { None } else { Some(checks.join(" AND ")) };
            let refs = match base {
                Ty::Id(n) => format!("Some(({:?}, {}))", table_name(n), c.cascade),
                _ => "None".into(),
            };
            let def = c.default.as_ref().and_then(|e| default(p, base, e));
            _ = writeln!(out, "Column {{ name: {:?}, sql: {:?}, null: {}, unique: {}, default: {def:?}, check: {check:?}, refs: {refs} }},",
                c.name, pg(&c.ty), matches!(c.ty, Ty::Opt(_)), c.unique);
        }
        let lines = |all: &[Index]| all.iter().map(sorted).collect::<Vec<_>>();
        _ = writeln!(out, "], indexes: &{:?}, uniques: &{:?}, inserts: {} }},", lines(&t.indexes), lines(&t.uniques), inserts(p, &t.name));
    }
    out
}

/// Whether the program adds rows to this table.
fn inserts(p: &Program, table: &str) -> bool {
    let mut found = false;
    for s in p.routes.iter().flat_map(|r| &r.body).chain(p.funcs.iter().flat_map(|f| &f.body)) {
        crate::walk::stmt(s, &mut |e| found |= matches!(&e.k, E::Db(op, q) if op == "insert" && q.table == table));
    }
    found
}

/// Columns as SQL, for an index or ORDER BY.
fn sorted(cols: &Index) -> String {
    let cols: Vec<_> = cols.iter().map(|(n, _, desc)| format!("\"{n}\"{}", if *desc { " DESC" } else { "" })).collect();
    cols.join(", ")
}

/// Most rows one query may load.
const MAX_LIMIT: i64 = 10_000;

/// Parameters collected while a query is built.
#[derive(Default)]
struct Params(Vec<String>);

fn has_col(e: &Expr) -> bool {
    let mut found = false;
    crate::walk::expr(e, &mut |e| found |= matches!(e.k, E::Col(_)));
    found
}

impl<'p> Gen<'p> {
    pub fn column(&mut self, t: &'p Table, n: &str, s: Span) -> Ty {
        if n == "id" {
            return Ty::Id(t.name.clone());
        }
        match t.cols.iter().find(|c| c.name == n) {
            Some(c) => c.ty.clone(),
            None => {
                let mut known: Vec<_> = t.cols.iter().map(|c| c.name.clone()).collect();
                known.push("id".into());
                let best = known.iter().find(|k| k.eq_ignore_ascii_case(n)).cloned();
                let d = self.err("OP401", format!("{} has no column `{n}`.", t.name), s);
                d.help = Some(format!("Columns: {}.", known.join(", ")));
                d.edit = best.map(|b| (s, format!(".{b}")));
                Ty::Err
            }
        }
    }

    fn param(&mut self, e: &'p Expr, want: Option<&Ty>, ps: &mut Params) -> (Ty, String) {
        let (t, c) = match want {
            Some(w) => (w.clone(), self.want(e, w)),
            None => self.expr(e, None),
        };
        ps.0.push(bind(&t, &c));
        let n = ps.0.len();
        (t.clone(), format!("${n}::{}", pg(&t)))
    }

    /// An expression over columns, as SQL. Parts without columns become
    /// parameters. `not` marks that the result will be negated.
    fn sql(&mut self, t: &'p Table, e: &'p Expr, want: Option<&Ty>, ps: &mut Params, not: bool) -> (Ty, String) {
        if !has_col(e) {
            return self.param(e, want, ps);
        }
        match &e.k {
            E::Col(n) => (self.column(t, n, e.s), format!("\"{n}\"")),
            E::Not(x) => (Ty::Bool, format!("(NOT {})", self.truth(t, x, ps, true))),
            E::Bin(op @ (Op::And | Op::Or), a, b) => {
                let (x, y) = (self.truth(t, a, ps, not), self.truth(t, b, ps, not));
                (Ty::Bool, format!("({x} {} {y})", if *op == Op::And { "AND" } else { "OR" }))
            }
            E::Bin(op, a, b) => self.compare(t, *op, a, b, ps, not, e.s),
            E::Call(f, args) if args.is_empty() && matches!(&f.k, E::Field(x, m, _) if m == "date" && matches!(x.k, E::Col(_))) => {
                let E::Field(x, ..) = &f.k else { unreachable!() };
                let (ty, c) = self.sql(t, x, None, ps, not);
                let day = match ty {
                    Ty::Time => Ty::Date,
                    Ty::Opt(b) if *b == Ty::Time => opt(Ty::Date),
                    Ty::Err => Ty::Err,
                    ty => {
                        self.err("OP105", format!("`.date()` works on a Time column, this is {}.", show(&ty)), e.s);
                        Ty::Err
                    }
                };
                (day, format!("(({c} AT TIME ZONE 'UTC')::date)"))
            }
            _ => {
                self.err("OP401", "This cannot run inside a query.", e.s).help =
                    Some("Compare a column with a value, like `.title == name`.".into());
                (Ty::Err, String::new())
            }
        }
    }
    fn truth(&mut self, t: &'p Table, e: &'p Expr, ps: &mut Params, not: bool) -> String {
        let (ty, c) = self.sql(t, e, Some(&Ty::Bool), ps, not);
        if !matches!(ty, Ty::Bool | Ty::Err) {
            self.err("OP105", format!("Expected Bool, found {}.", show(&ty)), e.s);
        }
        c
    }

    #[allow(clippy::too_many_arguments)]
    fn compare(&mut self, t: &'p Table, op: Op, a: &'p Expr, b: &'p Expr, ps: &mut Params, not: bool, s: Span) -> (Ty, String) {
        // Work out the type from whichever side is a column.
        let (ta, x, tb, y);
        if has_col(a) {
            (ta, x) = self.sql(t, a, None, ps, not);
            let base = if let Ty::Opt(b) = &ta { (**b).clone() } else { ta.clone() };
            if matches!(b.k, E::None) && matches!(op, Op::Eq | Op::Ne) {
                if !matches!(ta, Ty::Opt(_) | Ty::Err) {
                    self.err("OP105", "This column is never `none`.", s);
                }
                return (Ty::Bool, format!("({x} IS {}NULL)", if op == Op::Ne { "NOT " } else { "" }));
            }
            let want = match op {
                Op::In => list(base.clone()),
                // A value that may be `none` has to match an empty column.
                Op::Eq | Op::Ne if matches!(ta, Ty::Opt(_)) && self.is_optional(b) => ta.clone(),
                _ => base.clone(),
            };
            (tb, y) = self.sql(t, b, if base == Ty::Err { None } else { Some(&want) }, ps, not);
            if has_col(b) {
                let bb = if let Ty::Opt(b) = &tb { &**b } else { &tb };
                if *bb != base && base != Ty::Err && *bb != Ty::Err {
                    self.err("OP105", format!("Cannot combine {} with {}.", show(&ta), show(&tb)), s);
                }
            }
        } else {
            (tb, y) = self.sql(t, b, None, ps, not);
            let base = if let Ty::Opt(b) = &tb { (**b).clone() } else { tb.clone() };
            // Parameters are numbered, so building the right side first is fine.
            (ta, x) = self.param(a, if base == Ty::Err { None } else { Some(&base) }, ps);
        }
        let base = if let Ty::Opt(b) = &ta { &**b } else { &ta };
        if *base == Ty::Password {
            self.err("OP302", "Secrets cannot be compared.", s).help = Some("Use `auth.login(email, password)`.".into());
        }
        let nullable = matches!(ta, Ty::Opt(_)) || matches!(tb, Ty::Opt(_));
        // Plain `=` can use an index, so keep it unless both sides can be empty.
        let word = match op {
            Op::Eq if matches!((&ta, &tb), (Ty::Opt(_), Ty::Opt(_))) => "IS NOT DISTINCT FROM",
            Op::Ne if nullable => "IS DISTINCT FROM",
            Op::Eq => "=",
            Op::Ne => "<>",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::In => {
                let c = format!("({x} = ANY({y}))");
                return (Ty::Bool, if not && nullable { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Contains => {
                if !matches!(base, Ty::Text | Ty::Email | Ty::Err) {
                    self.err("OP105", "`contains` searches in text.", s);
                }
                let c = format!("(position(lower({y}) in lower({x})) > 0)");
                return (Ty::Bool, if not && nullable { format!("COALESCE({c}, false)") } else { c });
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div => {
                if !matches!(base, Ty::Int | Ty::Float | Ty::Err) || nullable {
                    self.err("OP105", format!("Cannot do arithmetic on {}.", show(&ta)), s);
                }
                let o = match op {
                    Op::Add => "+",
                    Op::Sub => "-",
                    Op::Mul => "*",
                    _ => "/",
                };
                return (ta.clone(), format!("({x} {o} {y})"));
            }
            _ => {
                self.err("OP401", "This cannot run inside a query.", s);
                "="
            }
        };
        if matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge) && !matches!(base, Ty::Int | Ty::Float | Ty::Time | Ty::Date | Ty::Text | Ty::Err) {
            self.err("OP105", format!("{} has no order to compare.", show(&ta)), s);
        }
        let c = format!("({x} {word} {y})");
        let coalesce = not && nullable && word != "IS NOT DISTINCT FROM" && op != Op::Ne;
        (Ty::Bool, if coalesce { format!("COALESCE({c}, false)") } else { c })
    }

    fn is_optional(&mut self, e: &'p Expr) -> bool {
        !has_col(e) && matches!(self.quiet(|g| g.expr(e, None)).0, Ty::Opt(_))
    }

    /// True if `e` is the id of the person making the request.
    fn is_me(&mut self, e: &'p Expr) -> bool {
        let E::Field(b, n, _) = &e.k else { return false };
        n == "id" && matches!(b.k, E::Name(_)) && {
            self.quiet(|g| g.expr(b, None)).0 == Ty::SignedIn
        }
    }
    fn mine(&mut self, owner: &str, e: &'p Expr) -> bool {
        match &e.k {
            E::Bin(Op::And, a, b) => self.mine(owner, a) || self.mine(owner, b),
            E::Bin(Op::Eq, a, b) => {
                let col = |e: &Expr| matches!(&e.k, E::Col(c) if c == owner);
                (col(a) && self.is_me(b)) || (col(b) && self.is_me(a))
            }
            _ => false,
        }
    }

    /// One total over columns. `rows` means there is always at least one row,
    /// so a column that is never empty gives a total that is never empty.
    fn total(&mut self, t: &'p Table, f: &str, e: &'p Expr, ps: &mut Params, rows: bool) -> (Ty, String) {
        if !has_col(e) {
            self.err("OP401", format!("`{f}` needs a column, like `.price`."), e.s);
            return (Ty::Err, String::new());
        }
        let (ty, c) = self.sql(t, e, None, ps, false);
        let (base, empty) = match &ty {
            Ty::Opt(b) => (&**b, true),
            b => (b, !rows),
        };
        let maybe = |t: Ty| if empty { opt(t) } else { t };
        let number = matches!(base, Ty::Int | Ty::Float);
        match f {
            _ if *base == Ty::Err => (Ty::Err, c),
            "sum" if number => (base.clone(), format!("coalesce(sum({c}), 0)::{}", pg(base))),
            "avg" if number => (maybe(Ty::Float), format!("avg({c})::double precision")),
            "min" | "max" if number || matches!(base, Ty::Time | Ty::Date | Ty::Text | Ty::Email) => (maybe(base.clone()), format!("{f}({c})")),
            _ => {
                let code = if *base == Ty::Password { "OP302" } else { "OP105" };
                self.err(code, format!("`{f}` does not work on {}.", show(&ty)), e.s);
                (Ty::Err, c)
            }
        }
    }

    /// The columns of `db.group`, in the order the type declares them, and
    /// which of them are what the rows are grouped by.
    fn group(&mut self, t: &'p Table, q: &'p Query, ps: &mut Params, s: Span) -> Option<(&'p Table, Vec<String>, Vec<String>)> {
        let Some((name, ns)) = &q.into else {
            self.err("OP401", "`db.group` needs a type to fill.", s).help = Some(format!(
                "Declare `type Total {{ day: Date, n: Int }}` and write `db.group({} into Total {{ day: .created.date(), n: count() }} where ... limit 100)`.",
                t.name
            ));
            return None;
        };
        let Some(to) = self.table(name).filter(|t| !t.stored) else {
            self.err("OP101", format!("There is no type `{name}`."), *ns).help = Some("Declare it with `type`.".into());
            return None;
        };
        self.known_fields(to, &q.fields);
        let is_total = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(f.k, E::Name(_)));
        let keyed = q.fields.iter().any(|f| !is_total(&f.2));
        let (mut cols, mut keys) = (vec![], vec![]);
        for c in &to.cols {
            let base = if let Ty::Opt(b) = &c.ty { &**b } else { &c.ty };
            if matches!(base, Ty::List(_) | Ty::Row(_) | Ty::Url | Ty::Html) {
                self.err("OP105", format!("`db.group` cannot fill `{}`, which is {}.", c.name, show(&c.ty)), *ns);
                continue;
            }
            let Some((_, fs, e)) = q.fields.iter().find(|f| f.0 == c.name) else {
                if !matches!(c.ty, Ty::Opt(_)) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
                cols.push(format!("NULL::{}", pg(&c.ty)));
                continue;
            };
            let (ty, code) = match &e.k {
                E::Call(f, args) if is_total(e) => {
                    let E::Name(f) = &f.k else { unreachable!() };
                    match (f.as_str(), args.as_slice()) {
                        ("count", []) => (Ty::Int, "count(*)".into()),
                        ("sum" | "avg" | "min" | "max", [x]) => self.total(t, f, x, ps, keyed),
                        _ => {
                            self.err("OP401", format!("`{f}` cannot be used here like this."), e.s).help =
                                Some("Totals are `count()`, `sum(.x)`, `avg(.x)`, `min(.x)` and `max(.x)`.".into());
                            (Ty::Err, String::new())
                        }
                    }
                }
                E::Col(_) | E::Call(..) if has_col(e) => {
                    keys.push((cols.len() + 1).to_string());
                    self.sql(t, e, None, ps, false)
                }
                _ => {
                    self.err("OP401", "This cannot be grouped by.", e.s).help =
                        Some("Use a column like `.status`, a day like `.created.date()`, or a total like `count()`.".into());
                    (Ty::Err, String::new())
                }
            };
            let fits = ty == c.ty || c.ty == opt(ty.clone()) || (ty == Ty::Email && *base == Ty::Text) || ty == Ty::Err;
            if !fits {
                let d = self.err("OP105", format!("`{}` is {}, this is {}.", c.name, show(&c.ty), show(&ty)), *fs);
                if ty == opt(c.ty.clone()) {
                    d.help = Some(format!("It is `none` when there is nothing to work with. Declare `{}: {}`.", c.name, show(&ty)));
                }
            }
            cols.push(code);
        }
        self.grouped.insert(name.clone());
        Some((to, cols, keys))
    }

    pub fn db(&mut self, op: &str, q: &'p Query, s: Span) -> (Ty, String) {
        let bad = (Ty::Err, String::new());
        self.use_effect(if ["insert", "update", "delete"].contains(&op) { "db.write" } else { "db.read" }, s);
        let Some(t) = self.table(&q.table).filter(|t| t.stored) else {
            let known: Vec<_> = self.p.tables.iter().filter(|t| t.stored).map(|t| t.name.clone()).collect();
            let d = self.err("OP401", format!("There is no table `{}`.", q.table), q.ts);
            d.help = Some(format!("Tables: {}.", known.join(", ")));
            return bad;
        };
        let (one, all, count) = (op == "one", op == "all", op == "count");
        let (insert, update, delete) = (op == "insert", op == "update", op == "delete");
        let (total, group) = (["sum", "avg", "min", "max"].contains(&op), op == "group");
        if !(one || all || count || insert || update || delete || total || group) {
            self.err("OP401", format!("There is no `db.{op}`."), s).help = Some("Use db.one, db.all, db.count, db.sum, db.avg, db.min, db.max, db.group, db.insert, db.update or db.delete.".into());
            return bad;
        }

        // Clauses that belong to this operation.
        let need = |c: bool, m: &str, g: &mut Self| {
            if c {
                g.err("OP401", format!("`db.{op}` {m}."), s);
            }
        };
        need(insert && q.filter.is_some(), "has no `where`", self);
        need(update && q.fields.is_empty(), "needs `set .column = value`", self);
        need(!update && !insert && !group && !q.fields.is_empty(), "cannot set columns", self);
        need(!group && q.into.is_some(), "has no `into`", self);
        need(!total && q.of.is_some(), "does not take a column", self);
        if total && q.of.is_none() {
            self.err("OP401", format!("`db.{op}` needs a column."), s).help = Some(format!("Write it after the table: `db.{op}({} .price where ...)`.", t.name));
            return bad;
        }
        need(!all && !one && !group && !q.order.is_empty(), "has no `order`", self);
        need(!all && !group && (q.limit.is_some() || q.offset.is_some()), "has no `limit`", self);
        if (one || update || delete) && q.filter.is_none() {
            let d = self.err("OP404", format!("`db.{op}` needs a `where`."), s);
            d.help = Some(if one { "Say which row, like `where .id == id`." } else { "To change every row on purpose, write `where true`." }.into());
        }
        // Without a column to group by there is only one row.
        let grouped = group && q.fields.iter().any(|f| !matches!(&f.2.k, E::Call(f, _) if matches!(f.k, E::Name(_))));
        if (all || grouped) && q.limit.is_none() {
            let d = self.err("OP405", "This could load the whole table.", s);
            d.help = Some("Add a `limit`.".into());
            d.edit = Some(((q.end, q.end), " limit 100".into()));
        }

        if let Some(Expr { k: E::Int(n), s }) = &q.limit {
            if *n > MAX_LIMIT {
                self.err("OP405", format!("A query loads at most {MAX_LIMIT} rows."), *s).help = Some("Use `offset` for more pages.".into());
            }
        }

        // Rows that belong to someone. An account belongs to the person it is
        // for, and creating one crosses nothing.
        let account = t.owner.is_none() && t.name == "User";
        let owner = if account { Some("id") } else { t.owner.as_ref().map(|o| o.0.as_str()) };
        if let Some(owner) = owner {
            let own_filter = q.filter.as_ref().is_some_and(|f| self.mine(owner, f));
            let set = q.fields.iter().find(|f| f.0 == owner);
            let own_set = set.is_some_and(|f| self.is_me(&f.2));
            let ok = if insert { own_set || account } else { own_filter && (set.is_none() || own_set) };
            if !ok && q.any_owner.is_none() {
                let whose = if account { "User rows belong to the person they are for".to_string() } else { format!("{} rows belong to `{owner}`", t.name) };
                let d = self.err("OP301", format!("{whose}, but this does not limit itself to the signed-in user."), s);
                d.help = Some(if insert {
                    format!("Set `{owner}: user.id`, or write `{} any_owner` if this is meant to cross accounts.", t.name)
                } else {
                    format!("Add `.{owner} == user.id`, or write `{} any_owner` if this is meant to cross accounts.", t.name)
                });
            } else if ok && q.any_owner.is_some() {
                let a = q.any_owner.unwrap();
                let d = self.err("OP301", "`any_owner` is not needed here.", a);
                d.edit = Some((a, String::new()));
            }
        } else if let Some(a) = q.any_owner {
            let d = self.err("OP301", format!("{} has no owner, so `any_owner` means nothing.", t.name), a);
            d.edit = Some((a, String::new()));
        }

        let mut ps = Params::default();
        let name = format!("\"{}\"", table_name(&t.name));
        let cols: String = std::iter::once("id".to_string()).chain(t.cols.iter().map(|c| format!("\"{}\"", c.name))).collect::<Vec<_>>().join(", ");
        let row = Ty::Row(t.name.clone());
        if (!q.fields.is_empty() && !group) || insert {
            self.known_fields(t, &q.fields);
        }
        let mut checks = String::new();
        let mut sets = vec![];
        for (n, fs, e) in q.fields.iter().filter(|_| !group) {
            let Some(c) = t.cols.iter().find(|c| c.name == *n) else { continue };
            let v = if update && has_col(e) {
                let (ty, v) = self.sql(t, e, Some(&c.ty), &mut ps, false);
                if ty != c.ty && ty != Ty::Err {
                    self.err("OP105", format!("`{n}` is {}, this is {}.", show(&c.ty), show(&ty)), *fs);
                }
                v
            } else {
                let v = self.param(e, Some(&c.ty), &mut ps).1;
                // Too-long text gets a clear message instead of a database error.
                if let (Some(max), true) = (c.max, c.ty == Ty::Text) {
                    _ = write!(checks, "rt::check_len(p{}, {n:?}, {}, {max})?; ", ps.0.len(), c.min.unwrap_or(0));
                }
                v
            };
            sets.push((n, v));
        }
        let mut sql;
        let (mut result, mut by) = (Ty::Err, String::new());
        let mut sort_by = t;
        if group {
            let Some((to, cols, keys)) = self.group(t, q, &mut ps, s) else { return bad };
            // Named, so that ORDER BY can use them.
            let cols: Vec<_> = cols.iter().zip(&to.cols).map(|(c, to)| format!("{c} AS \"{}\"", to.name)).collect();
            sql = format!("SELECT {} FROM {name}", cols.join(", "));
            if !keys.is_empty() {
                by = format!(" GROUP BY {}", keys.join(", "));
            }
            (result, sort_by) = (Ty::Row(to.name.clone()), to);
        } else if total {
            let c;
            (result, c) = self.total(t, op, q.of.as_ref().unwrap(), &mut ps, false);
            sql = format!("SELECT {c} FROM {name}");
        } else if insert {
            for c in &t.cols {
                let optional = c.default.is_some() || matches!(c.ty, Ty::Opt(_));
                if !optional && !q.fields.iter().any(|f| f.0 == c.name) {
                    self.err("OP109", format!("`{}` is missing.", c.name), s);
                }
            }
            let names: Vec<_> = sets.iter().map(|s| format!("\"{}\"", s.0)).collect();
            let values: Vec<_> = sets.iter().map(|s| s.1.clone()).collect();
            sql = match names.is_empty() {
                true => format!("INSERT INTO {name} DEFAULT VALUES"),
                false => format!("INSERT INTO {name} ({}) VALUES ({})", names.join(", "), values.join(", ")),
            };
            if t.can_clash() {
                sql.push_str(" ON CONFLICT DO NOTHING");
            }
            _ = write!(sql, " RETURNING {cols}");
        } else if update {
            let sets: Vec<_> = sets.iter().map(|(n, v)| format!("\"{n}\" = {v}")).collect();
            sql = format!("UPDATE {name} SET {}", sets.join(", "));
        } else if delete {
            sql = format!("DELETE FROM {name}");
        } else {
            sql = format!("SELECT {} FROM {name}", if count { "count(*)" } else { &cols });
        }
        if let Some(f) = &q.filter {
            _ = write!(sql, " WHERE {}", self.truth(t, f, &mut ps, false));
        }
        sql.push_str(&by);
        for (n, s, _) in &q.order {
            if group && n == "id" && !sort_by.cols.iter().any(|c| c.name == "id") {
                self.err("OP401", format!("{} has no field `id`.", sort_by.name), *s);
            } else {
                self.column(sort_by, n, *s);
            }
        }
        if !q.order.is_empty() {
            _ = write!(sql, " ORDER BY {}", sorted(&q.order));
        }
        if one {
            sql.push_str(" LIMIT 1");
        }
        for (word, e) in [("LIMIT", &q.limit), ("OFFSET", &q.offset)] {
            if let Some(e) = e {
                let v = self.param(e, Some(&Ty::Int), &mut ps).1;
                _ = match word {
                    "LIMIT" => write!(sql, " LIMIT least(greatest({v}, 0), {MAX_LIMIT})"),
                    _ => write!(sql, " OFFSET greatest({v}, 0)"),
                };
            }
        }
        // A new password signs that person out everywhere.
        let password = update && t.name == "User" && t.cols.iter().any(|c| c.ty == Ty::Password && q.fields.iter().any(|f| f.0 == c.name));
        if password {
            sql = format!("WITH changed AS ({sql} RETURNING id), gone AS (DELETE FROM op_session WHERE user_id IN (SELECT id FROM changed)) SELECT count(*) FROM changed");
        }
        let id = self.query(sql);
        let lets: String = ps.0.iter().enumerate().map(|(i, p)| format!("let p{} = {p}; ", i + 1)).collect();
        let refs: Vec<_> = (1..=ps.0.len()).map(|i| format!("&p{i}")).collect();
        let run = |f: &str| format!("cx.{f}(&Q{id}, &[{}]).await?", refs.join(", "));
        let (ty, call) = match op {
            "all" => (list(row), run(&format!("all::<T_{}>", t.name))),
            "one" => (opt(row), run(&format!("one::<T_{}>", t.name))),
            "insert" if t.can_clash() => (opt(row), run(&format!("one::<T_{}>", t.name))),
            "insert" => (row, run(&format!("one::<T_{}>", t.name)) + ".ok_or(Stop::Conflict)?"),
            "count" => (Ty::Int, run("count")),
            "group" => (list(result.clone()), run(&format!("all::<T_{}>", sort_by.name))),
            _ if total => {
                let read = read(&result, 0);
                (result, format!("{{ let rows = {}; let (a, r) = (cx.arena, &rows[0]); {read} }}", run("rows")))
            }
            _ if password => (Ty::Int, run("count")),
            _ => (Ty::Int, run("exec")),
        };
        (ty, format!("{{ {lets}{checks}{call} }}"))
    }
}
