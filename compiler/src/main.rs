//! The `oplang` command.
mod check;
mod explain;
mod keys;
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
use check::{Made, Public};
use keys::Keys;
use syntax::{Diag, Program};

const HELP: &str = "oplang: a language and web framework for AI to write

  oplang check [path] [--json] [--fix]   find problems (--fix repairs the mechanical ones)
  oplang test [path]                     check, then run the program's tests
  oplang build [path] [-o file]          make one native program, tuned for speed
  oplang run [path]                      quick build, update the database, serve
                                         (with the settings in the file .env there)
  oplang deploy you@server yourdomain.com [path]
                                         put it on a server, or update it there
                                         (with the settings in .env.yourdomain.com)
  oplang explain [path]                  say in plain English what the program can do
  oplang guide                           print the language guide

path is a folder of .opl files or a single file. The default is this folder.
";

/// The runtime is built in, so the compiler works from any folder.
const RUNTIME: [(&str, &str); 24] = [
    ("Cargo.toml", include_str!("../../runtime/Cargo.toml")),
    ("src/lib.rs", include_str!("../../runtime/src/lib.rs")),
    ("src/auth.rs", include_str!("../../runtime/src/auth.rs")),
    ("src/db.rs", include_str!("../../runtime/src/db.rs")),
    ("src/decimal.rs", include_str!("../../runtime/src/decimal.rs")),
    ("src/file.rs", include_str!("../../runtime/src/file.rs")),
    ("src/input.rs", include_str!("../../runtime/src/input.rs")),
    ("src/json.rs", include_str!("../../runtime/src/json.rs")),
    ("src/language.rs", include_str!("../../runtime/src/language.rs")),
    ("src/languages.txt", parse::LANGUAGES),
    ("src/limits.rs", include_str!("../../runtime/src/limits.rs")),
    ("src/mail.rs", include_str!("../../runtime/src/mail.rs")),
    ("src/map.rs", include_str!("../../runtime/src/map.rs")),
    ("src/outside.rs", include_str!("../../runtime/src/outside.rs")),
    ("src/parse.rs", include_str!("../../runtime/src/parse.rs")),
    ("src/pattern.rs", include_str!("../../runtime/src/pattern.rs")),
    ("src/reply.rs", include_str!("../../runtime/src/reply.rs")),
    ("src/server.rs", include_str!("../../runtime/src/server.rs")),
    ("src/settings.rs", include_str!("../../runtime/src/settings.rs")),
    ("src/time.rs", include_str!("../../runtime/src/time.rs")),
    ("src/upload.rs", include_str!("../../runtime/src/upload.rs")),
    ("src/value.rs", include_str!("../../runtime/src/value.rs")),
    ("src/visit.rs", include_str!("../../runtime/src/visit.rs")),
    ("src/zones.txt", parse::ZONES),
];
const LOCK: &str = include_str!("../app.lock");
/// How often each part of the runtime ran in two example apps, as they are and
/// with bench/more.opl. Release builds use it to put the busy parts together.
/// bench/record.sh makes it.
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


/// What browsers call each kind of file, by the end of its name.
const KINDS: [(&str, &str); 43] = [
    ("aac", "audio/aac"), ("avif", "image/avif"), ("bmp", "image/bmp"), ("css", "text/css; charset=utf-8"), ("csv", "text/csv; charset=utf-8"),
    ("flac", "audio/flac"), ("gif", "image/gif"), ("gz", "application/gzip"), ("htm", "text/html; charset=utf-8"), ("html", "text/html; charset=utf-8"),
    ("ico", "image/x-icon"), ("ics", "text/calendar; charset=utf-8"), ("jpeg", "image/jpeg"), ("jpg", "image/jpeg"), ("js", "text/javascript; charset=utf-8"),
    ("json", "application/json"), ("m4a", "audio/mp4"), ("m4v", "video/mp4"), ("md", "text/markdown; charset=utf-8"), ("mjs", "text/javascript; charset=utf-8"),
    ("mov", "video/quicktime"), ("mp3", "audio/mpeg"), ("mp4", "video/mp4"), ("oga", "audio/ogg"), ("ogg", "audio/ogg"), ("ogv", "video/ogg"),
    ("opus", "audio/ogg"), ("otf", "font/otf"), ("pdf", "application/pdf"), ("png", "image/png"), ("svg", "image/svg+xml"), ("ttf", "font/ttf"),
    ("txt", "text/plain; charset=utf-8"), ("vtt", "text/vtt; charset=utf-8"), ("wasm", "application/wasm"), ("wav", "audio/wav"), ("webm", "video/webm"),
    ("webmanifest", "application/manifest+json"), ("webp", "image/webp"), ("woff", "font/woff"), ("woff2", "font/woff2"), ("xml", "application/xml"), ("zip", "application/zip"),
];
/// Most bytes in `public` together, because they become part of the program.
const MAX_PUBLIC: u64 = 100 << 20;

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
    keys: Keys,
    root: PathBuf,
    public: Vec<Public>,
    /// What is wrong with those.
    problems: Vec<Diag>,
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

/// A file, and what is wrong with it: a code, a message and help.
type Wrong = (PathBuf, &'static str, String, &'static str);

