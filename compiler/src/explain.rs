//! `oplang explain`: what a program can do, in plain English.
use crate::check::show;
use crate::syntax::*;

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

pub fn explain(p: &Program, src: &str, place: &dyn Fn(usize) -> String) {
    println!("DATA");
    for t in p.tables.iter().filter(|t| t.stored) {
        let who = t.owner.as_ref().map_or(String::new(), |(o, _)| format!(" (each belongs to its `{o}`)"));
        println!("  {}{who}", t.name);
        for c in &t.cols {
            let mut notes = vec![show(&c.ty)];
            c.limits.min.iter().for_each(|m| notes.push(format!("at least {m}")));
            c.limits.max.iter().for_each(|m| notes.push(format!("at most {m}")));
            c.items.max.iter().for_each(|m| notes.push(format!("each at most {m}")));
            if c.unique {
                notes.push("no duplicates".into());
            }
            if c.cascade {
                notes.push("deleted together".into());
            }
            println!("    {}: {}", c.name, notes.join(", "));
        }
        for u in &t.uniques {
            let names: Vec<_> = u.iter().map(|c| c.0.as_str()).collect();
            println!("    no two with the same {}", names.join(" and "));
        }
    }
    println!("\nPAGES AND ACTIONS");
    for r in &p.routes {
        let who = match &r.access {
            Some(Access::SignedIn(_, _, None)) => "signed-in users".into(),
            Some(Access::SignedIn(_, _, Some(e))) => format!("signed-in users when {}", &src[e.s.0..e.s.1]),
            _ => "anyone".into(),
        };
        println!("  {} {}", r.method, r.path);
        println!("    who:   {who}");
        let does: Vec<_> = r.uses.names.iter().map(|e| effect(&e.0)).collect();
        println!("    does:  {}", if does.is_empty() { "only shows a page".into() } else { does.join(", ") });
        if let Some((_, _, cols)) = &r.input {
            let f: Vec<_> = cols.iter().map(|c| format!("{} ({})", c.name, show(&c.ty))).collect();
            println!("    takes: {}", f.join(", "));
        }
    }
    println!("\nCROSSES ACCOUNTS (worth a human look)");
    let mut none = true;
    let bodies = p.routes.iter().map(|r| (format!("{} {}", r.method, r.path), &r.body)).chain(p.funcs.iter().map(|f| (format!("function {}", f.name), &f.body)));
    for (name, body) in bodies {
        for s in body {
            crate::walk::stmt(s, &mut |e| {
                if let E::Db(_, q) = &e.k {
                    if let Some(a) = q.any_owner {
                        none = false;
                        let text: Vec<_> = src[e.s.0..e.s.1].split_whitespace().collect();
                        println!("  {name} ({})\n    {}", place(a.0), text.join(" "));
                    }
                }
            });
        }
    }
    if none {
        println!("  nothing");
    }
}
