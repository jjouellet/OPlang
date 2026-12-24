//! `oplang explain`: what a program can do, in plain English.
use crate::check::show;
use crate::syntax::*;
use std::fmt::Write;

fn effect(e: &str) -> &str {
    match e {
        "db.read" => "reads the database",
        "db.write" => "changes the database",
        "auth" => "handles passwords or sessions",
        "clock" => "reads the time",
        "random" => "makes random tokens",
        "log" => "writes to the log",
        e => e,
    }
}

/// What a field holds, with its limits.
fn field(c: &Column) -> String {
    let mut notes = vec![show(&c.ty)];
    for (limits, each) in [(&c.limits, ""), (&c.items, "each ")] {
        limits.min.iter().for_each(|m| notes.push(format!("{each}at least {m}")));
        limits.max.iter().for_each(|m| notes.push(format!("{each}at most {m}")));
    }
    if c.unique {
        notes.push("no duplicates".into());
    }
    if c.cascade {
        notes.push("deleted together".into());
    }
    format!("    {}: {}\n", c.name, notes.join(", "))
}

/// Adds the records that these fields hold, and those inside them.
fn inside<'p>(p: &'p Program, cols: &'p [Column], found: &mut Vec<&'p Table>) {
    for c in cols {
        let mut t = &c.ty;
        while let Ty::Opt(inner) | Ty::List(inner) = t {
            t = inner;
        }
        let part = p.tables.iter().find(|x| matches!(t, Ty::Row(n) if *n == x.name));
        if let Some(part) = part.filter(|x| found.iter().all(|f| f.name != x.name)) {
            found.push(part);
            inside(p, &part.cols, found);
        }
    }
}

pub fn explain(p: &Program, src: &str, place: &dyn Fn(usize) -> String) -> String {
    let mut out = String::from("DATA\n");
    for t in p.tables.iter().filter(|t| t.stored) {
        let who = t.owner.as_ref().map_or(String::new(), |(o, _)| format!(" (each belongs to its `{o}`)"));
        _ = writeln!(out, "  {}{who}", t.name);
        t.cols.iter().for_each(|c| out.push_str(&field(c)));
        for u in &t.uniques {
            let names: Vec<_> = u.iter().map(|c| c.0.as_str()).collect();
            _ = writeln!(out, "    no two with the same {}", names.join(" and "));
        }
    }
    let mut parts = vec![];
    p.tables.iter().filter(|t| t.stored).for_each(|t| inside(p, &t.cols, &mut parts));
    p.routes.iter().filter_map(|r| r.input.as_ref()).for_each(|i| inside(p, &i.2, &mut parts));
    for t in parts {
        _ = writeln!(out, "  {} (inside a column or a request)", t.name);
        t.cols.iter().for_each(|c| out.push_str(&field(c)));
    }
    out.push_str("\nPAGES AND ACTIONS\n");
    for r in &p.routes {
        let who = match &r.access {
            Some(Access::SignedIn(_, _, None)) => "signed-in users".into(),
            Some(Access::SignedIn(_, _, Some(e))) => format!("signed-in users when {}", &src[e.s.0..e.s.1]),
            _ => "anyone".into(),
        };
        _ = writeln!(out, "  {} {}", r.method, r.path);
        _ = writeln!(out, "    who:   {who}");
        let does: Vec<_> = r.uses.names.iter().map(|e| effect(&e.0)).collect();
        _ = writeln!(out, "    does:  {}", if does.is_empty() { "only shows a page".into() } else { does.join(", ") });
        if let Some((_, _, cols)) = &r.input {
            let f: Vec<_> = cols.iter().map(|c| format!("{} ({})", c.name, show(&c.ty))).collect();
            _ = writeln!(out, "    takes: {}", f.join(", "));
        }
    }
    out.push_str("\nCROSSES ACCOUNTS (worth a human look)\n");
    let mut none = true;
    let bodies = p.routes.iter().map(|r| (format!("{} {}", r.method, r.path), &r.body)).chain(p.funcs.iter().map(|f| (format!("function {}", f.name), &f.body)));
    for (name, body) in bodies {
        for s in body {
            crate::walk::stmt(s, &mut |e| {
                if let E::Db(_, q) = &e.k {
                    if let Some(a) = q.any_owner {
                        none = false;
                        let text: Vec<_> = src[e.s.0..e.s.1].split_whitespace().collect();
                        _ = writeln!(out, "  {name} ({})\n    {}", place(a.0), text.join(" "));
                    }
                }
            });
        }
    }
    if none {
        out.push_str("  nothing\n");
    }
    out
}
