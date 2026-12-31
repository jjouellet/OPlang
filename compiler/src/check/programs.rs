//! Programs of the server that a job starts: `program agent "/usr/local/bin/agent"`.
//! Which one, and what is in its environment, only the program itself and the settings of
//! the server say. What a visitor typed can only ever be one argument, and never an option.

use super::jobs::uses;
use super::*;

/// What a text is made of: what is written there, and values.
fn pieces(e: &Expr) -> Vec<Result<&str, &Expr>> {
    match &e.k {
        E::Str(parts) => parts.iter().map(|p| match p {
            Part::Lit(l) => Ok(l.as_str()),
            Part::Ex(x) => Err(x),
        }).collect(),
        _ => vec![Err(e)],
    }
}
/// Text written in place, and nothing else.
fn fixed(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Str(parts) if parts.is_empty() => Some(""),
        _ => literal(e),
    }
}
/// Whether only the program and the server say what this is, whichever way it goes.
fn ours(e: &Expr) -> bool {
    match &e.k {
        E::If(all, last) => all.iter().all(|a| ours(&a.1)) && ours(last),
        E::Match(_, arms) => arms.iter().all(|a| ours(&a.2)),
        _ => fixed(e).is_some() || server_says(e),
    }
}

impl<'p> Gen<'p> {
    /// `agent.start(run.id, ["--print", "--", run.question], heard, ended)` and `agent.stop(run.id)`.
    pub(super) fn run_program(&mut self, i: usize, m: &str, a: &'p [Expr], s: Span) -> Typed {
        let (none, name) = ((Ty::Unit, String::new()), &self.p.programs[i].name);
        let like = match m {
            "start" => format!("{name}.start(run.id, [\"--print\", \"--\", run.question], heard, ended)"),
            "stop" => format!("{name}.stop(run.id)"),
            _ => {
                self.unknown("OP101", "function", &format!("{name}.{m}"), s, &["start", "stop"].map(|m| format!("{name}.{m}")));
                self.visit(a);
                return none;
            }
        };
        if self.ret == Ret::Route {
            // Whoever looks at the effects of the route says that, once.
            self.use_effect("programs", s);
            self.visit(a);
            return none;
        }
        self.use_effect("programs", s);
        if a.len() != if m == "start" { 4 } else { 1 } {
            self.err("OP105", format!("Write it like `{like}`."), s).help =
                (m == "start").then(|| "What it takes: the id of the row that this run is about, the arguments, the job that gets its output, and the job that hears how it ended.".into());
            self.visit(a);
            return none;
        }
        let (t, id) = self.expr(&a[0], None);
        if !matches!(t, Ty::Id(_) | Ty::Err) {
            self.err("OP105", format!("This is the id of the row that the run is about, and not {}.", show(&t)), a[0].s).help = Some(format!("Write it like `{like}`."));
        }
        let whose = format!("let id = {id}; let mut o = cx.buf(); id.json(&mut o, true); let id = rt::done(o);");
        if m == "stop" {
            return (Ty::Unit, format!("{{ {whose} cx.stop_program({name:?}, id).await? }}"));
        }
        let (mut given, mut after) = (String::new(), false);
        if let E::List(all) = &a[1].k {
            for e in all {
                given += &self.argument(e, after);
                after |= fixed(e) == Some("--");
            }
        } else {
            self.err("OP510", "The arguments are written in place, each one for itself.", a[1].s).help = Some("Write it like `[\"--print\", \"--\", run.question]`. A list from somewhere else could have any option in it.".into());
            self.visit(&a[1..2]);
        }
        let id = Ty::Id(if let Ty::Id(n) = &t { n.clone() } else { "Run".into() });
        let known = matches!(t, Ty::Id(_));
        let heard = self.hears(&a[2], "heard", &[id.clone(), Ty::Int, list(Ty::Text)], &["id", "part", "lines"], known);
        let ended = self.hears(&a[3], "ended", &[id, Ty::Ended], &["id", "how"], known);
        let q = self.query(format!(
            "INSERT INTO op_program (name, whose, args, heard, ended, starter) SELECT $1, $2, $3, $4, $5, $6 \
             WHERE $6::text IS NULL OR (SELECT count(*) FROM (SELECT FROM op_program WHERE starter = $6 LIMIT {MOST_RUNS}) waits) < {MOST_RUNS} \
             ON CONFLICT (name, whose) DO NOTHING"
        ));
        (Ty::Unit, format!("{{ {whose} let args: Vec<String> = vec![{given}]; cx.start_program(&Q{q}, {name:?}, id, &args, &{heard:?}, &{ended:?}).await? }}"))
    }

