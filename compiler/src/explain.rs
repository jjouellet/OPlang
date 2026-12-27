//! `oplang explain`: what a program can do, in plain English.
use crate::check::{bare, env_name, people, show, Picks, Public};
use crate::syntax::*;
use std::fmt::Write;

fn effect(e: &str) -> &str {
    match e {
        "db.read" => "reads the database",
        "db.write" => "changes the database",
        "auth" => "handles passwords or sessions",
        "secrets" => "uses secret keys",
        "clock" => "reads the time",
        "random" => "makes random tokens",
        "log" => "writes to the log",
        "request" => "reads what the browser says",
        "cookies" => "sets cookies",
        "http.read" => "asks other services",
        "http.write" => "sends to other services",
        e => e,
    }
}

/// A name that can be any text. In quotes if it could pass for something else,
/// and with the number of each letter that can look like one from a to z.
fn name(n: &str) -> String {
    let plain = !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "_-.[]".contains(c));
    if plain { n.into() } else { format!("\"{}\"", n.escape_default()) }
}
/// The same, always in quotes.
fn quoted(n: &str) -> String {
    format!("\"{}\"", n.escape_default())
}
/// What a field holds, with its limits.
fn field(c: &Column, stored: bool) -> String {
    let mut all = notes(c);
    all.extend(c.other.as_ref().map(|o| match stored {
        true => format!("called {} in the database", quoted(&o.0)),
        false => format!("sent as {}", if name(&o.0) == o.0 { format!("`{}`", o.0) } else { name(&o.0) }),
    }));
    format!("    {}: {}\n", c.name, all.join(", "))
}
fn notes(c: &Column) -> Vec<String> {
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
    notes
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

/// Every value in the program that `find` picks: what it is in, and its place.
fn each<'p>(p: &'p Program, find: &dyn Fn(&'p Expr) -> bool) -> Vec<(String, &'p Expr)> {
    let mut out = vec![];
    let bodies = p.routes.iter().map(|r| (format!("{} {}", r.method, r.path), &r.body)).chain(p.funcs.iter().map(|f| (format!("function {}", f.name), &f.body)));
    for (name, body) in bodies {
        for s in body {
            crate::walk::stmt(s, &mut |e| if find(e) { out.push((name.clone(), e)) });
        }
    }
    out
}

/// `a`, `a and b`, or `a, b and c`.
fn listed(all: &[String]) -> String {
    match all {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        all => all.concat(),
    }
}
/// The columns of `t` that lead to what a list is for, straight or over other rows.
fn roads<'p>(p: &'p Program, t: &'p Table, list: &str) -> Vec<&'p str> {
    let find = |n: &str| p.tables.iter().find(|t| t.stored && t.name == n);
    let to = |c: &'p Column| if let Ty::Id(to) = bare(&c.ty) { Some(to.as_str()).filter(|to| *to != "User") } else { None };
    let end = find(list).and_then(|l| l.cols.iter().find(|c| l.owner.as_ref().is_some_and(|o| o.0 == c.name))).and_then(to);
    let Some(end) = end.filter(|end| *end != t.name) else { return vec![] };
    let leads = |from: &'p str| {
        let mut seen = vec![from];
        let mut i = 0;
        while let Some(at) = seen.get(i).copied() {
            let more: Vec<&str> = find(at).into_iter().flat_map(|t| &t.cols).filter_map(to).filter(|n| !seen.contains(n)).collect();
            seen.extend(more);
            i += 1;
        }
        seen.contains(&end)
    };
    t.cols.iter().filter(|c| to(c).is_some_and(leads)).map(|c| c.name.as_str()).collect()
}

