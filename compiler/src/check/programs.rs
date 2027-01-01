//! Programs of the server that a job starts: `program agent "/usr/local/bin/agent"`.
//! Which one, and what is in its environment, only the program itself, the settings of
//! the server and a service that gives a token say. What a visitor typed can only ever be one argument, and never an option.

use super::jobs::uses;
use super::*;

/// What a function can do that gives a token just before a program starts. That can happen more
/// than once for the same run, and nobody hears of it, so it changes nothing here.
const GIVES: [&str; 7] = ["db.read", "secrets", "clock", "random", "log", "http.read", "http.write"];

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
        let (none, name) = ((if m == "again" { Ty::Err } else { Ty::Unit }, String::new()), &self.p.programs[i].name);
        let like = match m {
            "start" => format!("{name}.start(run.id, [\"--print\", \"--\", run.question], heard, ended)"),
            "again" => format!("{name}.again(how, run.id, [\"--print\", \"--\", run.question], heard, ended)"),
            "stop" => format!("{name}.stop(run.id)"),
            "tell" => format!("{name}.tell(run.id, answer)"),
            "close" => format!("{name}.close(run.id)"),
            _ => {
                self.unknown("OP101", "function", &format!("{name}.{m}"), s, &["start", "again", "stop", "tell", "close"].map(|m| format!("{name}.{m}")));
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
        let fits = match m {
            "start" => (4..=5).contains(&a.len()),
            "again" => (5..=6).contains(&a.len()),
            "tell" => a.len() == 2,
            _ => a.len() == 1,
        };
        if !fits {
            self.err("OP105", format!("Write it like `{like}`."), s).help =
                (m == "start").then(|| "What it takes: the id of the row that this run is about, the arguments, the job that gets its output, and the job that hears how it ended. After that can come files for it, like `{ \"in.jpg\": run.photo }`.".into());
            // The jobs are in the right place, only something before them is not.
            for e in a {
                if !matches!(&e.k, E::Name(n) if self.by_func.contains_key(n.as_str())) {
                    self.expr(e, None);
                }
            }
            return none;
        }
        // The same as `start`, and before that how it ended.
        let (how, a) = match m {
            "again" => (Some(self.want(&a[0], &Ty::Ended)), &a[1..]),
            _ => (None, a),
        };
        let times = self.p.programs[i].again;
        if how.is_some() {
            self.goes_on.insert(i);
            if times == 0 {
                self.err("OP510", format!("How often `{name}` can be started again has to be known."), s).help =
                    Some(format!("Write it behind the program: `program {name} \"/usr/local/bin/{name}\" again 2 times`."));
            }
        }
        let (t, id) = self.expr(&a[0], None);
        if !matches!(t, Ty::Id(_) | Ty::Err) {
            self.err("OP105", format!("This is the id of the row that the run is about, and not {}.", show(&t)), a[0].s).help = Some(format!("Write it like `{like}`."));
        }
        if let Ty::Id(n) = &t {
            self.gives_for(i, n, a[0].s);
        }
        let whose = format!("let id = {id}; let mut o = cx.buf(); id.json(&mut o, true); let id = rt::done(o);");
        if m == "stop" {
            return (Ty::Unit, format!("{{ {whose} cx.stop_program({name:?}, id).await? }}"));
        }
        if m == "tell" || m == "close" {
            if !self.p.programs[i].input {
                self.err("OP510", format!("`{name}` gets nothing to read, because it is declared without `input`."), s).help =
                    Some(format!("Write `input` behind it: `program {name} \"/usr/local/bin/{name}\" input`. Then it does not hear by itself that nothing more comes, so end that with `{name}.close(run.id)`."));
            }
            if m == "close" {
                return (Ty::Unit, format!("{{ {whose} cx.close_program(&G{i}, id).await? }}"));
            }
            let line = self.want(&a[1], &Ty::Text);
            return (Ty::Unit, format!("{{ {whose} let line = {line}; cx.tell_program(&G{i}, id, line).await? }}"));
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
        let files = a.get(4).map_or(String::new(), |e| self.its_files(i, e));
        if let Some(how) = how {
            // It takes the place of one that counted already.
            let q = self.query("INSERT INTO op_program (name, whose, args, heard, ended, starter, called, files, parts, tries) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) ON CONFLICT (name, whose) DO NOTHING".into());
            return (Ty::Bool, format!("{{ let how = {how}; {whose} let args: Vec<String> = vec![{given}]; cx.start_again(&Q{q}, {name:?}, id, &args, &{heard:?}, &{ended:?}, &[{files}], how, {times}).await? }}"));
        }
        let q = self.query(format!(
            "INSERT INTO op_program (name, whose, args, heard, ended, starter, called, files) SELECT $1, $2, $3, $4, $5, $6, $7, $8 \
             WHERE $6::text IS NULL OR (SELECT count(*) FROM (SELECT FROM op_program WHERE starter = $6 LIMIT {MOST_RUNS}) waits) < {MOST_RUNS} \
             ON CONFLICT (name, whose) DO NOTHING"
        ));
        (Ty::Unit, format!("{{ {whose} let args: Vec<String> = vec![{given}]; cx.start_program(&Q{q}, {name:?}, id, &args, &{heard:?}, &{ended:?}, &[{files}]).await? }}"))
    }

    /// The functions that give this program a token, each with the name that it has there.
    fn givers(&self, i: usize) -> Vec<(&'p str, &'p str, Span)> {
        self.p.programs[i].env.iter().filter_map(|(n, _, e)| if let E::Name(f) = &e.k { Some((&n[..], &f[..], e.s)) } else { None }).collect()
    }
    /// A function that takes the id of a run has to get the id that the run is about.
    fn gives_for(&mut self, i: usize, table: &str, s: Span) {
        for (_, f, _) in self.givers(i) {
            let takes = self.by_func.get(f).and_then(|f| f.params.first()).map(|p| &p.2);
            if let Some(Ty::Id(t)) = takes.filter(|t| **t != Ty::Id(table.into())) {
                self.err("OP105", format!("`{f}` gives this program a token for an Id<{t}>, and this is an Id<{table}>."), s).help = Some("Declare a second program with the same path, and a function of its own.".into());
            }
        }
    }
    /// `"GH_TOKEN": github_token`, a function that the worker asks just before each start. Gives the
    /// Rust for that.
    fn token(&mut self, program: &str, n: &str, f: &'p str, s: Span) -> String {
        let like = "fn github_token() -> SecretKey? uses http.write, clock, secrets { ... }";
        let Some(f) = self.by_func.get(f).copied() else {
            self.err("OP510", "What is in the environment of a program is fixed, comes from `settings`, or is what a function of yours gives.", s).help =
                Some(format!("Write it like `\"AGENT_KEY\": \"{{settings.agent_key}}\"`. For a token that a service gives for an hour, name a function without parentheses: `\"{n}\": github_token`, with `{like}`."));
            return String::new();
        };
        if f.job.is_some() || !matches!(bare(&f.ret), Ty::SecretKey) || !matches!(&f.params[..], [] | [(_, _, Ty::Id(_))]) {
            self.err("OP105", format!("`{}` cannot give {program} a token.", f.name), s).help =
                Some(format!("That is a function that takes nothing, or the id that the run is about, and gives a `SecretKey` or a `SecretKey?`, like `{like}`."));
            return String::new();
        }
        if let Some((e, at)) = f.uses.names.iter().find(|u| !GIVES.contains(&u.0.as_str())) {
            self.err("OP204", format!("`{}` gives a program its token, so it cannot use `{e}`.", f.name), *at).help =
                Some("It runs just before each start, and more than once if something goes wrong. Save what there is to save in the job that starts the program.".into());
        }
        let id = f.params.first().map_or(String::new(), |p| format!(", cx.whose(whose, {})?", from_json(&p.2, &Limits::default())));
        let (wait, some) = (if awaits(&f.uses) { ".await?" } else { "" }, matches!(f.ret, Ty::Opt(_)));
        let call = format!("f_{}(cx{id}){wait}", f.name);
        format!("({n:?}, {:?}, {}), ", f.name, if some { call } else { format!("Some({call})") })
    }

    /// The files that it finds in its folder: `{ "in.jpg": run.photo }`.
    fn its_files(&mut self, i: usize, e: &'p Expr) -> String {
        let E::Map(all) = &e.k else {
            self.err("OP105", "Here are the files that it finds in its folder, each with the name that it has there.", e.s).help = Some("Write it like `{ \"in.jpg\": run.photo }`, where `photo` is a column with a `File`.".into());
            self.expr(e, None);
            return String::new();
        };
        let (mut c, mut names) = (String::new(), HashSet::new());
        for (n, file) in all {
            let v = self.want(file, &Ty::File);
            match literal(n) {
                Some(name) if self.file_name(name, n.s) => {
                    if !names.insert(name) {
                        self.err("OP102", format!("`{}` gets two files with the name {name}.", self.p.programs[i].name), n.s);
                    }
                    _ = write!(c, "({name:?}, {v}), ");
                }
                Some(_) => {}
                None => self.err("OP510", "What a file is called there, is written in place.", n.s).help = Some("Write it like `\"in.jpg\"`. A name that someone else chose could be an option, or lead out of its folder.".into()),
            }
        }
        c
    }
    /// Whether this can be the name of a file in the folder of a program.
    fn file_name(&mut self, n: &str, s: Span) -> bool {
        let fits = n.len() <= 100 && n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !fits {
            self.err("OP105", "The name of a file for a program has only letters, digits, `.`, `_` and `-`, begins with a letter or a digit, and is in no other folder.", s).help = Some("Write it like `\"in.jpg\"`.".into());
        }
        fits
    }
    /// `how.file("out.mp4")` only finds what some program is declared to make.
    pub(super) fn made(&mut self, a: &'p [Expr]) {
        let [e] = a else { return };
        let all: Vec<String> = self.p.programs.iter().flat_map(|v| &v.gives).map(|g| g.0.clone()).collect();
        match literal(e) {
            Some(n) if all.iter().any(|g| g == n) => {}
            Some(n) => self.err("OP510", format!("No program is declared to make a file {n}."), e.s).help =
                Some(if all.is_empty() { format!("Write it behind the program: `gives \"{n}\" max 5_000_000`, in bytes.") } else { format!("Declared are {}. Others are written behind their program, like `gives \"{n}\" max 5_000_000`.", all.join(", ")) }),
            None => self.err("OP510", "Which file it is, is written in place.", e.s).help = Some("Write it like `how.file(\"out.mp4\")`.".into()),
        }
    }

    /// The program that a line of a test is about.
    fn plays(&mut self, who: &str, s: Span) -> Option<usize> {
        let i = self.by_program.get(who).copied();
        if i.is_none() {
            let all: Vec<_> = self.p.programs.iter().map(|v| v.name.clone()).collect();
            self.err("OP101", format!("Only a program can `say` or `end` something, and `{who}` is none."), s).help =
                Some(if all.is_empty() { "Declare it, like `program agent \"/usr/local/bin/agent\"`.".into() } else { format!("There is {}.", all.join(", ")) });
        }
        i
    }
    /// What a program would have said, in a test.
    pub(super) fn says(&mut self, who: &str, lines: &'p Expr, s: Span, b: &mut String) {
        let v = self.want(lines, &list(Ty::Text));
        if let Some(i) = self.plays(who, s) {
            _ = writeln!(b, "{{ let lines = {v}; w.says::<Program>(cx, &G{i}, lines).await?; }}");
        }
    }
    /// The worker that ran it is gone, in a test.
    pub(super) fn loses(&mut self, who: &str, s: Span, b: &mut String) {
        if let Some(i) = self.plays(who, s) {
            _ = writeln!(b, "w.loses::<Program>(cx, &G{i}).await?;");
        }
    }
    pub(super) fn ends(&mut self, who: &str, code: &'p Expr, with: &'p [(Option<String>, Span, Expr)], s: Span, b: &mut String) {
        let (code, i) = (self.want(code, &Ty::Int), self.plays(who, s));
        let (mut errors, mut files) = (None, String::new());
        for (name, at, e) in with {
            let v = self.want(e, &Ty::Text);
            let Some(i) = i else { continue };
            match name {
                None => {
                    if errors.replace(v).is_some() {
                        self.err("OP102", "`errors` is there twice.", *at);
                    }
                }
                Some(n) if self.p.programs[i].gives.iter().any(|g| g.0 == *n) => _ = write!(files, "({n:?}, {v}), "),
                Some(n) => {
                    let all: Vec<_> = self.p.programs[i].gives.iter().map(|g| g.0.clone()).collect();
                    self.unknown("OP510", &format!("file that `{who}` makes"), n, *at, &all);
                }
            }
        }
        if let Some(i) = i {
            _ = writeln!(b, "{{ let code = {code}; let errors = {}; let files: &[(&str, &str)] = &[{files}]; w.ends::<Program>(cx, &G{i}, code, errors, files).await?; }}", errors.unwrap_or_else(|| "\"\"".into()));
        }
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
        self.err("OP510", "Only a job has to do with a program, and not a route.", s).help =
            Some("Declare a job that does this, like `job begin(id: Id<Run>) uses db.read, programs { ... }`, and write `jobs.start(begin(run.id))` in the route. Then the program only starts when the request has ended well.".into());
    }

    /// Rust that gets the programs ready when the server starts.
    pub(super) fn programs(&mut self, out: &mut String) {
        let (mut all, mut tokens) = (String::new(), String::new());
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
            let mut made = HashSet::new();
            for (n, s, most) in &v.gives {
                if self.file_name(n, *s) && !made.insert(n) {
                    self.err("OP102", format!("`{n}` is there twice."), *s);
                }
                if *most as u64 > LARGEST_FILE {
                    self.err("OP306", format!("A file can have at most {} MB.", LARGEST_FILE / 1_000_000), *s).help = Some("The database keeps it. For a larger one, let the program bring it to a service that is made for that.".into());
                }
            }
            let most = v.gives.iter().map(|g| g.2 as u64).fold(0, u64::saturating_add);
            if let (true, Some((_, s, _))) = (most > LARGEST_FORM, v.gives.last()) {
                self.err("OP306", format!("This program can give {} MB at once.", most.div_ceil(1_000_000)), *s).help = Some(format!("Lower the sizes, so that all of its files together are at most {} MB. They are saved at once, together with how it ended.", LARGEST_FORM / 1_000_000));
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
            if v.again > 0 && !self.goes_on.contains(&i) {
                self.err("OP510", format!("Nothing starts `{}` again, so this does nothing.", v.name), v.s).help =
                    Some(format!("It does not happen by itself. The job that hears how it ended does that: `if {}.again(how, id, [\"--resume\"], heard, ended) {{ return }}`.", v.name));
            }
            let mut fresh = String::new();
            let (mut given, mut keys, mut names) = (String::new(), BTreeSet::new(), HashSet::new());
            for (n, s, e) in &v.env {
                if n.is_empty() || n.starts_with(|c: char| c.is_ascii_digit()) || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    self.err("OP105", "A name in the environment has letters, digits and `_`, like `\"AGENT_KEY\"`.", *s);
                } else if !names.insert(n) {
                    self.err("OP102", format!("`{n}` is set twice."), *s);
                }
                if let E::Name(f) = &e.k {
                    fresh += &self.token(&v.name, n, f, e.s);
                    continue;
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
            if !fresh.is_empty() {
                _ = writeln!(tokens, "{:?} => vec![{fresh}],", v.name);
            }
        }
        // Declaring a program says all of this already.
        self.used.clear();
        _ = write!(out, "Ok(())\n}}\nconst PROGRAMS: &'static [&'static Runs] = &[{all}];\n");
        if !tokens.is_empty() {
            _ = write!(out, "async fn tokens<'a>(cx: &'a Ctx<'a>, program: &str, whose: &'a str) -> Result<Vec<Token<'a>>, Stop> {{ Ok(match program {{\n{tokens}_ => vec![] }}) }}\n");
        }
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
                self.err("OP510", "What is in the environment of a program is fixed, comes from `settings`, or is what a function of yours gives.", x.s).help =
                    Some("Write it like `\"AGENT_KEY\": \"{settings.agent_key}\"`. What is different each time is an argument. Only a token that a service gives for an hour comes from a function, whose name stands there alone: `\"GH_TOKEN\": github_token`.".into());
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