    /// One argument. Before a fixed `"--"`, it cannot be something that a visitor made into an option.
    fn argument(&mut self, e: &'p Expr, after: bool) -> String {
        let parts = pieces(e);
        // `--model={x}` is that option whatever comes after it, and `page {x}` is none.
        let safe = after || matches!(parts.first(), Some(Ok(l)) if !l.starts_with('-') || l.contains('='));
        let mut c = String::from("{ let mut o = cx.buf(); ");
        for (n, p) in parts.into_iter().enumerate() {
            let x = match p {
                Ok(l) => {
                    _ = write!(c, "o.push_str({l:?}); ");
                    continue;
                }
                Err(x) => x,
            };
            let (t, v) = self.expr(x, None);
            if !self.printable(&t, x.s, "an argument of a program") {
                continue;
            }
            // Of what these are, nothing begins with a letter that someone chose.
            let harmless = match &t {
                Ty::Int | Ty::Float | Ty::Decimal(_) | Ty::Date | Ty::TimeOfDay | Ty::Enum(_) | Ty::Err => true,
                Ty::Id(n) => self.p.key(n) != Kind::Text,
                _ => ours(x),
            };
            if !safe && !harmless {
                self.err("OP510", if n == 0 { "This could begin with `-`, and then the program takes it for an option." } else { "This could make another option out of the one before it." }, x.s).help =
                    Some("Put a fixed `\"--\"` somewhere before it, if the program knows that: `[\"--print\", \"--\", run.question]`. Or write it behind the name of its option: `\"--title={run.title}\"`.".into());
            }
            _ = write!(c, "{{ let t = {v}; Put::text(&t, &mut o); }} ");
        }
        c + "o.to_string() }, "
    }

    /// The job that a program tells something, and what its values are called.
    fn hears(&mut self, e: &'p Expr, like: &str, takes: &[Ty], names: &[&str], known: bool) -> Vec<String> {
        let want = || format!("job {like}({}) uses db.write {{ ... }}", names.iter().zip(takes).map(|(n, t)| format!("{n}: {}", show(t))).collect::<Vec<_>>().join(", "));
        let f = if let E::Name(n) = &e.k { self.by_func.get(n.as_str()).copied().filter(|f| f.job.is_some()) } else { None };
        let Some(f) = f else {
            self.err("OP105", "This is the name of a job, without parentheses.", e.s).help = Some(format!("Declare it like `{}`, and write `{like}` here.", want()));
            return vec![];
        };
        let fits = f.params.len() == takes.len() && f.params.iter().zip(takes).all(|((_, _, t), want)| t == want || !known && matches!((t, want), (Ty::Id(_), Ty::Id(_))));
        if !fits || f.every().is_some() {
            self.err("OP105", format!("`{}` is told something else than it takes.", f.name), e.s).help = Some(format!("Declare it like `{}`.", want()));
        }
        [&f.name].into_iter().chain(f.params.iter().map(|p| &p.0)).cloned().collect()
    }

    /// A route that nobody has to sign in for must not lead to a program, wherever it does.
    pub(super) fn no_programs(&mut self, r: &'p Route) {
        if let Some((_, s)) = r.uses.names.iter().find(|u| u.0 == "programs") {
            self.only_a_job(*s);
        }
        if !matches!(r.access, Some(Access::Public(_))) || !uses(&r.uses, "jobs") {
            return;
        }
        if let Some((n, s)) = self.led(&r.body, &self.running) {
            self.err("OP510", format!("Anyone could start a program of the server here, because `{n}` leads to one."), s).help =
                Some("Let people sign in for it: `access signed_in(user)`, best with a `when`. A program can cost a lot, and do a lot.".into());
        }
    }

    pub(super) fn only_a_job(&mut self, s: Span) {
        self.err("OP510", "Only a job starts or stops a program, and not a route.", s).help =
            Some("Declare a job that does this, like `job begin(id: Id<Run>) uses db.read, programs { ... }`, and write `jobs.start(begin(run.id))` in the route. Then the program only starts when the request has ended well.".into());
    }

