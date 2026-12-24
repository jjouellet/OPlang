//! The `oplang` command.
mod check;
mod explain;
/// Shared with the runtime, so both read dates and numbers the same way.
#[path = "../../runtime/src/parse.rs"]
mod parse;
mod sql;
mod syntax;
mod walk;

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use syntax::{Diag, Program};

const HELP: &str = "oplang: a language and web framework for AI to write

  oplang check [path] [--json] [--fix]   find problems (--fix repairs the mechanical ones)
  oplang test [path]                     check, then run the program's tests
  oplang build [path] [-o file]          make one native program, tuned for speed
  oplang run [path]                      quick build, update the database, serve
  oplang explain [path]                  say in plain English what the program can do
  oplang guide                           print the language guide

path is a folder of .opl files or a single file. The default is this folder.
";

/// The runtime is built in, so the compiler works from any folder.
const RUNTIME: [(&str, &str); 14] = [
    ("Cargo.toml", include_str!("../../runtime/Cargo.toml")),
    ("src/lib.rs", include_str!("../../runtime/src/lib.rs")),
    ("src/auth.rs", include_str!("../../runtime/src/auth.rs")),
    ("src/db.rs", include_str!("../../runtime/src/db.rs")),
    ("src/decimal.rs", include_str!("../../runtime/src/decimal.rs")),
    ("src/input.rs", include_str!("../../runtime/src/input.rs")),
    ("src/json.rs", include_str!("../../runtime/src/json.rs")),
    ("src/limits.rs", include_str!("../../runtime/src/limits.rs")),
    ("src/map.rs", include_str!("../../runtime/src/map.rs")),
    ("src/parse.rs", include_str!("../../runtime/src/parse.rs")),
    ("src/server.rs", include_str!("../../runtime/src/server.rs")),
    ("src/time.rs", include_str!("../../runtime/src/time.rs")),
    ("src/value.rs", include_str!("../../runtime/src/value.rs")),
    ("src/zones.txt", parse::ZONES),
];
const LOCK: &str = include_str!("../app.lock");
/// How often each part of the runtime ran in two example apps. Release builds
/// use it to put the busy parts together. bench/record.sh makes it.
const RECORDING: &[u8] = include_bytes!("../app.profdata");
/// The Rust version it is for, then a hash of the code it was made from.
const RECORDED: &str = include_str!("../app.profdata.txt");
const GUIDE: &str = include_str!("../../GUIDE.md");
const MANIFEST: &str = r#"[package]
name = "app"
version = "0.1.0"
edition = "2021"

[dependencies]
rt = { package = "oplang-rt", path = "rt" }

[workspace]

[profile.dev]
debug = 0

