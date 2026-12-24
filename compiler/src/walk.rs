//! Visits every expression in a statement.
use crate::syntax::*;

pub fn stmt<'p>(s: &'p Stmt, f: &mut dyn FnMut(&'p Expr)) {
    match s {
        Stmt::Let { e, .. } | Stmt::Set(_, _, e) | Stmt::Ex(e) | Stmt::Return(_, Some(e)) => expr(e, f),
        Stmt::Return(_, None) => {}
        Stmt::If(c, y, n) => {
            cond(c, f);
            y.iter().chain(n).for_each(|s| stmt(s, f));
        }
        Stmt::For(l, body) => {
            expr(&l.over, f);
            body.iter().for_each(|s| stmt(s, f));
        }
    }
}
fn cond<'p>(c: &'p Cond, f: &mut dyn FnMut(&'p Expr)) {
    match c {
        Cond::If(e) | Cond::Let(_, _, e) => expr(e, f),
    }
}
fn parts<'p>(p: &'p [Part], f: &mut dyn FnMut(&'p Expr)) {
    for p in p {
        if let Part::Ex(e) = p {
            expr(e, f);
        }
    }
}
fn nodes<'p>(n: &'p [Node], f: &mut dyn FnMut(&'p Expr)) {
    for n in n {
        match n {
            Node::Text(_) => {}
            Node::Ex(e) => expr(e, f),
            Node::For(l, kids) => {
                expr(&l.over, f);
                nodes(kids, f);
            }
            Node::If { cond: c, yes, no } => {
                cond(c, f);
                nodes(yes, f);
                nodes(no, f);
            }
            Node::Elem { attrs, kids, .. } => {
                for (_, _, a) in attrs {
                    match a {
                        Attr::Flag => {}
                        Attr::Str(p) => parts(p, f),
                        Attr::Ex(e) => expr(e, f),
                    }
                }
                nodes(kids, f);
            }
        }
    }
}
pub fn expr<'p>(e: &'p Expr, f: &mut dyn FnMut(&'p Expr)) {
    f(e);
    match &e.k {
        E::Int(_) | E::Float(_) | E::Bool(_) | E::None | E::Name(_) | E::Col(_) => {}
        E::Str(p) => parts(p, f),
        E::Field(e, ..) | E::Try(e) | E::Neg(e) | E::Not(e) => expr(e, f),
        E::Call(c, a) => {
            expr(c, f);
            a.iter().for_each(|e| expr(e, f));
        }
        E::Bin(_, a, b) => {
            expr(a, f);
            expr(b, f);
        }
        E::Rec(_, v) => v.iter().for_each(|x| expr(&x.2, f)),
        E::List(v) => v.iter().for_each(|e| expr(e, f)),
        E::Map(v) => v.iter().flat_map(|(k, v)| [k, v]).for_each(|e| expr(e, f)),
        E::Comp(c) => {
            c.turns.iter().for_each(|l| expr(&l.over, f));
            c.key.iter().chain([&c.value]).chain(&c.cond).chain(&c.group).for_each(|e| expr(e, f));
            c.order.iter().for_each(|k| expr(&k.0, f));
        }
        E::If(c, a, b) => {
            cond(c, f);
            expr(a, f);
            expr(b, f);
        }
        E::Match(e, arms) => {
            expr(e, f);
            arms.iter().for_each(|a| expr(&a.2, f));
        }
        E::Html(n) | E::Xml(n) => nodes(n, f),
        E::Db(_, q) => {
            q.of.iter().chain(&q.filter).chain(&q.limit).chain(&q.offset).for_each(|e| expr(e, f));
            q.fields.iter().for_each(|x| expr(&x.2, f));
            q.paths.iter().for_each(|p| expr(&p.value, f));
        }
    }
}
