//! The `oplang` command.
mod check;
mod explain;
mod sql;
mod syntax;
mod walk;

use std::fs;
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
const RUNTIME: [(&str, &str); 6] = [
    ("Cargo.toml", include_str!("../../runtime/Cargo.toml")),
    ("src/lib.rs", include_str!("../../runtime/src/lib.rs")),
    ("src/auth.rs", include_str!("../../runtime/src/auth.rs")),
    ("src/db.rs", include_str!("../../runtime/src/db.rs")),
    ("src/server.rs", include_str!("../../runtime/src/server.rs")),
    ("src/value.rs", include_str!("../../runtime/src/value.rs")),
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

struct Source {
    text: String,
    /// (path, where it starts in `text`)
    files: Vec<(PathBuf, usize)>,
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
    let mut s = Source { text: String::new(), files: vec![], root };
    for p in paths {
        let t = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        s.files.push((p, s.text.len()));
        s.text.push_str(&t);
        s.text.push('\n');
    }
    Ok(s)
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
    /// (file, line, column), counting from 1.
    fn place(&self, at: usize) -> (&Path, usize, usize) {
        let i = self.files.iter().rposition(|f| f.1 <= at).unwrap_or(0);
        let before = &self.text[self.files[i].1..at.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        (&self.files[i].0, line, before.chars().rev().take_while(|c| *c != '\n').count() + 1)
    }
    fn line(&self, at: usize) -> String {
        let (f, l, _) = self.place(at);
        format!("{}:{l}", f.display())
    }
    fn show(&self, d: &Diag) {
        let (f, l, c) = self.place(d.span.0);
        eprintln!("{}:{l}:{c}: {}: {}", f.display(), d.code, d.msg);
        let start = self.text[..d.span.0].rfind('\n').map_or(0, |n| n + 1);
        let line = self.text[start..].lines().next().unwrap_or("");
        let width = self.text[d.span.0..d.span.1].lines().next().map_or(1, |s| s.chars().count().max(1));
        eprintln!("    {line}\n    {}{}", " ".repeat(c - 1), "^".repeat(width));
        if let Some(h) = &d.help {
            eprintln!("    help: {h}");
        }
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
        let items: Vec<_> = diags.iter().map(|d| {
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
        format!("{{\"ok\":{},\"problems\":[{}]}}", diags.is_empty(), items.join(","))
    }
    /// Applies mechanical fixes to the files. Returns how many.
    fn fix(&self, diags: &[Diag]) -> Result<usize, String> {
        let mut edits: Vec<_> = diags.iter().filter(|d| MECHANICAL.contains(&d.code)).filter_map(|d| d.edit.clone()).collect();
        edits.sort();
        edits.dedup();
        let mut text = self.text.clone();
        let (mut last, mut n) = (usize::MAX, 0);
        let mut files: Vec<String> = vec![];
        for (s, t) in edits.iter().rev() {
            if s.1 <= last {
                text.replace_range(s.0..s.1, t);
                last = s.0;
                n += 1;
            }
        }
        // Work out each file's new range from how much changed before it.
        let moved = |at: usize| {
            let mut limit = usize::MAX;
            let mut d = 0isize;
            for (s, t) in edits.iter().rev() {
                if s.1 <= limit {
                    limit = s.0;
                    if s.0 < at {
                        d += t.len() as isize - (s.1 - s.0) as isize;
                    }
                }
            }
            (at as isize + d) as usize
        };
        for i in 0..self.files.len() {
            let end = self.files.get(i + 1).map_or(self.text.len(), |f| f.1);
            files.push(text[moved(self.files[i].1)..moved(end) - 1].to_string());
        }
        for ((p, _), t) in self.files.iter().zip(files) {
            fs::write(p, t).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(n)
    }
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
        return Err(format!("the generated Rust did not build. This is a bug in oplang, not in your program.\n{log}"));
    }
    Ok(target.join(if release { "release/app" } else { "debug/app" }))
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
        diags.iter().for_each(|d| s.show(d));
    }
    if !diags.is_empty() {
        if !json {
            eprintln!("{} problem{}", diags.len(), if diags.len() == 1 { "" } else { "s" });
        }
        return Ok(false);
    }
    match command.as_str() {
        "check" if !json => println!("No problems."),
        "explain" => explain::explain(&p, &s.text, &|at| s.line(at)),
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
            let s = Source { text: format!("{shared}\n{code}"), files: vec![("case".into(), 0)], root: ".".into() };
            let diags = analyze(&s).2;
            let got: BTreeSet<&str> = diags.iter().map(|d| d.code).collect();
            if got != want {
                let all: Vec<_> = diags.iter().map(|d| format!("    {}: {}", d.code, d.msg)).collect();
                wrong.push(format!("{title}\n{}", all.join("\n")));
            }
        }
        assert!(wrong.is_empty(), "\n{} cases are wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    fn codes(text: String) -> Vec<String> {
        let s = Source { text, files: vec![("guide".into(), 0)], root: ".".into() };
        analyze(&s).2.iter().map(|d| format!("{}: {}", d.code, d.msg)).collect()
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

    /// Broken input must produce messages, never a crash.
    #[test]
    fn damaged_source() {
        with_stack(damaged);
    }
    fn damaged() {
        let src = [include_str!("../../examples/notes/notes.opl"), include_str!("../../examples/notes/views.opl")].concat();
        let run = |text: String| {
            let s = Source { text, files: vec![("x".into(), 0)], root: ".".into() };
            let d = analyze(&s).2;
            s.json(&d);
            d.iter().for_each(|d| assert!(d.span.0 <= d.span.1 && s.text.get(d.span.0..d.span.1).is_some(), "bad span in {d:?}"));
        };
        let cuts: Vec<usize> = src.char_indices().map(|c| c.0).collect();
        for w in cuts.windows(2).step_by(3) {
            run(src[..w[0]].to_string());
            run(format!("{}{}", &src[..w[0]], &src[w[1]..]));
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
