//! Visits every expression in a statement.
use crate::syntax::*;

/// The parts of `a and b and c`, or of `a or b or c`.
pub fn row(op: Op, e: &Expr) -> Vec<&Expr> {
    fn add<'p>(op: Op, e: &'p Expr, out: &mut Vec<&'p Expr>) {
        match &e.k {
            E::Bin(o, a, b) if *o == op => [a, b].into_iter().for_each(|e| add(op, e, out)),
            _ => out.push(e),
        }
    }
    let mut out = vec![];
    add(op, e, &mut out);
    out
}

pub fn stmt<'p>(s: &'p Stmt, f: &mut dyn FnMut(&'p Expr)) {
    stmt_if(s, &mut |e| {
        f(e);
        true
    });
}
pub fn expr<'p>(e: &'p Expr, f: &mut dyn FnMut(&'p Expr)) {
    expr_if(e, &mut |e| {
        f(e);
        true
    });
}

/// The functions and jobs that `e` itself names: the one that it calls, and the two that a
/// program tells something, as in `agent.start(run.id, [], heard, ended)`.
pub fn names(e: &Expr) -> Vec<(&str, Span)> {
    let E::Call(f, args) = &e.k else { return vec![] };
    match (&f.k, &args[..]) {
        (E::Name(n), _) => vec![(n, e.s)],
        (E::Field(on, m, _), [_, _, told @ ..] | [_, _, _, told @ ..]) if (m == "start" && args.len() - told.len() == 2 || m == "again" && args.len() - told.len() == 3) && told.len() >= 2 && matches!(on.k, E::Name(_)) => {
            told[..2].iter().filter_map(|a| if let E::Name(n) = &a.k { Some((&n[..], a.s)) } else { None }).collect()
        }
        _ => vec![],
    }
}

/// Every expression in a line of a test.
pub fn check<'p>(c: &'p Check, f: &mut dyn FnMut(&'p Expr)) {
    match c {
        Check::Assert(e) => expr(e, f),
        Check::Step { to, fields, .. } => [to].into_iter().chain(fields.iter().map(|x| &x.2)).for_each(|e| expr(e, f)),
        Check::Say { lines, .. } => expr(lines, f),
        Check::End { code, with, .. } => [code].into_iter().chain(with.iter().map(|x| &x.2)).for_each(|e| expr(e, f)),
        Check::Lost { .. } | Check::First(_) => {}
        Check::Do(s, _) => stmt(s, f),
    }
}

/// The same, but only goes into an expression if `f` says so.
pub fn stmt_if<'p>(s: &'p Stmt, f: &mut dyn FnMut(&'p Expr) -> bool) {
    match s {
        Stmt::Let { e, .. } | Stmt::Set(_, _, e) | Stmt::Ex(e) | Stmt::Return(_, Some(e)) => expr_if(e, f),
        // The queries that use such rows have the condition in them.
        Stmt::Return(_, None) | Stmt::Rows(..) => {}
        Stmt::If(all, no) => {
            for (c, yes) in all {
                expr_if(c.value(), f);
                yes.iter().for_each(|s| stmt_if(s, f));
            }
            no.iter().for_each(|s| stmt_if(s, f));
        }
        Stmt::For(l, body) => {
            expr_if(&l.over, f);
            body.iter().for_each(|s| stmt_if(s, f));
        }
    }
}
fn parts<'p>(p: &'p [Part], f: &mut dyn FnMut(&'p Expr) -> bool) {
    for p in p {
        if let Part::Ex(e) = p {
            expr_if(e, f);
        }
    }
}
pub fn nodes_if<'p>(n: &'p [Node], f: &mut dyn FnMut(&'p Expr) -> bool) {
    for n in n {
        match n {
            Node::Text(_) => {}
            Node::Ex(e) => expr_if(e, f),
            Node::For(l, kids) => {
                expr_if(&l.over, f);
                nodes_if(kids, f);
            }
            Node::If(all, no) => {
                for (c, yes) in all {
                    expr_if(c.value(), f);
                    nodes_if(yes, f);
                }
                nodes_if(no, f);
            }
            Node::Elem { attrs, kids, .. } => {
                for (_, _, a) in attrs {
                    match a {
                        Attr::Flag => {}
                        Attr::Str(p) => parts(p, f),
                        Attr::Ex(e) => expr_if(e, f),
                    }
                }
                nodes_if(kids, f);
            }
        }
    }
}
pub fn expr_if<'p>(e: &'p Expr, f: &mut dyn FnMut(&'p Expr) -> bool) {
    if !f(e) {
        return;
    }
    match &e.k {
        E::Int(_) | E::Float(_) | E::Bool(_) | E::None | E::Name(_) | E::Col(_) => {}
        E::Str(p) => parts(p, f),
        E::Field(e, ..) | E::Try(e) | E::Neg(e) | E::Not(e) => expr_if(e, f),
        E::Call(c, a) => {
            expr_if(c, f);
            a.iter().for_each(|e| expr_if(e, f));
        }
        E::Bin(_, a, b) => {
            expr_if(a, f);
            expr_if(b, f);
        }
        E::Rec(_, v) => v.iter().for_each(|x| expr_if(&x.2, f)),
        E::List(v) => v.iter().for_each(|e| expr_if(e, f)),
        E::Map(v) => v.iter().flat_map(|(k, v)| [k, v]).for_each(|e| expr_if(e, f)),
        E::Comp(c) | E::Holds(_, c) => {
            c.turns.iter().for_each(|l| expr_if(&l.over, f));
            c.key.iter().chain([&c.value]).chain(&c.cond).chain(&c.group).for_each(|e| expr_if(e, f));
            c.order.iter().for_each(|k| expr_if(&k.0, f));
        }
        E::If(all, no) => {
            for (c, yes) in all {
                expr_if(c.value(), f);
                expr_if(yes, f);
            }
            expr_if(no, f);
        }
        E::Match(e, arms) => {
            expr_if(e, f);
            arms.iter().for_each(|a| expr_if(&a.2, f));
        }
        E::Html(n) | E::Xml(n) => nodes_if(n, f),
        E::Db(_, q) => {
            q.whom.iter().flat_map(|w| w.who.iter().chain(&w.code)).chain(&q.of).chain(&q.filter).chain(&q.limit).chain(&q.offset).for_each(|e| expr_if(e, f));
            q.fields.iter().for_each(|x| expr_if(&x.2, f));
            q.paths.iter().for_each(|p| expr_if(&p.value, f));
        }
    }
}