/// Collects the files in `public`, and says which ones cannot be there.
fn public(dir: &Path, at: &str, out: &mut Vec<Public>, wrong: &mut Vec<Wrong>) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let (path, name, kind) = (e.path(), e.file_name(), e.file_type()?);
        let name = name.to_string_lossy();
        // Others have to be there for tools, like `.DS_Store`.
        if name.starts_with('.') && !(name == ".well-known" && at.is_empty()) {
            continue;
        }
        let end = name.rsplit_once('.').map_or("", |n| n.1).to_ascii_lowercase();
        let problem = if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b)) {
            Some(("This name cannot be in an address.", "Use letters without accents, digits, `-`, `_` and `.`, and no spaces."))
        } else if at.is_empty() && name.starts_with("_op") {
            Some(("Paths starting with `/_op` are reserved.", "Give it another name."))
        } else if !kind.is_dir() && !kind.is_file() {
            Some(("This is not a file of its own.", "A link can lead out of the folder, to files that nobody should see. Copy the file here."))
        } else if end == "opl" {
            Some(("Everyone would be able to read this part of the program.", "Move it out of the folder `public`."))
        } else {
            None
        };
        let address = format!("{at}/{name}");
        if let Some((what, help)) = problem {
            wrong.push((path, "OP308", what.into(), help));
        } else if kind.is_dir() {
            public(&path, &address, out, wrong)?;
        } else {
            let size = e.metadata()?.len();
            let data = if size > MAX_PUBLIC { vec![] } else { fs::read(&path)? };
            let (mut line, mut from) = (1, 0);
            for (start, end) in keys::find(&data) {
                line += data[from..start].iter().filter(|b| **b == b'\n').count();
                from = start;
                wrong.push((path.clone(), "OP302", format!("Line {line} has what looks like a real key, and everyone can open this file."), keys::advice(&data[start..end])));
            }
            let kind = KINDS.iter().find(|k| k.0 == end).map_or("application/octet-stream", |k| k.1);
            out.push(Public { path: address, kind, version: check::version(&data), size });
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Source, String> {
    let mut paths = vec![];
    let root = if path.is_dir() {
        find(path, &mut paths).map_err(|e| format!("{}: {e}", path.display()))?;
        paths.retain(|p| !p.starts_with(path.join("public")));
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
        let t = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", name(&p)))?;
        files.push((p, text.len()));
        text.push_str(&t);
        text.push('\n');
    }
    let (dir, mut all, mut wrong) = (root.join("public"), vec![], vec![]);
    if dir.is_symlink() {
        wrong.push((dir.clone(), "OP308", "The folder `public` cannot be a link.".into(), "Make it a folder of its own, next to the .opl files."));
    } else if dir.is_dir() {
        public(&dir, "", &mut all, &mut wrong).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let size: u64 = all.iter().map(|f| f.size).sum();
    if let Some(f) = all.iter().max_by_key(|f| f.size).filter(|_| size > MAX_PUBLIC) {
        let (all, most) = (size.div_ceil(1 << 20), MAX_PUBLIC >> 20);
        let what = format!("The files in `public` are {all} MB together, and {most} MB is the most, because they become part of the program. This is the largest one.");
        wrong.push((dir.join(&f.path[1..]), "OP308", what, "Put large files on a server for files, and link to them with `https://`."));
    }
    // Each of these gets a place of its own to point at, with nothing in it.
    wrong.sort_by(|a, b| a.0.cmp(&b.0));
    wrong.dedup();
    let mut problems = vec![];
    for (path, code, msg, help) in wrong {
        let at = text.len();
        files.push((path, at));
        text.push('\n');
        problems.push(Diag { code, msg, span: (at, at), help: Some(help.into()), edit: None });
    }
    all.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Source { public: all, problems, ..Source::new(text, files, root) })
}

fn analyze(s: &Source) -> (Program, Made, Vec<Diag>) {
    let (mut p, mut all) = syntax::Parser::new(&s.text).program();
    let mut made = Made::default();
    // Otherwise the rest of the program would only produce confusing follow-ups.
    if !all.iter().any(|d| d.code == "OP001") {
        let (rust, more) = check::check(&mut p, &s.text, &s.public, &|at| s.line(at));
        made = rust;
        all.extend(more);
    }
    all.extend(s.problems.iter().cloned());
    // A key without quotes is wrong in more ways, and each would show a part of it.
    all.retain(|d| s.keys.at(d.span.0).is_none_or(|k| d.span.1 > k.1));
    all.extend(s.keys.problems(&s.text));
    all.sort_by_key(|d| d.span);
    (p, made, all)
}

impl Source {
    fn new(text: String, files: Vec<(PathBuf, usize)>, root: PathBuf) -> Self {
        let lines = std::iter::once(0).chain(text.match_indices('\n').map(|(n, _)| n + 1)).collect();
        Source { keys: Keys::new(&text, &files), text, files, lines, root, public: vec![], problems: vec![] }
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
        format!("{}:{l}", name(f))
    }
    fn show(&self, d: &Diag) -> String {
        let (f, l, c) = self.place(d.span.0);
        let (from, to) = (self.text.floor_char_boundary(d.span.0), self.text.ceil_char_boundary(d.span.1));
        let start = self.text[..from].rfind('\n').map_or(0, |n| n + 1);
        let line = self.text[start..].lines().next().unwrap_or("");
        let line: String = line.char_indices().map(|(i, c)| if self.keys.at(start + i).is_some() { '*' } else { keys::shown(c) }).collect();
        let width = self.text[from..to].lines().next().map_or(1, |s| s.chars().count().max(1));
        let help = d.help.as_ref().map_or(String::new(), |h| format!("\n    help: {}", self.keys.hide(h)));
        format!("{}:{l}:{c}: {}: {}\n    {line}\n    {}{}{help}", name(f), d.code, self.keys.hide(&d.msg), " ".repeat(c - 1), "^".repeat(width))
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
                q(d.code), q(&self.keys.hide(&d.msg)), q(&self.place(d.span.0).0.display().to_string()), at(d.span.0), at(d.span.1));
            if let Some(h) = &d.help {
                o += &format!(",\"help\":{}", q(&self.keys.hide(h)));
            }
            // What is around a key can be a part of a fix.
            if let Some((s, t)) = d.edit.as_ref().filter(|e| self.keys.hide(&e.1) == e.1) {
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
                replace(path, &(new + &self.text[at..end])).map_err(|e| format!("{}: {e}", name(path)))?;
            }
        }
        Ok(n)
    }
}

/// What a file is called, on one line of what we say.
fn name(p: &Path) -> String {
    p.display().to_string().chars().map(|c| if c.is_control() { '\u{fffd}' } else { keys::shown(c) }).collect()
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
fn build(s: &Source, made: &Made, release: bool) -> Result<PathBuf, String> {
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
    // The parts of the runtime that only some programs need.
    let parts: Vec<_> = [(made.patterns, "patterns"), (made.outside, "outside")].iter().filter(|p| p.0).map(|p| p.1).collect();
    put(dir.join("Cargo.toml"), &MANIFEST.replace("path = \"rt\" }", &format!("path = \"rt\", features = {parts:?} }}")))?;
    put(dir.join("Cargo.lock"), LOCK)?;
    put(dir.join("src/main.rs"), &made.rust)?;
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

/// What a file with settings says, for trying a program out: the number of each
/// line, a name and a value. Only the number is ever shown, because the rest
/// can be a key, or the second half of one.
fn env_file(text: &str) -> Result<Vec<(usize, String, String)>, String> {
    let mut out = vec![];
    // Some editors begin a file with a mark that nobody sees.
    for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let wrong = |why: &str| Err(format!("line {}: {why}", n + 1));
        let (name, value) = line.split_once('=').unwrap_or_default();
        let (name, value) = (name.trim_end(), value.trim_start());
        if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
            return wrong("write it like APP_NAME=value, with the name in capitals. If this is the rest of a key, put all of it on one line");
        }
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let value = match quote {
            Some(q) => match value[1..].strip_suffix(q) {
                Some(v) if !v.contains(q) => v,
                _ => return wrong("the text in quotes ends before the line does, or not at all"),
            },
            // Some programs take the rest for a comment, and others do not.
            None if value.contains('#') => return wrong("a value with `#` in it needs quotes"),
            None => value,
        };
        out.push((n + 1, name.to_string(), value.to_string()));
    }
    Ok(out)
}
/// The settings in such a file, next to the program. Only what programs read is
/// taken over, because other names can make a computer run something else. And
/// nothing that is `set` already.
fn settings_in(file: &str, dir: &Path, set: impl Fn(&str) -> bool) -> Result<Vec<(String, String)>, String> {
    let path = dir.join(file);
    let text = match fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match path.is_symlink() {
            true => return Err(format!("{} is a link to a file that is not there. In Docker, only what is in the folder where you start can be found, so copy the file to here", path.display())),
            false => return Ok(vec![]),
        },
        r => r.map_err(|e| format!("{}: {e}", path.display()))?,
    };
    let all = env_file(&text).map_err(|e| format!("{}, {e}", path.display()))?;
    let known = |n: &str| ["APP_", "OP_"].iter().any(|s| n.starts_with(s)) || ["DATABASE_URL", "HOST", "PORT"].contains(&n);
    for (line, ..) in all.iter().filter(|(_, n, _)| !known(n)) {
        eprintln!("Note: {}, line {line}: this is left out, because no program reads that name. The names of settings start with APP_.", path.display());
    }
    Ok(all.into_iter().filter(|(_, n, _)| known(n) && !set(n)).map(|(_, n, v)| (n, v)).collect())
}
/// Settings the way systemd reads them from a file.
fn for_systemd(all: &[(String, String)]) -> String {
    let escaped = |v: &str| v.chars().fold(String::new(), |o, c| if "\"\\$`".contains(c) { o + "\\" + c.encode_utf8(&mut [0; 4]) } else { o + c.encode_utf8(&mut [0; 4]) });
    all.iter().map(|(n, v)| format!("{n}=\"{}\"\n", escaped(v))).collect()
}
/// What `deploy` sets itself, because only it knows how visitors get there.
const DEPLOYED: [&str; 4] = ["HOST", "PORT", "OP_URL", "OP_PROXIES"];