[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
strip = true
# Arithmetic that overflows ends the request instead of wrapping around.
overflow-checks = true
"#;

/// Fixes that cannot change what a program is allowed to do or what it means.
const MECHANICAL: [&str; 3] = ["OP002", "OP203", "OP301"];
/// How many problems are written out at once. The rest would only be noise.
const SHOWN: usize = 200;

struct Source {
    text: String,
    /// (path, where it starts in `text`)
    files: Vec<(PathBuf, usize)>,
    /// Where each line of `text` starts.
    lines: Vec<usize>,
    root: PathBuf,
}

fn find(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let (path, name) = (e.path(), e.file_name());
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if e.file_type()?.is_dir() {
            find(&path, out)?;
        } else if path.extension().is_some_and(|x| x == "opl") {
            out.push(path);
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Source, String> {
    let mut paths = vec![];
    let root = if path.is_dir() {
        find(path, &mut paths).map_err(|e| format!("{}: {e}", path.display()))?;
        path.to_path_buf()
    } else {
        paths.push(path.to_path_buf());
        path.parent().filter(|p| *p != Path::new("")).unwrap_or(Path::new(".")).to_path_buf()
    };
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no .opl files in {}", path.display()));
    }
    let (mut text, mut files) = (String::new(), vec![]);
    for p in paths {
        let t = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        files.push((p, text.len()));
        text.push_str(&t);
        text.push('\n');
    }
    Ok(Source::new(text, files, root))
}

fn analyze(s: &Source) -> (Program, String, Vec<Diag>) {
    let (mut p, diags) = syntax::Parser::new(&s.text).program();
    if diags.iter().any(|d| d.code == "OP001") {
        // The rest of the program would only produce confusing follow-ups.
        return (p, String::new(), diags);
    }
    let (rust, more) = check::check(&mut p, &s.text, &|at| s.line(at));
    let mut all = diags;
    all.extend(more);
    all.sort_by_key(|d| d.span);
    (p, rust, all)
}

impl Source {
    fn new(text: String, files: Vec<(PathBuf, usize)>, root: PathBuf) -> Self {
        let lines = std::iter::once(0).chain(text.match_indices('\n').map(|(n, _)| n + 1)).collect();
        Source { text, files, lines, root }
    }
    /// (file, line, column), counting from 1.
    fn place(&self, at: usize) -> (&Path, usize, usize) {
        let at = self.text.floor_char_boundary(at);
        let (path, start) = &self.files[self.files.partition_point(|f| f.1 <= at).max(1) - 1];
        let line = self.lines.partition_point(|l| *l <= at);
        let above = self.lines.partition_point(|l| l < start);
        (path, line - above, self.text[self.lines[line - 1]..at].chars().count() + 1)
    }
    fn line(&self, at: usize) -> String {
        let (f, l, _) = self.place(at);
        format!("{}:{l}", f.display())
    }
    fn show(&self, d: &Diag) -> String {
        let (f, l, c) = self.place(d.span.0);
        let (from, to) = (self.text.floor_char_boundary(d.span.0), self.text.ceil_char_boundary(d.span.1));
        let start = self.text[..from].rfind('\n').map_or(0, |n| n + 1);
        let line = self.text[start..].lines().next().unwrap_or("");
        let width = self.text[from..to].lines().next().map_or(1, |s| s.chars().count().max(1));
        let help = d.help.as_ref().map_or(String::new(), |h| format!("\n    help: {h}"));
        format!("{}:{l}:{c}: {}: {}\n    {line}\n    {}{}{help}", f.display(), d.code, d.msg, " ".repeat(c - 1), "^".repeat(width))
    }
    fn json(&self, diags: &[Diag]) -> String {
        let q = |s: &str| {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    '\n' => o.push_str("\\n"),
                    c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o + "\""
        };
        let at = |n: usize| {
            let (_, l, c) = self.place(n);
            format!("{{\"line\":{l},\"column\":{c}}}")
        };
        let items: Vec<_> = diags.iter().take(SHOWN).map(|d| {
            let mut o = format!("{{\"code\":{},\"message\":{},\"file\":{},\"start\":{},\"end\":{}",
                q(d.code), q(&d.msg), q(&self.place(d.span.0).0.display().to_string()), at(d.span.0), at(d.span.1));
            if let Some(h) = &d.help {
                o += &format!(",\"help\":{}", q(h));
            }
            if let Some((s, t)) = &d.edit {
                o += &format!(",\"fix\":{{\"start\":{},\"end\":{},\"replace_with\":{}}}", at(s.0), at(s.1), q(t));
            }
            o + "}"
        }).collect();
        let more = diags.len() - items.len();
        let more = if more > 0 { format!(",\"not_shown\":{more}") } else { String::new() };
        format!("{{\"ok\":{},\"problems\":[{}]{more}}}", diags.is_empty(), items.join(","))
    }
    /// Applies mechanical fixes to the files. Returns how many.
    fn fix(&self, diags: &[Diag]) -> Result<usize, String> {
        let mut edits: Vec<_> = diags.iter().filter(|d| MECHANICAL.contains(&d.code)).filter_map(|d| d.edit.as_ref()).collect();
        edits.sort();
        edits.dedup();
        let mut edits = edits.into_iter().peekable();
        let mut n = 0;
        for (i, (path, start)) in self.files.iter().enumerate() {
            // `load` put a line break after each file.
            let end = self.files.get(i + 1).map_or(self.text.len(), |f| f.1) - 1;
            let (mut new, mut at) = (String::new(), *start);
            while let Some((s, t)) = edits.next_if(|e| e.0.1 <= end) {
                // Of two edits to the same place, the second waits for the next round.
                if s.0 >= at {
                    new += &self.text[at..s.0];
                    new += t;
                    at = s.1;
                    n += 1;
                }
            }
            if at > *start || !new.is_empty() {
                replace(path, &(new + &self.text[at..end])).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        Ok(n)
    }
}

/// Swaps a file's content in one step, so that a full disk or a crash cannot
/// leave half of someone's program.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let path = fs::canonicalize(path)?;
    let old = fs::metadata(&path)?;
    // Names that start with a dot are not part of the program.
    let new = path.with_file_name(format!(".{}.new", path.file_name().unwrap_or_default().display()));
    // Still there if an earlier run was stopped halfway.
    _ = fs::remove_file(&new);
    let write = || {
        let mut f = fs::File::create_new(&new)?;
        f.write_all(text.as_bytes())?;
        f.set_permissions(old.permissions())?;
        // Only root can give a file to someone else, and only root needs to.
        _ = std::os::unix::fs::fchown(&f, Some(old.uid()), Some(old.gid()));
        f.sync_all()?;
        fs::rename(&new, &path)
    };
    write().inspect_err(|_| _ = fs::remove_file(&new))
}

/// The compiler setting that uses the recording, if it fits this Rust version.
/// `OP_RECORDING=off` builds without it, any other value is a folder to record to.
fn recording(dir: &Path) -> Result<Option<String>, String> {
    match std::env::var("OP_RECORDING") {
        Ok(v) if v == "off" => return Ok(None),
        Ok(v) => return Ok(Some(format!("-Cprofile-generate={v}"))),
        Err(_) => {}
    }
    let want = RECORDED.lines().next().unwrap_or_default();
    let have = Command::new("rustc").arg("--version").output().map_err(|e| format!("cannot run rustc: {e}"))?;
    let have = String::from_utf8_lossy(&have.stdout);
    if have.split(' ').nth(1) != Some(want) {
        eprintln!("Note: built without the speed recording, which needs Rust {want}. The program works the same.");
        return Ok(None);
    }
    // The name changes with the content, so cargo notices a new recording.
    let hash = RECORDING.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let path = dir.join(format!("{hash:016x}.profdata"));
    if !fs::metadata(&path).is_ok_and(|m| m.len() == RECORDING.len() as u64) {
        fs::write(&path, RECORDING).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let path = fs::canonicalize(&path).map_err(|e| e.to_string())?;
    Ok(Some(format!("-Cprofile-use={}", path.display())))
}

/// Writes the Rust project and builds it. Returns the program's path.
fn build(s: &Source, rust: &str, release: bool) -> Result<PathBuf, String> {
    let dir = s.root.join(".oplang");
    let put = |p: PathBuf, t: &str| -> Result<(), String> {
        // Leave unchanged files alone, so cargo does not rebuild them.
        if fs::read_to_string(&p).is_ok_and(|old| old == t) {
            return Ok(());
        }
        let r = fs::create_dir_all(p.parent().unwrap()).and_then(|_| fs::write(&p, t));
        r.map_err(|e| format!("{}: {e}", p.display()))
    };
    put(dir.join(".gitignore"), "*\n")?;
    put(dir.join("Cargo.toml"), MANIFEST)?;
    put(dir.join("Cargo.lock"), LOCK)?;
    put(dir.join("src/main.rs"), rust)?;
    for (n, t) in RUNTIME {
        put(dir.join("rt").join(n), t)?;
    }
    let mut c = Command::new("cargo");
    c.args(["build", "--quiet", "--locked", "--manifest-path"]).arg(dir.join("Cargo.toml"));
    if release {
        c.arg("--release");
        if let Some(flag) = recording(&dir)? {
            let own = std::env::var("CARGO_ENCODED_RUSTFLAGS").ok();
            let own = own.or_else(|| std::env::var("RUSTFLAGS").ok().map(|f| f.split_whitespace().collect::<Vec<_>>().join("\x1f")));
            let flags: Vec<String> = own.into_iter().filter(|f| !f.is_empty()).chain([flag]).collect();
            c.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
        }
    }
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or(dir.join("target"), PathBuf::from);
    c.env("CARGO_TARGET_DIR", &target);
    let out = c.output().map_err(|e| format!("cannot run cargo: {e}"))?;
    if !out.status.success() {
        let log = String::from_utf8_lossy(&out.stderr);
        let why = match our_fault(&log) {
            true => "the generated Rust did not build. This is a bug in oplang, not in your program.",
            false => "cargo could not finish. The reason is below, and is not in your program.",
        };
        return Err(format!("{why}\n{log}"));
    }
    Ok(target.join(if release { "release/app" } else { "debug/app" }))
}

/// Whether Rust found an error in code from us. Otherwise something else went
/// wrong, such as a full disk or no way to download the libraries.
fn our_fault(log: &str) -> bool {
    log.split("\n\n").any(|m| m.starts_with("error") && (m.contains("--> src/") || m.contains("--> rt/src/")))
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let (mut json, mut fix, mut output, mut path) = (false, false, None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" => json = true,
            "--fix" => fix = true,
            "-o" => output = Some(PathBuf::from(args.next().ok_or("-o needs a file name")?)),
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a => path = Some(PathBuf::from(a)),
        }
    }
    match command.as_str() {
        "check" | "test" | "build" | "run" | "explain" => {}
        "guide" => {
            print!("{GUIDE}");
            return Ok(true);
        }
        "" | "help" | "--help" | "-h" => {
            print!("{HELP}");
            return Ok(true);
        }
        c => return Err(format!("unknown command `{c}`. Run `oplang help`.")),
    }
    let path = path.unwrap_or_else(|| ".".into());
    let mut s = load(&path)?;
    let (mut p, mut rust, mut diags) = analyze(&s);
    if fix {
        for _ in 0..10 {
            if s.fix(&diags)? == 0 {
                break;
            }
            s = load(&path)?;
            (p, rust, diags) = analyze(&s);
        }
    }
    if json {
        println!("{}", s.json(&diags));
    } else {
        diags.iter().take(SHOWN).for_each(|d| eprintln!("{}", s.show(d)));
    }
    if !diags.is_empty() {
        if !json {
            let more = if diags.len() > SHOWN { format!(", {SHOWN} of them shown") } else { String::new() };
            eprintln!("{} problem{}{more}", diags.len(), if diags.len() == 1 { "" } else { "s" });
        }
        return Ok(false);
    }
    match command.as_str() {
        "check" if !json => println!("No problems."),
        "explain" => print!("{}", explain::explain(&p, &s.text, &|at| s.line(at))),
        "test" => {
            let app = build(&s, &rust, false)?;
            return Ok(Command::new(app).arg("test").status().map_err(|e| e.to_string())?.success());
        }
        "build" => {
            let app = build(&s, &rust, true)?;
            let to = output.unwrap_or_else(|| s.root.join(".oplang/app"));
            fs::copy(&app, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            println!("Built {}", to.display());
        }
        "run" => {
            let app = build(&s, &rust, false)?;
            if p.tables.iter().any(|t| t.stored) && !Command::new(&app).arg("migrate").status().map_err(|e| e.to_string())?.success() {
                return Ok(false);
            }
            use std::os::unix::process::CommandExt;
            return Err(Command::new(app).exec().to_string());
        }
        _ => {}
    }
    Ok(true)
}

/// The compiler is recursive, so give it room for deeply nested programs.
fn with_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let t = std::thread::Builder::new().stack_size(512 << 20).spawn(f).expect("cannot start a thread");
    t.join().unwrap_or_else(|_| std::process::exit(101))
}

fn main() -> ExitCode {
    match with_stack(run) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn cases() {
        let all = include_str!("../../tests/cases.opl");
        let (shared, rest) = all.split_once("//# ").unwrap();
        let mut wrong = vec![];
        for case in rest.split("//# ") {
            let (title, code) = case.split_once('\n').unwrap();
            let want: BTreeSet<&str> = title.split(' ').take_while(|w| w.starts_with("OP")).collect();
            let diags = problems(format!("{shared}\n{code}"));
            let got: BTreeSet<&str> = diags.iter().map(|d| d.code).collect();
            if got != want {
                let all: Vec<_> = diags.iter().map(|d| format!("    {}: {}", d.code, d.msg)).collect();
                wrong.push(format!("{title}\n{}", all.join("\n")));
            }
        }
        assert!(wrong.is_empty(), "\n{} cases are wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Finds the problems, and writes them out in both ways.
    fn problems(text: String) -> Vec<Diag> {
        let s = Source::new(text, vec![("case".into(), 0)], ".".into());
        let all = analyze(&s).2;
        s.json(&all);
        all.iter().take(SHOWN).for_each(|d| assert!(s.show(d).contains(&d.msg)));
        all.iter().for_each(|d| assert!(d.span.0 <= d.span.1 && s.text.get(d.span.0..d.span.1).is_some(), "bad span in {d:?}"));
        all
    }
    fn codes(text: String) -> Vec<String> {
        problems(text).iter().map(|d| format!("{}: {}", d.code, d.msg)).collect()
    }

    /// The guide is what AIs learn from, so what it says has to be true.
    #[test]
    fn guide() {
        let blocks: Vec<&str> = GUIDE.split("```").skip(1).step_by(2).collect();
        let whole = |start: &str| *blocks.iter().find(|b| b.trim_start().starts_with(start)).unwrap();
        let app = [whole("table User"), whole("route GET \"/login\"")].concat();
        assert_eq!(codes(app), Vec::<String>::new());

        let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0.replace("form { title: Text max 9, pin: Secret }", "");
        let table = GUIDE.split_once("| Not this | This |").unwrap().1.split_once("\n\n").unwrap().0;
        let mut rows = 0;
        for row in table.lines().filter(|l| l.starts_with("| `")) {
            let (bad, good) = row.trim_matches(['|', ' ']).split_once("` | `").unwrap();
            let problems = |code: &str| {
                let code = code.trim_matches('`');
                let text = match ["fn ", "import ", "//"].iter().any(|k| code.starts_with(k)) {
                    true => format!("{shared}\n{code}\n"),
                    false => format!("{shared}\nroute POST \"/t\" access signed_in(user) form {{ title: Text max 9, on: Bool }} {{ let notes = db.all(Note where .owner == user.id limit 5)\n{code}\nreturn redirect(\"/login\") }}\n"),
                };
                // The table does not show `uses` lines.
                codes(text).into_iter().filter(|c| !c.starts_with("OP202")).collect::<Vec<_>>()
            };
            assert!(!problems(bad).is_empty(), "the guide says this is refused: {bad}");
            assert_eq!(problems(good), Vec::<String>::new(), "the guide recommends this: {good}");
            rows += 1;
        }
        assert!(rows > 20);
    }

    #[test]
    fn large_numbers() {
        let float = |n: String| codes(format!("table Big {{ size: Float = {n}.5 }}\nfn f() -> Float {{ return {n}.5 }}"));
        assert_eq!(float("9".repeat(308)), Vec::<String>::new());
        assert_eq!(float("9".repeat(400)), ["OP001: This number is too large."; 2]);
    }

    /// What a program is told when there are more problems than anyone reads.
    #[test]
    fn many_problems() {
        let s = Source::new("é;\n".repeat(50_000), vec![("a".into(), 0)], ".".into());
        let all = analyze(&s).2;
        assert_eq!(all.len(), 100_000);
        let json = s.json(&all);
        assert!(json.matches("\"code\"").count() == SHOWN && json.ends_with("],\"not_shown\":99800}"));
        assert_eq!(s.place(all[99_999].span.0), (Path::new("a"), 50_000, 2));
    }

    #[test]
    fn fixes_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("oplang-fix-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let put = |n: &str, t: &str| fs::write(dir.join(n), t).unwrap();
        put("a.opl", "// é\nfn a() -> Bool { let x = true; return x && !x; }\n");
        put("b.opl", "fn b() -> Int { return 1 }");
        put("c.txt", ";fn c() -> Int { return 1 };");
        put(".a.opl.new", "left behind");
        fs::set_permissions(dir.join("a.opl"), fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("c.txt", dir.join("c.opl")).unwrap();
        let untouched = fs::metadata(dir.join("b.opl")).unwrap().ino();

        let s = load(&dir).unwrap();
        assert_eq!(s.fix(&analyze(&s).2), Ok(6));
        let s = load(&dir).unwrap();
        assert_eq!(s.text, "// é\nfn a() -> Bool { let x = true return x and not x }\n\nfn b() -> Int { return 1 }\nfn c() -> Int { return 1 }\n");
        assert_eq!(analyze(&s).2.len(), 0);
        assert_eq!(fs::metadata(dir.join("a.opl")).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::metadata(dir.join("b.opl")).unwrap().ino(), untouched);
        assert!(fs::symlink_metadata(dir.join("c.opl")).unwrap().is_symlink());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Braces that a block does not need, next to all kinds of neighbours.
    #[test]
    fn fixes_braces() {
        let dir = std::env::temp_dir().join(format!("oplang-braces-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let of = |nodes: &str| format!("fn f(all: [Int], on: Bool) -> Html {{ return <ul>{{if on {{ {nodes} }}}}</ul> }}\n");
        fs::write(dir.join("a.opl"), of("{for n in all { {n} {-n} <b>{n}</b> {if on { {n} }} {n} }}")).unwrap();
        for _ in 0..5 {
            let s = load(&dir).unwrap();
            s.fix(&analyze(&s).2).unwrap();
        }
        let s = load(&dir).unwrap();
        assert_eq!(s.text.trim(), of("for n in all { <>{n}</> <>{-n}</> <b>{n}</b> if on { n } n }").trim());
        assert_eq!(analyze(&s).2.len(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explains() {
        let text = "enum Color { Red, Green }
table Shop { name: Text min 1 max 20 unique lines: [Line] max 9 tags: [Text min 2 max 5] max 3 = [] }
type Line { sku: Text max 8 parts: [Part] note: Text? }
type Part { size: Int min 1 color: Color }
type Wish { sku: Text max 7 }
type Unused { x: Int }
route POST \"/w\" access public body { wish: Wish? } uses db.read { return json(db.count(Shop)) }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(explain::explain(&p, &s.text, &|at| s.line(at)), "DATA
  Shop
    name: Text, at least 1, at most 20, no duplicates
    lines: [Line], at most 9
    tags: [Text], at most 3, each at least 2, each at most 5
  Line (inside a column or a request)
    sku: Text, at most 8
    parts: [Part]
    note: Text?
  Part (inside a column or a request)
    size: Int, at least 1
    color: Color
  Wish (inside a column or a request)
    sku: Text, at most 7

PAGES AND ACTIONS
  POST /w
    who:   anyone
    does:  reads the database
    takes: wish (Wish?)

CROSSES ACCOUNTS (worth a human look)
  nothing
");
    }

    #[test]
    fn says_whose_fault_it_is() {
        assert!(our_fault("warning: x\n\nerror[E0425]: cannot find value `a` in this scope\n   --> src/main.rs:9:5\n    |\n\nerror: could not compile `app` (bin \"app\") due to 1 previous error\n"));
        assert!(!our_fault("error: failed to download `itoa v1.0.15`\n\nCaused by:\n  unable to get packages from source\n"));
        assert!(!our_fault("error: could not compile `app` (bin \"app\")\n\nCaused by:\n  process didn't exit successfully: `rustc src/main.rs` (signal: 9, SIGKILL: kill)\n"));
    }

    /// Broken input must produce messages, never a crash.
    #[test]
    fn damaged_source() {
        with_stack(damaged);
    }
    fn damaged() {
        let src = [include_str!("../../examples/notes/notes.opl"), include_str!("../../examples/notes/views.opl")].concat();
        let run = |text: String| _ = problems(text);
        let cuts: Vec<usize> = src.char_indices().map(|c| c.0).collect();
        for (i, w) in cuts.windows(2).enumerate().step_by(3) {
            run(src[..w[0]].to_string());
            run(format!("{}{}", &src[..w[0]], &src[w[1]..]));
            // Two, three and four bytes long, a space, and an escape.
            let extra = ["\u{e9}", "\u{6f22}", "\u{1d4b3}", "\u{a0}", "\\\u{e9}"][i / 3 % 5];
            run(format!("{}{extra}{}", &src[..w[0]], &src[w[0]..]));
        }
        run("fn f() -> Int { return ".to_string() + &"(".repeat(100_000));
        run("<".repeat(10_000));
        run(format!("fn f() -> Int {{ return 1{} }}", " + 1".repeat(100_000)));
        run(format!("fn f() -> Int {{ return a{} }}", ".b".repeat(100_000)));
        let deep = |open: &str, close: &str| format!("fn f(a: Bool) -> Int? {{ return {}1{} }}", open.repeat(40), close.repeat(40));
        run(deep("if a { none } else { ", " }"));
        run(deep("<p title={", "}/>"));
        run(format!("fn f() -> Int {{ {} }}", "if true { ".repeat(5_000)));
        run(format!("fn f() -> Html {{ return {} }}", "<p>".repeat(5_000)));
    }
}