    /// Rust that gets the programs ready when the server starts.
    pub(super) fn programs(&mut self, out: &mut String) {
        let mut all = String::new();
        out.push_str("fn programs(cx: &Ctx) -> Result<(), String> {\n");
        let mut seen = HashSet::new();
        for (i, v) in self.p.programs.iter().enumerate() {
            _ = write!(all, "&G{i}, ");
            if !seen.insert(&v.name) || self.by_service.contains_key(v.name.as_str()) {
                self.err("OP102", format!("`{}` is declared twice.", v.name), v.s);
            }
            if NAMESPACES.contains(&v.name.as_str()) || ["db", "settings", "form", "query", "body"].contains(&v.name.as_str()) {
                self.err("OP102", format!("`{}` is built in. Pick a different name.", v.name), v.s);
            }
            let path = match literal(&v.path) {
                Some(l) => {
                    if !l.starts_with('/') || l.ends_with('/') || l.chars().any(char::is_control) {
                        self.err("OP510", "This is the whole path of the program, from the first `/`.", v.path.s).help =
                            Some("Write it like `\"/usr/local/bin/agent\"`. There is no shell, so it has no arguments in it, and nothing looks for it in other folders.".into());
                    }
                    format!("{l:?}")
                }
                None if server_says(&v.path) => self.want(&v.path, &Ty::Text),
                None => {
                    self.err("OP510", "Which program it is, nobody else decides.", v.path.s).help =
                        Some(format!("Write its path in place, like `program {} \"/usr/local/bin/agent\"`, or take it from a setting: `settings.{}_path`.", v.name, v.name));
                    String::new()
                }
            };
            let (mut given, mut keys, mut names) = (String::new(), BTreeSet::new(), HashSet::new());
            for (n, s, e) in &v.env {
                if n.is_empty() || n.starts_with(|c: char| c.is_ascii_digit()) || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    self.err("OP105", "A name in the environment has letters, digits and `_`, like `\"AGENT_KEY\"`.", *s);
                } else if !names.insert(n) {
                    self.err("OP102", format!("`{n}` is set twice."), *s);
                }
                let mut here = BTreeSet::new();
                let code = self.environment(e, &mut here);
                let last = n.rsplit('_').next().unwrap_or("").to_ascii_lowercase();
                let open = here.is_empty() && !self.p.settings.iter().any(|c| is_open(&c.name) && matches!(&e.k, E::Field(_, n, _) if *n == c.name));
                if like_a_key(&last) && open {
                    self.err("OP302", format!("`{n}` is where a key goes, and only a `SecretKey` stays secret."), e.s).help =
                        Some(format!("Take it from a setting: `settings {{ {0}_key: SecretKey }}`, and `settings.{0}_key` here.", small_name(&v.name)));
                }
                keys.extend(here);
                _ = write!(given, "({n:?}, {code}), ");
            }
            let keys: String = keys.into_iter().map(|i| format!("({:?}, S{i}.get()), ", env_name(&self.p.settings[i].name))).collect();
            _ = writeln!(out, "G{i}.ready({path}, vec![{given}], vec![{keys}])?;");
        }
        // Declaring a program says all of this already.
        self.used.clear();
        _ = write!(out, "Ok(())\n}}\nconst PROGRAMS: &'static [&'static Runs] = &[{all}];\n");
    }
    /// What one name in the environment stands for, and the keys in it.
    fn environment(&mut self, e: &'p Expr, keys: &mut BTreeSet<usize>) -> String {
        let mut c = String::from("{ let mut o = cx.buf(); ");
        for p in pieces(e) {
            let x = match p {
                Ok(l) => {
                    _ = write!(c, "o.push_str({l:?}); ");
                    continue;
                }
                Err(x) => x,
            };
            let (E::Field(_, n, _), true) = (&x.k, server_says(x)) else {
                self.err("OP510", "What is in the environment of a program is fixed, or comes from `settings`.", x.s).help = Some("Write it like `\"AGENT_KEY\": \"{settings.agent_key}\"`. What is different each time is an argument.".into());
                continue;
            };
            let (t, v) = self.setting(n, x.s);
            if t == Ty::SecretKey {
                keys.extend(self.by_setting.get(n.as_str()));
                _ = write!(c, "rt::put_key(&mut o, {v}); ");
            } else if self.printable(&t, x.s, "the environment of a program") {
                _ = write!(c, "{{ let t = {v}; Put::text(&t, &mut o); }} ");
            }
        }
        c + "o.to_string() }"
    }
}
/// So many of one person can wait or run. Whoever starts more has to wait with that.
const MOST_RUNS: usize = 100;