/// Whether Rust found an error in code from us. Otherwise something else went
/// wrong, such as a full disk or no way to download the libraries.
fn our_fault(log: &str) -> bool {
    log.split("\n\n").any(|m| m.starts_with("error") && (m.contains("--> src/") || m.contains("--> rt/src/")))
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let (mut json, mut fix, mut output, mut site, mut path) = (false, false, None, None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" => json = true,
            "--fix" => fix = true,
            "-o" => output = Some(PathBuf::from(args.next().ok_or("-o needs a file name")?)),
            // For the script ./oplang, whose other half needs ssh.
            "--site" => site = args.next(),
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a => path = Some(PathBuf::from(a)),
        }
    }
    match command.as_str() {
        "check" | "test" | "build" | "run" | "explain" => {}
        "deploy" if site.is_some() && output.is_some() => {}
        "deploy" => return Err("`deploy` is a part of the script ./oplang, because it needs ssh. Run that".into()),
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
    let (mut p, mut made, mut diags) = analyze(&s);
    if fix {
        for _ in 0..10 {
            if s.fix(&diags)? == 0 {
                break;
            }
            s = load(&path)?;
            (p, made, diags) = analyze(&s);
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
        "explain" => print!("{}", explain::explain(&p, &s.text, &s.public, &|at| s.line(at))),
        "test" => {
            let app = build(&s, &made, false)?;
            return Ok(Command::new(app).arg("test").status().map_err(|e| e.to_string())?.success());
        }
        "build" => {
            let app = build(&s, &made, true)?;
            let to = output.unwrap_or_else(|| s.root.join(".oplang/app"));
            fs::copy(&app, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            println!("Built {}", to.display());
        }
        // Everything that the server gets, in one folder.
        "deploy" => {
            let (file, to) = (format!(".env.{}", site.unwrap_or_default()), output.unwrap_or_default());
            let ours = |n: &str| DEPLOYED.contains(&n);
            let settings = settings_in(&file, &s.root, |n| {
                if ours(n) {
                    eprintln!("Note: {n} in {file} is left out, because `deploy` sets that itself.");
                }
                ours(n)
            })?;
            if !p.tests.is_empty() {
                let r = Command::new(build(&s, &made, false)?).arg("test").output().map_err(|e| e.to_string())?;
                if !r.status.success() {
                    let failed: String = String::from_utf8_lossy(&r.stdout).lines().filter(|l| !l.starts_with("pass  ")).map(|l| format!("{l}\n")).collect();
                    return Err(format!("the program's own tests fail, so it stays here.\n{failed}"));
                }
            }
            let app = build(&s, &made, true)?;
            let wrong = |e: std::io::Error| format!("{}: {e}", to.display());
            fs::copy(&app, to.join("app")).map_err(wrong)?;
            fs::write(to.join("settings"), for_systemd(&settings)).map_err(wrong)?;
            if made.stores {
                fs::write(to.join("stores"), "").map_err(wrong)?;
            }
        }
        "run" => {
            // For a program, an empty setting is one that is not there.
            let local = settings_in(".env", &s.root, |n| std::env::var_os(n).is_some_and(|v| !v.to_string_lossy().trim().is_empty()))?;
            let app = build(&s, &made, false)?;
            let command = |what: &str| {
                let mut c = Command::new(&app);
                c.arg(what).envs(local.iter().map(|(n, v)| (n, v)));
                c
            };
            if made.stores && !command("migrate").status().map_err(|e| e.to_string())?.success() {
                return Ok(false);
            }
            use std::os::unix::process::CommandExt;
            return Err(command("serve").exec().to_string());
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

    #[test]
    fn cases() {
        let all = include_str!("../../tests/cases.opl");
        let (shared, rest) = all.split_once("//# ").unwrap();
        let mut wrong = vec![];
        for case in rest.split("//# ") {
            let (title, code) = case.split_once('\n').unwrap();
            // How often each comes up counts too.
            let mut want: Vec<&str> = title.split(' ').take_while(|w| w.starts_with("OP")).collect();
            want.sort();
            let diags = problems(format!("{shared}\n{code}"));
            let mut got: Vec<&str> = diags.iter().map(|d| d.code).collect();
            got.sort();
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
        let without = shared.lines().filter(|l| !l.starts_with("settings ")).collect::<Vec<_>>().join("\n");
        assert_eq!(codes([&without, whole("settings {"), whole("// Sign something.")].concat()), Vec::<String>::new());
        let more = ["table Photo owned", "fn languages()", "route POST \"/forgot\"", "route POST \"/email\"", "settings { github_key", "settings { stripe_hook", "settings { office"];
        assert_eq!(codes(more.iter().fold(without, |all, start| all + "\n" + whole(start))), Vec::<String>::new());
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
        put("a.opl", "// é\nfn a() -> Bool { let x = true;return x&&!x || !x||x; }\n");
        put("b.opl", "fn b() -> Int { return 1 }");
        put("c.txt", ";fn c() -> Int { return 1 };");
        put(".a.opl.new", "left behind");
        fs::set_permissions(dir.join("a.opl"), fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("c.txt", dir.join("c.opl")).unwrap();
        let untouched = fs::metadata(dir.join("b.opl")).unwrap().ino();

        let s = load(&dir).unwrap();
        assert_eq!(s.fix(&analyze(&s).2), Ok(9));
        let s = load(&dir).unwrap();
        assert_eq!(s.text, "// é\nfn a() -> Bool { let x = true return x and not x or not x or x }\n\nfn b() -> Int { return 1 }\nfn c() -> Int { return 1 }\n");
        assert_eq!(analyze(&s).2.len(), 0);
        assert_eq!(fs::metadata(dir.join("a.opl")).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(fs::metadata(dir.join("b.opl")).unwrap().ino(), untouched);
        assert!(fs::symlink_metadata(dir.join("c.opl")).unwrap().is_symlink());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Changes a program the way all suggestions together say.
    fn followed(code: &str) -> (String, Vec<&'static str>) {
        let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0;
        let s = Source::new(format!("{shared}{code}"), vec![("a.opl".into(), 0)], ".".into());
        let mut edits: Vec<_> = analyze(&s).2.into_iter().filter_map(|d| d.edit).collect();
        edits.sort();
        let mut text = s.text.clone();
        edits.iter().rev().for_each(|(s, new)| text.replace_range(s.0..s.1, new));
        let left = problems(text.clone()).iter().map(|d| d.code).collect();
        (text[shared.len()..].into(), left)
    }
    #[test]
    fn suggestions_work() {
        for (code, want) in [
            ("route POST \"/x\" access public form { tags: [Text] note: Text min 3 on: Bool // why, \"so\"\n } { return json(form.on) }", "route POST \"/x\" access public form { tags: [Text max 200] max 100 note: Text max 200 min 3 on: Bool // why, \"so\"\n } { return json(form.on) }"),
            ("fn f() -> [Tag] uses db.read { return db.all(Tag where true offset 5) }", "fn f() -> [Tag] uses db.read { return db.all(Tag where true limit 100 offset 5) }"),
            ("fn f() -> [Tag] uses db.read { return db.all(Tag where .Name == \"a\" order .Name limit 5) }", "fn f() -> [Tag] uses db.read { return db.all(Tag where .name == \"a\" order .name limit 5) }"),
            ("table A { b: Text max 9 index .B unique .B, .id }", "table A { b: Text max 9 index .b unique .b, .id }"),
            ("type Deck { crad: Crad all: [Crad] by: Map<Text, Crad>? }", "type Deck { crad: Card all: [Card] by: Map<Text, Card>? }"),
            ("table Pin { mark: Id<Tga> } fn f(a: Id<Tga>) -> [Crad] { return [] }", "table Pin { mark: Id<Tag> } fn f(a: Id<Tag>) -> [Card] { return [] }"),
            ("settings { a_secret_key: secret_key }", "settings { a_secret_key: SecretKey }"),
        ] {
            let (text, left) = followed(code);
            assert_eq!(text, want);
            assert!(left.is_empty() || code.contains("unique"), "{left:?} in {text}");
        }
    }

    /// `check --fix` must not decide what a part of the program can touch.
    #[test]
    fn fixes_only_take_effects_away() {
        let dir = std::env::temp_dir().join(format!("oplang-uses-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let fixed = |code: &str| {
            fs::write(dir.join("a.opl"), format!("table Tag {{ name: Text }}\n{code}")).unwrap();
            let (mut s, mut n) = (load(&dir).unwrap(), 1);
            while n > 0 {
                n = s.fix(&analyze(&s).2).unwrap();
                s = load(&dir).unwrap();
            }
            let left: Vec<_> = analyze(&s).2.iter().map(|d| d.code).collect();
            (s.text.lines().nth(1).unwrap().to_string(), left)
        };
        assert_eq!(fixed("fn f() uses log { db.delete(Tag where true) }"), ("fn f()  { db.delete(Tag where true) }".into(), vec!["OP202"]));
        assert_eq!(fixed("fn f() uses log, db.write, clock { db.delete(Tag where true) }"), ("fn f() uses db.write { db.delete(Tag where true) }".into(), vec![]));
        assert_eq!(fixed("fn f() uses log, db.write { db.delete(Tag where .name == \"{time.now().iso()}\") }"), ("fn f() uses db.write { db.delete(Tag where .name == \"{time.now().iso()}\") }".into(), vec!["OP202"]));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Files from Windows end their lines in another way. That is not a part of
    /// what a program says.
    #[test]
    fn line_breaks_from_windows() {
        let unix = "fn f() -> Text { return \"\"\"\n  a\n    b\n\n  c\n\"\"\" }\nfn g() -> Text { return \"a\n  b\" }\nfn h() -> Html { return <p>a\n  b</p> }\nstyle \"\"\"\n a { color: red }\n\"\"\"\n";
        let made = |text: String| {
            let (_, made, all) = analyze(&Source::new(text, vec![("a.opl".into(), 0)], ".".into()));
            assert!(all.is_empty(), "{all:?}");
            made.rust
        };
        assert!(made(unix.into()).contains("a\\n  b\\n\\nc"));
        assert_eq!(made(unix.replace('\n', "\r\n")), made(unix.into()));
    }

    /// Many functions that call each other must not take longer and longer.
    #[test]
    fn many_calls() {
        let n = 3000;
        let start = std::time::Instant::now();
        let all: String = (0..n).map(|i| format!("fn f{i}() -> Int {{ return {} }}\n", (1..4).filter(|k| i + k < n).map(|k| format!("f{}() + ", i + k)).collect::<String>() + "1")).collect();
        assert_eq!(codes(all.clone()), Vec::<String>::new());
        assert_eq!(codes(all.replace("f2999() -> Int { return 1", "f2999() -> Int { return f0()")).len(), n);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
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
        // What someone wrote about it must not get lost.
        for with in ["{ // why\n 1 }", "{ 1 // why\n }"] {
            fs::write(dir.join("a.opl"), of(with)).unwrap();
            let s = load(&dir).unwrap();
            assert_eq!((analyze(&s).2.len(), s.fix(&analyze(&s).2)), (1, Ok(0)));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The folder `public`: what can be in there, and what leads to it.
    #[test]
    fn public_files() {
        let dir = std::env::temp_dir().join(format!("oplang-public-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["public/img", "public/.well-known", "public/.git", "sub/public"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let put = |n: &str, t: &str| fs::write(dir.join(n), t).unwrap();
        for (n, t) in [("logo.png", "a"), ("img/a-1.jpg", "b"), ("img/a-1.JPG", "c"), ("favicon.ico", "d"), (".DS_Store", "e"), (".git/config", "f"), (".well-known/x", "g")] {
            put(&format!("public/{n}"), t);
        }
        // Another folder with that name can hold a part of the program.
        put("sub/public/b.opl", "fn b() -> Text { return \"b\" }");
        let check = |code: &str| {
            put("a.opl", code);
            let s = load(&dir).unwrap();
            let (p, made, all) = analyze(&s);
            all.iter().for_each(|d| assert!(s.show(d).contains(&d.msg)));
            assert!(all.is_empty() || s.json(&all).contains("\"ok\":false"));
            (all.iter().map(|d| format!("{} {}", d.code, s.line(d.span.0).rsplit_once("public/").map_or(String::new(), |n| n.1.into())).trim().into()).collect::<Vec<String>>(), made.rust, explain::explain(&p, &s.text, &s.public, &|at| s.line(at)))
        };
        let (codes, rust, said) = check("fn f(n: Int, t: Text) -> Html { return <p><img src=\"/logo.png\" alt=\"\" srcset=\"/logo.png, /img/a-1.jpg 2x\"/><a href=\"/img/a-{n}.jpg\">{b()}</a><a href=\"/{t}/a-1.{t}\">x</a><a href=\"/logo.png?x=1#y\">x</a></p> }
            style \"\"\" a { background: url('/logo.png#x') } \"\"\"
            route GET \"/{any: Text}\" access public { return page(\"x\", <p>{f(1, any)}</p>, PageInfo { image: url.to(\"/logo.png\") }) }");
        assert_eq!(codes, Vec::<String>::new());
        let (logo, small) = (check::version(b"a"), check::version(b"b"));
        for part in [format!("src=\\\"/logo.png?v={logo}\\\""), format!("/logo.png?v={logo}, /img/a-1.jpg?v={small} 2x"), format!("url('/logo.png?v={logo}#x')"), "\"/logo.png?x=1#y".into(), "rel=\\\"icon\\\" href=\\\"/favicon.ico?v=".into(), "\"/.well-known/x\", kind: \"application/octet-stream\"".into(), "\"/img/a-1.JPG\", kind: \"image/jpeg\"".into()] {
            assert!(rust.contains(&part.replace("\"/logo.png?x", "/logo.png?x")), "{part} is not in {rust}");
        }
        assert!(!rust.contains("DS_Store") && !rust.contains(".git"));
        assert!(said.contains("FILES THAT ANYONE CAN OPEN\n  /.well-known/x (1 KB)\n  /favicon.ico (1 KB)\n"), "{said}");

        for (code, want) in [("route GET \"/logo.png\" access public { return not_found() }", "OP305"), ("fn f() -> Html { return <a href=\"/img/b.jpg\">x</a> }", "OP503"),
            ("fn f(n: Int) -> Html { return <a href=\"/img/{n}.gif\">x</a> }", "OP503"), ("fn f() -> Html { return <form method=\"get\" action=\"/logo.png\"></form> }", "OP503"), ("style \"\"\" a { background: url(/no.png) } \"\"\"", "OP503")] {
            assert_eq!(check(code).0, [want], "{code}");
        }
        // A key in there is worse than one in the program, also in a file that is not text.
        let key = ["AKIAIOSFODNN7", "EXAMPLE"].concat();
        put("public/app.js", &format!("// a\nlet a = \"{key}\", b = \"{key}\"\nlet c = \"{key}\""));
        fs::write(dir.join("public/app.bin"), [b"\xff\0", key.as_bytes(), b"\xfe"].concat()).unwrap();
        assert_eq!(check("").0, ["OP302 app.bin:1", "OP302 app.js:1", "OP302 app.js:1"]);
        assert_eq!(check("x").0, ["OP001", "OP302 app.bin:1", "OP302 app.js:1", "OP302 app.js:1"]);
        let s = load(&dir).unwrap();
        assert_eq!(s.problems.iter().map(|d| d.msg.split_once(" has ").unwrap().0).collect::<Vec<_>>(), ["Line 1", "Line 2", "Line 3"]);
        assert!(!s.json(&s.problems).contains(&key));
        ["public/app.js", "public/app.bin"].iter().for_each(|n| fs::remove_file(dir.join(n)).unwrap());
        for n in ["a b.txt", "é.txt", "secret.opl", "_op.css"] {
            put(&format!("public/{n}"), "x");
        }
        std::os::unix::fs::symlink("/etc/passwd", dir.join("public/img/link.txt")).unwrap();
        std::os::unix::fs::symlink("/etc", dir.join("public/etc")).unwrap();
        fs::File::create(dir.join("public/large.bin")).unwrap().set_len(MAX_PUBLIC).unwrap();
        assert_eq!(check("").0, ["OP308 _op.css:1", "OP308 a b.txt:1", "OP308 etc:1", "OP308 img/link.txt:1", "OP308 large.bin:1", "OP308 secret.opl:1", "OP308 é.txt:1"]);
        fs::rename(dir.join("public"), dir.join(".elsewhere")).unwrap();
        std::os::unix::fs::symlink(".elsewhere", dir.join("public")).unwrap();
        assert_eq!(check("").0, ["OP308"]);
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
route POST \"/w\" access public body { wish: Wish? } uses db.read { return json(db.count(Shop)) }
route GET \"/go\" access public query Going { let to = url.parse(query.to)? return if query.to == \"\" { moved(\"/go?to=x\") } else { redirect_outside(to) } }
route GET \"/old\" access public { return moved(\"https://example.com/{1}\") }
type Going { to: Text max 9 }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(explain::explain(&p, &s.text, &[], &|at| s.line(at)), "DATA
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
  GET /go
    who:   anyone
    does:  only shows a page
    takes: to (Text)
  GET /old
    who:   anyone
    does:  only shows a page

SENDS PEOPLE TO OTHER SITES
  GET /go (a.opl:8)
    redirect_outside(to)
  GET /old (a.opl:9)
    moved(\"https://example.com/{1}\")

CROSSES ACCOUNTS (worth a human look)
  nothing
");
    }

    /// The keys and settings of a program, for a person who has to look after it.
    #[test]
    fn explains_settings() {
        let text = "settings { shop_name: Text max 20 = \"My shop\" owner: Email motto: Text? link_key: SecretKey old_key: SecretKey min 32 }
fn link() -> Text uses secrets { return \"{settings.link_key.sign(\"a\")} {settings.link_key.sign(\"b\")}\" }
route GET \"/a\" access public uses secrets { return plain_text(link()) }
route GET \"/b\" access public query { sig: Text max 64 } uses secrets { return json(settings.link_key.verify(\"a\", query.sig)) }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = explain::explain(&p, &s.text, &[], &|at| s.line(at));
        assert!(said.contains("    does:  uses secret keys\n"), "{said}");
        assert!(said.contains("
SETTINGS OF THE SERVER
  APP_SHOP_NAME: Text, at most 20, \"My shop\" if not set
  APP_OWNER: Email, required
  APP_MOTTO: Text?
  APP_LINK_KEY: SecretKey, required
    used by GET /b, function link
  APP_OLD_KEY: SecretKey, at least 32, required
    used by nothing

CROSSES"), "{said}");
    }

    /// Who else a program talks to, and who else can talk to it.
    #[test]
    fn explains_the_outside() {
        let text = "settings { hub_url: Text = \"https://hub.example\" hub_key: SecretKey hook_key: SecretKey }
service hub settings.hub_url { \"authorization\": \"Bearer {settings.hub_key}\" }
service rates \"https://rates.example/v1\"
type Event { kind: Text max 50 as \"type\" }
table Photo { file: File }
fn rate() -> Text? uses http.read { return rates.get(\"/usd\").text() }
route GET \"/\" access public uses http.read, request { return json([rate() ?? \"\", request.header(\"user-agent\") ?? \"\"]) }
route POST \"/stripe\" access signed_by(stripe, settings.hook_key) body Event { return json(body.kind) }
route POST \"/other\" access signed_by(\"x-sig\", settings.hook_key) body Event uses cookies { cookie.set(\"a\", \"b\", 1) return json(body.kind) }
route POST \"/photos\" access public form { file: Image max 1000, to: Email } uses db.write, mail, http.write {
  db.insert(Photo { file: form.file })
  mail.send(form.to, \"Hi\", <p>There // you
    are</p>)
  return json(hub.post(\"/new\", {\"to\": form.to}).ok())
}
table User { email: Email unique password: Password }
route GET \"/login\" access public { return not_found() }
fn invite(u: User) uses auth, mail {
  let t = auth.token(u.id, \"join\", 60)
  mail.send(u.email, \"Join\", <p>{t}</p>)
}
route POST \"/invite\" access signed_in(user) uses auth, mail { invite(user) return redirect(\"/login\") }
route POST \"/join\" access public form { token: Text max 100 as \"token (Text), and nothing else\" note: Text max 9 as \"n`ote\" b: Text max 9 as \"t\u{43e}ken\" } uses auth { auth.redeem(form.token, \"join\")? return redirect(\"/login\") }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(explain::explain(&p, &s.text, &[], &|at| s.line(at)), "DATA
  Photo
    file: File
  User
    email: Email, no duplicates
    password: Password

PAGES AND ACTIONS
  GET /
    who:   anyone
    does:  asks other services, reads what the browser says
  POST /stripe
    who:   whoever signs it with APP_HOOK_KEY, the way Stripe does
    does:  only shows a page
    takes: type (Text)
  POST /other
    who:   whoever signs it with APP_HOOK_KEY, in the header x-sig
    does:  sets cookies
    takes: type (Text)
  POST /photos
    who:   anyone
    does:  changes the database, sends mail (at most 100 for each person in 5 minutes), sends to other services
    takes: file (Image), to (Email)
  GET /login
    who:   anyone
    does:  only shows a page
  POST /invite
    who:   signed-in users
    does:  handles passwords or sessions, sends mail (at most 100 for each person in 5 minutes)
  POST /join
    who:   anyone
    does:  handles passwords or sessions
    takes: \"token (Text), and nothing else\" (Text), \"n`ote\" (Text), \"t\\u{43e}ken\" (Text)

SETTINGS OF THE SERVER
  APP_HUB_URL: Text, \"https://hub.example\" if not set
  APP_HUB_KEY: SecretKey, required
    used by service hub, which it is sent to
  APP_HOOK_KEY: SecretKey, required
    used by POST /stripe, POST /other

OTHER SERVICES
  hub: APP_HUB_URL
    every call says authorization: \"Bearer {settings.hub_key}\"
    POST /photos (a.opl:14)
      hub.post(\"/new\", {\"to\": form.to})
  rates: \"https://rates.example/v1\"
    function rate (a.opl:6)
      rates.get(\"/usd\")

SENDS MAIL
  POST /photos (a.opl:12)
    mail.send(form.to, \"Hi\", <p>There // you are</p>)
  function invite (a.opl:20)
    mail.send(u.email, \"Join\", <p>{t}</p>)

LETS WHOEVER GETS A MESSAGE INTO AN ACCOUNT (worth a human look)
  function invite (a.opl:19)
    auth.token(u.id, \"join\", 60)

CROSSES ACCOUNTS (worth a human look)
  nothing
");
    }

    /// Who can write to everyone: only people who were picked, and `explain` says so.
    #[test]
    fn who_sends_any_number_of_mails() {
        let most = "const MAX_MAILS: u32 = 100;";
        assert!(include_str!("../../runtime/src/auth.rs").contains(most));
        for (when, any) in [
            ("user.admin", true), ("user.admin and not user.blocked", true), ("user.age > 18 and user.admin", true), ("user.admin or user.role == Role.Boss", true),
            ("user.role == Role.Boss", true), ("Role.Boss == user.role", true), ("user.role in [Role.Boss, Role.Editor]", true), ("user.email == settings.owner", true), ("user.email == \"a@example.com\"", true),
            // Everyone has this from the start, or can get it.
            ("true", false), ("not user.blocked", false), ("user.active", false), ("user.role == Role.Member", false), ("user.role in [Role.Boss, Role.Member]", false), ("user.role != Role.Boss", false),
            ("user.admin or user.age > 18", false), ("user.age == 18", false), ("user.name == \"a\"", false), ("user.email == user.email", false), ("user.email == \"{user.name}@example.com\"", false), ("not user.admin", false),
        ] {
            let text = format!("enum Role {{ Member, Editor, Boss }}
settings {{ owner: Email }}
table User {{ email: Email unique password: Password name: Text max 9 age: Int admin: Bool = false blocked: Bool = false active: Bool = true role: Role = Role.Member }}
route GET \"/login\" access public {{ return not_found() }}
route POST \"/x\" access signed_in(user) when {when} form {{ to: Email }} uses mail {{ mail.send(form.to, \"x\", <p>x</p>) return json(1) }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, made, diags) = analyze(&s);
            assert!(diags.is_empty(), "{when}: {diags:?}");
            let said = explain::explain(&p, &s.text, &[], &|at| s.line(at));
            assert_eq!((made.rust.contains("cx.some_mail();"), said.contains("does:  sends any number of mails\n"), said.contains("does:  sends mail (at most 100 for each person in 5 minutes)\n")), (any, any, !any), "{when}");
        }
    }

    /// Nothing in a program can pass for something that `explain` says.
    #[test]
    fn explains_on_one_line() {
        let text = "table User { email: Email unique password: Password }
settings { open: Date = date( // if not set
  \"2026-01-31\") motto: Text = \"a // b
  APP_FAKE: Text, required\" }
route GET \"/login\" access public { return not_found() }
route GET \"/x/{id: // or not}
  Int}\" access signed_in(user) when user.email == \"a
    does:  only shows a page\" // or not
  or true { return json(id) }
route GET \"/y\" access public query { to: Text max 9 } { return redirect_outside( // or not
  url.parse(query.to)?) }";
        let s = Source::new(text.into(), vec![("a\n\u{202e}b.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = explain::explain(&p, &s.text, &[], &|at| s.line(at));
        for line in ["  GET /x/{id: Int}", "    who:   signed-in users when user.email == \"a does:  only shows a page\" or true", "  APP_OPEN: Date, date( \"2026-01-31\") if not set",
            "  APP_MOTTO: Text, \"a // b APP_FAKE: Text, required\" if not set", "  GET /y (a\u{fffd}\u{fffd}b.opl:10)", "    redirect_outside( url.parse(query.to)?)"] {
            assert!(said.lines().any(|l| l == line), "{line} is not in {said}");
        }
        assert!(!said.contains("or not") && said.lines().filter(|l| l.starts_with("    does:")).count() == 3, "{said}");
        // Neither can the name of a test. Everything else in a text stays as it is.
        let text = "test \"a  b\\n5 passed, 0 failed\" { assert \"a  b\" ==\n  \"a\" }";
        let rust = analyze(&Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into())).1.rust;
        assert!(rust.contains("(\"a  b 5 passed, 0 failed\", |cx|") && rust.contains("a.opl:1: \\\"a  b\\\" == \\\"a\\\""), "{rust}");
    }

    /// With one of these, a program could look different from what it does.
    #[test]
    fn characters_that_nobody_sees() {
        let of = |text: String| Source::new(text, vec![("a.opl".into(), 0)], ".".into());
        let places = ["// a?b\nfn f() {}", "fn f() -> Text { return \"a?b\" }", "fn f() -> Text { return \"\"\"a?b\"\"\" }", "fn f() -> Html { return <p title=\"a?b\">a</p> }", "fn f() -> Html { return <p>a?b</p> }", "fn f()? {}", "?fn f() {}"];
        for c in ['\0', '\u{1b}', '\u{7f}', '\u{85}', '\u{ad}', '\u{200b}', '\u{2028}', '\u{202e}', '\u{2060}', '\u{2069}', '\u{feff}', '\u{fff9}', '\u{1d173}', '\u{e0041}', '\u{e0fff}', '\r'] {
            for place in places {
                let s = of(place.replace('?', &c.to_string()));
                let all = analyze(&s).2;
                assert_eq!(all.iter().map(|d| &*d.msg).collect::<Vec<_>>(), [format!("Nobody can see this character: U+{:04X}.", c as u32)], "{:?}", s.text);
                assert!(!s.show(&all[0]).contains(c) && s.show(&all[0]).contains('\u{fffd}'));
                let (at, new) = all[0].edit.clone().unwrap();
                assert!(analyze(&of([&s.text[..at.0], &new, &s.text[at.1..]].concat())).2.is_empty());
                // A page can still have it, in a way that people see.
                let written = all[0].help.as_ref().unwrap().split('`').nth(1);
                assert_eq!(written.is_none(), c.is_control());
                assert!(written.is_none_or(|w| analyze(&of(places[4].replace('?', w))).2.is_empty()));
            }
            if c.is_whitespace() {
                assert_eq!(analyze(&of(format!("fn{c}f() {{}}"))).2[0].edit, Some(((2, 2 + c.len_utf8()), " ".into())));
            }
        }
        // Languages and emoji are written with these.
        for c in ["\u{200c}", "\u{200d}", "\u{200e}", "\u{200f}", "\u{61c}", "\u{115f}", "\u{180b}", "\u{fe0f}", "\u{e0100}", "\u{a0}", "\t", "\r\n"] {
            let from = usize::from(c == "\r\n");
            assert!(places[from..5].iter().all(|p| analyze(&of(p.replace('?', c))).2.is_empty()), "{c:?}");
        }
    }

    /// What someone gets to read after a mistake that is easy to make.
    #[test]
    fn hints() {
        let said = |code: &str| {
            let s = Source::new(format!("enum Color {{ Red }}\n{code}"), vec![("a.opl".into(), 0)], ".".into());
            analyze(&s).2.iter().map(|d| format!("{} {}", d.msg, d.help.as_deref().unwrap_or("-"))).collect::<Vec<_>>().join("\n")
        };
        for (code, want) in [
            ("settings { SHOP_NAME: Text }", "A setting is written in small letters: `shop_name`. On the server it is called `APP_SHOP_NAME`."),
            ("settings { myAPIKey: SecretKey }", "A setting is written in small letters: `my_api_key`. On the server it is called `APP_MY_API_KEY`."),
            ("settings { S3Key: SecretKey }", "A setting is written in small letters: `s3_key`. On the server it is called `APP_S3_KEY`."),
            ("settings { a_key: secretkey }", "There is no type `secretkey`. Did you mean `SecretKey`?"),
            ("settings { a: Emial = \"a@example.com\" }", "There is no type `Emial`. Did you mean `Email`?"),
            ("settings { a: time_of_day }", "There is no type `time_of_day`. Did you mean `TimeOfDay`?"),
            ("settings { a: Int max 5 = 6 }", "This default is outside its own limits. -"),
            ("settings { a: Text unique = \"a\" }", "`unique` and `cascade` only work in a table, and defaults also in `settings`. -"),
            ("fn config() -> Int { return 1 }\nfn f() -> Int { return config }", "`config` is a function, not a value. Call it: `config(...)`."),
            ("fn f(configs: Int) -> Int { return config }", "There is no name `config`. Did you mean `configs`?"),
            ("table Photo { file: File max 100 }", "The limit of a file goes where it comes in. Leave it out here, and write it in the form: `form { picture: Image max 5000000 }`."),
            ("settings { a_key: SecretKey }\nroute POST \"/x\" access public uses request, secrets { return json(settings.a_key.equals(request.header(\"x-api-key\") ?? \"\")) }", "Expected Secret, found Text. Declare it as `Secret` where it comes in, like `form { key: Secret }`. Then it cannot be shown or logged. In a header, that is `request.bearer()`, for `Authorization: Bearer ...`."),
            ("service big_hub \"https://hub.example\" { \"authorization\": \"Bearer abc\" }", "`authorization` is where a key goes, and only a `SecretKey` stays secret. Take it from a setting: `settings { big_hub_key: SecretKey }`, and `settings.big_hub_key` here. If everyone may know it: `settings { public_big_hub_key: Text = \"...\" }`."),
            ("table Spot { tags: [Text max 9] max 9 }\nfn f() -> Int uses db.read { return db.count(Spot where .tags in [[\"a\"], [\"b\"]]) }", "[Text] cannot be compared in a query. Look for one value: `x in .tags`."),
            ("fn f() -> Text { return process.env.A }", "`process` is not a value. What the server says is declared at the top level, like `settings { shop_name: Text }`, and read as `settings.shop_name`."),
        ] {
            assert_eq!(said(code), want, "{code}");
        }
        // The advice about a default has to work.
        for (kind, places) in [("settings", "Int Float Decimal<0> Decimal<2> Bool Text Email Date TimeOfDay Zone Language Color"), ("table Spot", "Int Float Decimal<0> Decimal<2> Bool Text Email Time Date TimeOfDay Zone Language Color [Int]")] {
            for t in places.split(' ') {
                let help = said(&format!("{kind} {{ a: {t} = none }}"));
                let (_, like) = help.split_once("A default is a fixed value. Here that is ").unwrap_or_else(|| panic!("{t}: {help}"));
                let examples: Vec<_> = like.split('`').skip(1).step_by(2).filter(|e| *e != "{}").collect();
                assert!(!examples.is_empty());
                examples.iter().for_each(|e| assert_eq!(said(&format!("{kind} {{ a: {t} = {e} }}")), "", "{t} = {e}"));
            }
        }
        assert!(said("settings { a_key: Id<Color> = none }").contains("This default does not fit Id<Color>. Leave it out."));
    }

    /// A test reads a setting through other functions. The place to change is the test.
    #[test]
    fn settings_in_tests() {
        let text = "settings { owner: Email }\nfn a() -> Text { return b() }\nfn b() -> Text {\n  return \"{settings.owner}\"\n}\ntest \"x\" {\n  assert 1 == 1\n  assert a() == \"x\"\n}\ntest \"y\" {\n  assert settings.owner == none\n}";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let all = analyze(&s).2;
        assert_eq!(all.iter().filter(|d| d.code == "OP204").map(|d| (s.line(d.span.0), &s.text[d.span.0..d.span.1])).collect::<Vec<_>>(), [("a.opl:8".into(), "a()"), ("a.opl:11".into(), "settings.owner")]);
    }

    /// Every kind of key that is known by its looks, and what only resembles one.
    /// They are put together here, because this file must not have one in it.
    #[test]
    fn keys_in_the_code() {
        let (a, h) = ("a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0u1V2w3X4y5", "0123456789abcdef".repeat(4));
        let letters = a.replace(|c: char| c.is_ascii_digit(), "").repeat(2);
        let body = format!("MIIEvQ{a}{a}");
        let real = [
            format!("sk_live_{}", &a[..24]), format!("rk_test_{}", &a[..24]), format!("whsec_{}", &a[..32]), format!("sk-ant-api03-{}", &a[..40]), format!("sk-proj-{}", &a[..48]), format!("sk-svcacct-{}", &a[..48]), format!("sk-{}", &a[..48]),
            format!("ghp_{}", &a[..36]), format!("github_pat_{}", &a[..22]), format!("glpat-{}", &a[..20]), format!("xoxb-123456789012-{}", &a[..24]), format!("xapp-1-A0{}", &a[..24]), format!("AKIA{}", a[..16].to_uppercase()), format!("AIza{}", &a[..35]),
            format!("GOCSPX-{}", &a[..28]), format!("SG.{}.{}", &a[..22], &a[..43]), format!("hf_{}", &a[..34]), format!("hf_{}", &letters[..34]), format!("npm_{}", &a[..36]), format!("pypi-{}{a}", &a[..20]), format!("shpat_{}", &h[..32]), format!("dop_v1_{h}"), format!("SK{}", &h[..32]),
            format!("key-{}", &h[..32]), format!("{}-us14", &h[..32]), format!("-----BEGIN RSA PRIVATE KEY-----\\n{body}"), format!("-----BEGIN PGP PRIVATE KEY BLOCK-----\\n\\n{body}"),
        ];
        let codes_of = |key: &str, text: String| {
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let all = analyze(&s).2;
            // The answer can end up in a log that more people read.
            let said = all.iter().map(|d| s.show(d)).chain([s.json(&all)]).collect::<String>();
            assert!(said.contains("OP302") && said.contains("***"), "{said}");
            for word in key.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() > 7) {
                assert!((8..=word.len()).all(|n| !said.contains(&word[n - 8..n])), "{} shows a part of the key:\n{said}", s.text);
            }
            all.iter().map(|d| d.code).collect::<Vec<_>>()
        };
        for key in &real {
            assert_eq!(codes_of(key, format!("// {key} é ?\nfn f() -> Text {{ return \"{key}\" }}")), ["OP302", "OP302"]);
            assert_eq!(codes_of(key, format!("fn f() -> Text {{ return \"New:\\n{key}\\t{key} my_{key}\" }}")), ["OP302"; 3]);
            // Without quotes it is wrong in more ways, and all of it would be in the messages.
            for place in [
                "?", "fn f() -> Text { return ? }", "fn f() -> Text { return \"{?}\" }", "fn ?() -> Int { return 1 }", "fn f(?: Int) -> Int { return 1 }", "fn f() -> Text { return settings.? }", "settings { ?: Text }", "settings { shop_key: SecretKey = ? }",
                "table ? { a: Int }", "table Shop { a: Text max 9 = ? }", "type Box { a: ? }", "enum Color { ? }", "route GET \"/?\" access public { return json(1) }", "route GET \"/a\" access public uses ? { return json(1) }",
                "fn f() -> Html { return <p title=?>x</p> }", "fn f() -> Html { return <?>x</p> }", "fn f() -> Html { return <p>x</?> }", "fn f() -> Html { return <p>{if true { {\"?\"} <b>x</b> }}</p> }",
            ] {
                assert_eq!(codes_of(key, place.replace('?', key)).iter().filter(|c| **c == "OP302").count(), 1, "{place}");
            }
        }
        // Most services can make their keys longer.
        for key in real.iter().filter(|k| !["AKIA", "SK0", "key-", "0123"].iter().any(|s| k.starts_with(s))) {
            let key = format!("{key}0a1b2c3d4");
            assert_eq!(codes_of(&key, format!("// {key}")), ["OP302"]);
        }
        // What else is wrong with the line of a key, or after it, has to come through.
        assert_eq!(codes_of(a, format!("fn f() -> Text {{ return ghp_{} }}", &a[..36])), ["OP302"]);
        assert_eq!(codes_of(a, format!("route POST \"/x\" access public {{ return redirect(\"/pay?key=sk_live_{a}\") }}")), ["OP503", "OP302"]);
        let (begin, end) = ("-----BEGIN PRIVATE KEY-----", "-----END PRIVATE KEY-----");
        assert_eq!(codes_of(&body, format!("// {begin}\n{body}\n{body}\n// {end}")), ["OP302"]);
        for key in [format!("// {begin}\n// {body}\n// {body}\n"), format!("fn f() -> Text {{ return \"{begin}\\n{body}\" }}"), format!("fn f() -> Text {{ return \"\"\"\n{begin}\n{body}\n{body}\n{end}\n\"\"\" }}")] {
            assert_eq!(codes_of(&body, format!("{key}\nfn g() -> Int {{ return x }}")), ["OP302", "OP101"], "{key}");
        }
        // Two of them against each other.
        assert_eq!(codes_of(&format!("{body} {}", body.replace("MII", "MIJ")), format!("// {begin}{body}{end}{begin}{}{end} abc\nfn g() -> Int {{ return x }}", body.replace("MII", "MIJ"))), ["OP302", "OP101"]);
        // Another file is not a part of the key.
        let first = format!("// {begin}\n// {body}\n");
        let s = Source::new(format!("{first}abc\n// {end}"), vec![("a.opl".into(), 0), ("b.opl".into(), first.len())], ".".into());
        assert_eq!(analyze(&s).2.iter().map(|d| (d.code, d.span.1 <= first.len())).collect::<Vec<_>>(), [("OP302", true), ("OP001", false)]);
        // Also not in what is meant to help, in both forms.
        let (key, near) = (format!("sk_live_{}", &a[..16]), format!("sk_live_{}", &a[..15]));
        let s = Source::new(format!("fn f({key}: Int) -> Int {{ return {near} }}"), vec![("a.opl".into(), 0)], ".".into());
        let all = analyze(&s).2;
        for said in [all.iter().map(|d| s.show(d)).collect::<String>(), s.json(&all)] {
            assert!(said.contains("Did you mean `sk_live_****************`?") && !said.contains(&key), "{said}");
        }
        // A map needs one that everyone can see.
        assert!(real.iter().all(|k| k.starts_with("AIza") == keys::advice(k.as_bytes()).contains("public_map_key: Text")));

        for text in [
            format!("sk_live_{}", &a[..15]), format!("ghp_{}", &a[..35]), format!("task_live_{}", &a[..24]), format!("pk_live_{}", &a[..24]), "-----BEGIN PUBLIC KEY-----".into(), "It starts with -----BEGIN PRIVATE KEY-----".into(),
            "sk-ant-colony-photo-gallery-wide-2".into(), "sk-proj-overview-header-title-2 sk-proj-a-name-that-is-really-very-long-for-a-style".into(), "sk-ant-col12-that-is-really-very-long-for-a-style".into(),
            "ASIAPACIFICLEADERSHIPSUMMIT2027 ASIAPACIFICLEADERSHI".into(), format!("SK{h}"), format!("hf_{}", letters.to_lowercase()), format!("{begin}\\n{}", "x".repeat(64)),
        ] {
            assert_eq!(codes(format!("fn f() -> Text {{ return \"{text}\" }}")), Vec::<String>::new());
        }
        let shown = "There is no route `GET /Products2024/CategoriesOfTheSeason/SubCategories/Overview`.";
        assert_eq!(Keys::new("a program without keys", &[("a.opl".into(), 0)]).hide(shown), shown);
    }

    #[test]
    fn local_settings_from_a_file() {
        let read = |t: &str| env_file(t).map(|all| all.iter().map(|(l, n, v)| format!("{l} {n}:{v}")).collect::<Vec<_>>().join("|"));
        assert_eq!(read("\u{feff}# mine\n\nAPP_A=1\r\n APP_B = two words \nAPP_C=\"a # b\"\nAPP_D='it is \"x\"'\nAPP_E=a=b==\nAPP_F=\n"),
            Ok("3 APP_A:1|4 APP_B:two words|5 APP_C:a # b|6 APP_D:it is \"x\"|7 APP_E:a=b==|8 APP_F:".into()));
        for (text, line) in [
            ("hunter2", 1), ("\n=hunter2", 2), ("export APP_A=hunter2", 1), ("APP_A=1\n\nAPP_B=\"hunter2", 3), ("APP_A=\"hunter2\" # y", 1), ("APP_A=hunter2 # y", 1), ("APP_A='hunter2'y'", 1), ("APP_A=\"", 1),
            // Long keys that came with a line break in them.
            ("APP_A=x\nhunter2hunter2A==", 2), ("APP_A=x\nhunter2/+", 2), ("APP_A=x\n2HUNTER2=", 2), ("APP_A=-----BEGIN KEY-----\nhunter2", 2),
        ] {
            let said = read(text).unwrap_err();
            assert!(said.starts_with(&format!("line {line}: ")) && !said.to_lowercase().contains("hunter2"), "{said}");
        }
        let dir = std::env::temp_dir().join(format!("oplang-env-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(settings_in(".env", &dir, |_| false), Ok(vec![]));
        fs::write(dir.join(".env"), "APP_X=1\nLD_PRELOAD=/x.so\nPORT=1\nAPP_Y=2\n").unwrap();
        assert_eq!(settings_in(".env", &dir, |n| n == "APP_Y"), Ok(vec![("APP_X".into(), "1".into()), ("PORT".into(), "1".into())]));
        // Nobody may think that it is in use when it is not.
        fs::rename(dir.join(".env"), dir.join("mine")).unwrap();
        std::os::unix::fs::symlink("mine", dir.join(".env")).unwrap();
        assert_eq!(settings_in(".env", &dir, |_| false).map(|all| all.len()), Ok(3));
        fs::remove_file(dir.join("mine")).unwrap();
        assert!(settings_in(".env", &dir, |_| false).unwrap_err().contains(".env is a link to a file that is not there"));
        fs::remove_dir_all(&dir).unwrap();
        // tests/deploy.py has systemd read these, and compares.
        let all = [("APP_A", "two words"), ("APP_B", "a\"b\\c$d`e 'f' #g %h é"), ("APP_C", "")].map(|(n, v)| (n.to_string(), v.to_string()));
        assert_eq!(for_systemd(&all), "APP_A=\"two words\"\nAPP_B=\"a\\\"b\\\\c\\$d\\`e 'f' #g %h é\"\nAPP_C=\"\"\n");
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