/// What the lines in a table say about others than the owner of a row, each with
/// where it is.
fn others(p: &Program, t: &Table, code: &dyn Fn(&Expr) -> String) -> Vec<(String, usize)> {
    // What a column points to, when that is no person.
    let thing = |c: &str| t.cols.iter().find(|x| x.name == c).and_then(|x| match bare(&x.ty) {
        Ty::Id(to) if to != "User" => p.tables.iter().find(|t| t.name == *to),
        _ => None,
    });
    let mut out = vec![];
    // Whether people get rights by being in this table.
    let list = p.tables.iter().flat_map(|o| &o.rules).any(|r| matches!(&r.by, By::Table { name, .. } if *name == t.name));
    // The columns that say who may do what, here or with what this is a list for.
    let mut decides: Vec<&str> = vec![];
    for (o, r) in p.tables.iter().flat_map(|o| o.rules.iter().map(move |r| (o, r))) {
        let about = match &r.by {
            By::Table { name, .. } => *name == t.name,
            By::Account(_) => t.name == "User",
            _ => o.name == t.name,
        };
        if let (true, By::Table { person: c, .. } | By::Column(c, _)) = (about, &r.by) {
            decides.push(c);
        }
        // A row goes by the list for what one of its columns leads to.
        if let (true, By::Table { name, .. }) = (o.name == t.name, &r.by) {
            decides.extend(roads(p, t, name));
        }
        if let (true, Some(e)) = (about, &r.when) {
            crate::walk::expr(e, &mut |e| if let E::Col(c) = &e.k { decides.push(c) });
        }
    }
    for r in &t.rules {
        let does = |all: &[May]| {
            let [cols, reads] = [&r.cols, &r.reads].map(|all| listed(&all.iter().map(|c| format!("`{}`", c.0)).collect::<Vec<_>>()));
            listed(&all.iter().map(|m| match m {
                May::Read if r.reads.is_empty() => "read it".into(),
                May::Read => format!("read only its {reads}"),
                May::Change => format!("change its {cols}"),
                May::Add => "add one".into(),
                May::Delete => "delete it".into(),
            }).collect::<Vec<_>>())
        };
        // By a thing, reading takes less than the rest.
        let (reads, rest): (Vec<May>, Vec<May>) = r.may.iter().partition(|m| **m == May::Read);
        let who: Vec<(String, Vec<May>)> = match &r.by {
            By::Everyone => vec![("everyone, also without an account,".into(), r.may.clone())],
            By::SignedIn => vec![("everyone with an account".into(), r.may.clone())],
            By::Table { name, person, .. } => {
                // A list belongs to what it is for, and that can be this row, or
                // what one of its columns points to.
                let of = p.tables.iter().find(|l| l.name == *name).and_then(|l| l.cols.iter().find(|c| l.owner.as_ref().is_some_and(|o| o.0 == c.name)));
                let what = match of {
                    Some(c) if *name == t.name => format!("its `{}`", c.name),
                    Some(c) if *bare(&c.ty) != Ty::Id(t.name.clone()) => match t.cols.iter().find(|x| bare(&x.ty) == bare(&c.ty)) {
                        Some(x) => format!("its `{}`", x.name),
                        None => format!("the same `{}`", c.name),
                    },
                    _ => "it".into(),
                };
                vec![(format!("whoever is in `{name}.{person}` for {what}"), r.may.clone())]
            }
            By::Account(_) => vec![(format!("whoever has an account with `{}`", r.when.as_ref().map_or(String::new(), code)), r.may.clone())],
            By::Column(c, _) if t.cols.iter().any(|x| x.name == *c && *bare(&x.ty) == Ty::Text) => {
                // Nobody here knows how that one makes them.
                let made = if t.theirs { ", which the other program may fill in" } else { "" };
                vec![(format!("whoever was given its `{c}`{made}, also without an account,"), r.may.clone())]
            }
            By::Column(c, _) => match (thing(c), &r.takes) {
                (Some(_), Some(x)) => {
                    let cols = listed(&x.cols.iter().map(|c| format!("`{}`", c.0)).collect::<Vec<_>>());
                    let what = match (&x.may, x.cols.is_empty()) {
                        (May::Read, true) => format!("read all of its `{c}`"),
                        (_, true) => format!("change something in its `{c}`"),
                        (m, false) => format!("{} the {cols} of its `{c}`", m.word()),
                    };
                    vec![(format!("whoever may {what}"), r.may.clone())]
                }
                (Some(to), None) => {
                    let all = if to.rules.iter().any(|r| !r.reads.is_empty()) { "all of " } else { "" };
                    vec![(format!("whoever may read {all}its `{c}`"), reads), (format!("whoever may change its `{c}`"), rest)]
                }
                (None, _) => vec![(format!("the person in its `{c}`"), r.may.clone())],
            },
        };
        let same = |o: &Rule| match (&r.by, &o.by) {
            (By::Everyone, By::Everyone) | (By::SignedIn, By::SignedIn) => true,
            (By::Account(_), By::Account(_)) => r.when.as_ref().map(code) == o.when.as_ref().map(code),
            (By::Column(a, _), By::Column(b, _)) => a == b && r.takes.is_none() && o.takes.is_none(),
            (By::Table { name: a, person: x, .. }, By::Table { name: b, person: y, .. }) => a == b && x == y,
            _ => false,
        };
        for (who, may) in who.into_iter().filter(|w| !w.1.is_empty()) {
            let there = if matches!(r.by, By::Table { .. }) { " there" } else { "" };
            let when = r.when.as_ref().filter(|_| !matches!(r.by, By::Account(_)));
            let when = when.map_or(String::new(), |e| format!(", if `{}`{there}", code(e)));
            // That is a part of it, and not said by another line.
            let sees = may.iter().any(|m| matches!(m, May::Change | May::Delete)) && !may.contains(&May::Read);
            let all = |o: &Rule| o.may.contains(&May::Read) && o.reads.is_empty() && (o.when.is_none() || matches!(o.by, By::Account(_)));
            let parted = t.name == "User" || t.rules.iter().any(|r| !r.reads.is_empty());
            let sees = sees && !parted && !t.rules.iter().any(|o| all(o) && same(o));
            let sees = if sees { ", and then also read it" } else { "" };
            let joins = list && may.contains(&May::Add) && !matches!(r.by, By::Table { .. } | By::Account(_)) && !matches!(&r.by, By::Column(c, _) if thing(c).is_some());
            let so = if joins {
                ". So people can let themselves in"
            } else if may.contains(&May::Change) && r.cols.iter().any(|c| decides.contains(&c.0.as_str())) {
                ". So they can change who may do what"
            } else {
                ""
            };
            out.push((format!("{who} may {}{when}{sees}{so}", does(&may)), r.s.0));
        }
    }
    if t.owner.is_none() && t.name != "User" && t.rules.iter().all(|r| !r.may.contains(&May::Add)) {
        let hangs = t.rules.iter().any(|r| match &r.by {
            By::Column(c, _) => thing(c).is_some(),
            By::Table { name, person, .. } => !p.tables.iter().any(|l| l.name == *name && l.cols.iter().any(|c| c.name != *person && matches!(&c.ty, Ty::Id(to) if *to == t.name))),
            _ => false,
        });
        out.push((if hangs || !people(t).is_empty() { "nobody may add one" } else { "every route may add one" }.into(), t.s.0));
    }
    out
}

/// Which setting `e` is.
fn key_name(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Field(b, n, _) if matches!(&b.k, E::Name(s) if s == "settings") => Some(n),
        _ => None,
    }
}
/// The settings that go into the headers of a service.
fn keys(v: &Service) -> Vec<&str> {
    let mut out = vec![];
    v.headers.iter().for_each(|h| crate::walk::expr(&h.2, &mut |e| out.extend(key_name(e))));
    out
}

/// How long a cookie stays, if `e` says after how many days it goes.
fn days(e: Option<&Expr>, code: &dyn Fn(&Expr) -> String) -> String {
    match e.map(|e| (&e.k, e)) {
        Some((E::Int(1), _)) => "for 1 day".into(),
        Some((E::Int(n), _)) => format!("for {n} days"),
        Some((_, e)) => format!("for as many days as `{}` says, at most 400", code(e)),
        None => "for as long as the program says".into(),
    }
}
/// How long someone stays signed in. `keep` is what they chose, if they can.
fn stays(keep: Option<&Expr>, code: &dyn Fn(&Expr) -> String) -> String {
    const SHORT: &str = "until the browser closes, and at most 16 hours";
    match keep.map(|e| (&e.k, e)) {
        None | Some((E::Bool(false), _)) => SHORT.into(),
        Some((E::Bool(true), _)) => "for 30 days, also for people who did not ask for that".into(),
        Some((_, e)) => format!("{SHORT}, or for 30 days if `{}`", code(e)),
    }
}
/// Where a cookie is set, the call that does it, and how long it stays then.
type Setting<'p> = (String, &'p Expr, String);
/// Every cookie, with the places that set it.
fn cookies<'p>(p: &'p Program, code: &dyn Fn(&Expr) -> String) -> Vec<(String, Vec<Setting<'p>>)> {
    let mut all: Vec<(String, Vec<_>)> = vec![];
    for (place, e) in each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if n == "cookie" || n == "auth")))) {
        let E::Call(f, a) = &e.k else { continue };
        let E::Field(b, m, _) = &f.k else { continue };
        let ours = matches!(&b.k, E::Name(n) if n == "auth");
        let long = match (ours, m.as_str()) {
            (true, "login") => stays(a.get(2), code),
            (true, "sign_in") => stays(a.get(1), code),
            (true, "logout") | (false, "remove") => "removes it".into(),
            (false, "set") => days(a.get(2), code),
            _ => continue,
        };
        let named = match a.first().map(|e| &e.k) {
            _ if ours => "session: who is signed in".into(),
            Some(E::Str(parts)) => parts.iter().map(|p| if let Part::Lit(l) = p { l.as_str() } else { "..." }).collect(),
            _ => "...".to_string(),
        };
        let named = format!("__Host-{named}");
        let at = all.iter().position(|c| c.0 == named).unwrap_or_else(|| {
            all.push((named, vec![]));
            all.len() - 1
        });
        all[at].1.push((place, e, long));
    }
    all
}

/// Most files that are listed by name.
const SHOWN: usize = 50;

pub fn explain(p: &Program, src: &str, files: &[Public], place: &dyn Fn(usize) -> String) -> String {
    let code = |e: &Expr| one_line(src, &p.comments, e.s);
    let mut picks = None;
    let mut out = String::from("DATA\n");
    for t in p.tables.iter().filter(|t| t.stored) {
        let nobody = if t.nobody.is_some() { " (belongs to nobody)" } else { "" };
        let who = t.owner.as_ref().map_or(nobody.to_string(), |(o, _)| match t.cols.iter().find(|c| c.name == *o) {
            Some(Column { ty: Ty::Id(to), .. }) if to != "User" => format!(" (each belongs to whoever has its `{o}`)"),
            _ => format!(" (each belongs to its `{o}`)"),
        });
        let called = match (&t.other, t.theirs) {
            (_, true) => {
                let of = t.place.as_ref().map_or(String::new(), |(db, _)| format!(" in the database {db}"));
                format!(", the table {}{of} that another program takes care of", quoted(&t.called()))
            }
            (Some(o), _) => format!(", called {} in the database", quoted(&o.0)),
            _ => String::new(),
        };
        _ = writeln!(out, "  {}{called}{who}", t.name);
        let key = match t.key.kind {
            Kind::Number if t.key.name == "id" => None,
            Kind::Number => Some("a number that the database gives"),
            Kind::Uuid => Some("one that nobody can guess"),
            Kind::Text => Some("a text that whoever adds one gives"),
            Kind::None => None,
        };
        if let Some(key) = key {
            _ = writeln!(out, "    id: {key}{}", if t.key.name == "id" { String::new() } else { format!(", called {} in the database", quoted(&t.key.name)) });
        }
        t.cols.iter().for_each(|c| out.push_str(&field(c, true)));
        for u in &t.uniques {
            let names: Vec<_> = u.iter().map(|c| c.0.as_str()).collect();
            _ = writeln!(out, "    no two with the same {}", names.join(" and "));
        }
        for (c, _) in &t.gone {
            _ = writeln!(out, "    {} goes, with all that is in it, once the new version runs", quoted(c));
        }
    }
    for (t, _) in &p.gone {
        _ = writeln!(out, "  the table {} goes, with all that is in it, once the new version runs", quoted(t));
    }
    let mut parts = vec![];
    p.tables.iter().filter(|t| t.stored).for_each(|t| inside(p, &t.cols, &mut parts));
    p.routes.iter().filter_map(|r| r.input.as_ref()).for_each(|i| inside(p, &i.cols, &mut parts));
    for t in parts {
        _ = writeln!(out, "  {} (inside a column or a request)", t.name);
        t.cols.iter().for_each(|c| out.push_str(&field(c, false)));
    }
    out.push_str("\nPAGES AND ACTIONS\n");
    for r in &p.routes {
        let who = match &r.access {
            Some(Access::SignedIn(_, _, None)) => "signed-in users".into(),
            Some(Access::SignedIn(_, _, Some(e))) => format!("signed-in users when {}", code(e)),
            Some(Access::SignedBy { how, header, key, .. }) => {
                let way = match how.as_str() {
                    _ if *header => format!("in the header {how}"),
                    "stripe" => "the way Stripe does".into(),
                    "slack" => "the way Slack does".into(),
                    _ => "the way standardwebhooks.com says".into(),
                };
                format!("whoever signs it with {}, {way}", key_name(key).map_or("a key".into(), env_name))
            }
            _ => "anyone".into(),
        };
        _ = writeln!(out, "  {} {}", r.method, r.path);
        _ = writeln!(out, "    who:   {who}");
        let trusted = match &r.access {
            Some(Access::SignedIn(who, s, Some(e))) => picks.get_or_insert_with(|| Picks::new(p)).picked(who, *s, e),
            by => matches!(by, Some(Access::SignedBy { .. })),
        };
        let does: Vec<_> = r.uses.names.iter().map(|e| match &*e.0 {
            "mail" if trusted => "sends any number of mails",
            "mail" if matches!(&r.access, Some(Access::Public(_)) | None) => "sends mail (at most 10 times for each visitor in 5 minutes, and 10 to each address)",
            "mail" => "sends mail (at most 100 for each person in 5 minutes, and 10 to each address)",
            e => effect(e),
        }).collect();
        _ = writeln!(out, "    does:  {}", if does.is_empty() { "only shows a page".into() } else { does.join(", ") });
        if let Some(takes) = &r.input {
            let f: Vec<_> = takes.cols.iter().map(|c| format!("{} ({})", name(c.called()), show(&c.ty))).collect();
            _ = writeln!(out, "    takes: {}", f.join(", "));
        }
    }
    if !p.settings.is_empty() {
        out.push_str("\nSETTINGS OF THE SERVER\n");
    }
    for c in &p.settings {
        let mut notes = notes(c);
        match &c.default {
            Some(e) => notes.push(format!("{} if not set", code(e))),
            None if !matches!(c.ty, Ty::Opt(_)) => notes.push("required".into()),
            None => {}
        }
        _ = writeln!(out, "  {}: {}", env_name(&c.name), notes.join(", "));
        if c.ty == Ty::SecretKey {
            let mut users: Vec<_> = each(p, &|e| matches!(&e.k, E::Field(b, n, _) if *n == c.name && matches!(&b.k, E::Name(s) if s == "settings"))).into_iter().map(|u| u.0).collect();
            for r in &p.routes {
                if matches!(&r.access, Some(Access::SignedBy { key, .. }) if key_name(key) == Some(&c.name)) {
                    users.push(format!("{} {}", r.method, r.path));
                }
            }
            for v in &p.services {
                if keys(v).contains(&c.name.as_str()) {
                    users.push(format!("service {}, which it is sent to", v.name));
                }
            }
            users.extend(p.databases.iter().filter(|d| d.setting.0 == c.name).map(|d| format!("database {}, as its address", d.name)));
            users.dedup();
            _ = writeln!(out, "    used by {}", if users.is_empty() { "nothing".into() } else { users.join(", ") });
        }
    }
    if !p.services.is_empty() {
        out.push_str("\nOTHER SERVICES\n");
    }
    for v in &p.services {
        _ = writeln!(out, "  {}: {}", v.name, key_name(&v.address).map_or_else(|| code(&v.address), env_name));
        if !v.headers.is_empty() {
            let all: Vec<_> = v.headers.iter().map(|(n, _, e)| format!("{n}: {}", code(e))).collect();
            _ = writeln!(out, "    every call says {}", all.join(", "));
        }
        for (name, e) in each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if *n == v.name)))) {
            _ = writeln!(out, "    {name} ({})\n      {}", place(e.s.0), code(e));
        }
    }
    if !files.is_empty() {
        out.push_str("\nFILES THAT ANYONE CAN OPEN\n");
        for f in files.iter().take(SHOWN) {
            _ = writeln!(out, "  {} ({} KB)", f.path, f.size.div_ceil(1024));
        }
        if files.len() > SHOWN {
            _ = writeln!(out, "  and {} more", files.len() - SHOWN);
        }
    }
    let show = |out: &mut String, all: Vec<(String, &Expr)>| {
        for (name, e) in all {
            let rows: String = match &e.k {
                E::Db(_, q) => q.named.iter().rev().map(|(n, s)| format!("\n    where {n} = {}", one_line(src, &p.comments, *s))).collect(),
                _ => String::new(),
            };
            _ = writeln!(out, "  {name} ({})\n    {}{rows}", place(e.s.0), code(e));
        }
    };
    out.push_str("\nCOOKIES (kept in the browser of a visitor)\n");
    let all = cookies(p, &code);
    if all.is_empty() {
        out.push_str("  none\n");
    }
    for (name, places) in all {
        _ = writeln!(out, "  {}", name.escape_debug());
        for (who, e, long) in places {
            _ = writeln!(out, "    {who} ({}): {long}", place(e.s.0));
        }
    }
    let away = each(p, &|e| match &e.k {
        E::Call(f, a) => match &f.k {
            E::Name(n) if n == "redirect_outside" => true,
            E::Name(n) if n == "moved" => matches!(a.first(), Some(Expr { k: E::Str(parts), .. }) if matches!(parts.first(), Some(Part::Lit(l)) if l.starts_with("http"))),
            _ => false,
        },
        _ => false,
    });
    if !away.is_empty() {
        out.push_str("\nSENDS PEOPLE TO OTHER SITES\n");
        show(&mut out, away);
    }
    let mail = each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, m, _) if m == "send" && matches!(&b.k, E::Name(n) if n == "mail"))));
    if !mail.is_empty() {
        out.push_str("\nSENDS MAIL\n");
        show(&mut out, mail);
    }
    let tokens = each(p, &|e| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, m, _) if m == "token" && matches!(&b.k, E::Name(n) if n == "auth"))));
    if !tokens.is_empty() {
        out.push_str("\nLETS WHOEVER GETS A MESSAGE INTO AN ACCOUNT (worth a human look)\n");
        show(&mut out, tokens);
    }
    if p.tables.iter().any(|t| !t.rules.is_empty()) {
        out.push_str("\nWHO ELSE MAY DO WHAT (worth a human look)\n");
    }
    for t in p.tables.iter().filter(|t| !t.rules.is_empty()) {
        _ = writeln!(out, "  {}", t.name);
        for (line, at) in others(p, t, &code) {
            _ = writeln!(out, "    {line} ({})", place(at));
        }
    }
    out.push_str("\nCROSSES ACCOUNTS (worth a human look)\n");
    let all = each(p, &|e| matches!(&e.k, E::Db(_, q) if q.any_owner.is_some()));
    if all.is_empty() && p.tables.iter().all(|t| t.nobody.is_none()) {
        out.push_str("  nothing\n");
    }
    for t in p.tables.iter().filter(|t| t.nobody.is_some()) {
        _ = writeln!(out, "  {} ({})\n    points to a person with {}, but belongs to nobody, so each route decides who may see and change it", t.name, place(t.s.0), people(t));
    }
    show(&mut out, all);
    out
}
