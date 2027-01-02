//! The `oplang` command.
#![forbid(unsafe_code)]
#[cfg(feature = "alone")]
mod alone;
mod check;
mod explain;
mod keys;
mod notices;
/// Shared with the runtime, so both read dates and numbers the same way.
#[path = "../../runtime/src/parse.rs"]
mod parse;
mod second;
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
use syntax::{Diag, Kept, Program};

const HELP: &str = "oplang: a language and web framework for AI to write

  oplang check [path] [--json] [--fix]   find problems (--fix repairs the mechanical ones)
  oplang test [path]                     check, then run the program's tests
  oplang build [path] [-o file]          make one native program, tuned for speed
  oplang run [path] [--programs]         quick build, update the database, serve, and
                                         again after every change
                                         (with the settings in the file .env there;
                                         --programs also starts the programs of this
                                         computer that it names)
  oplang tables [path]                   write down the tables of another program that are
                                         in its database, as OPlang (with the settings
                                         in the file .env there)
  oplang deploy you@server yourdomain.com [path]
                                         put it on a server, or update it there
                                         (with the settings in .env.yourdomain.com)
  oplang backup you@server yourdomain.com [file]
                                         save all that a site keeps on this computer
  oplang restore you@server yourdomain.com [file]
                                         put that back, or choose one of its daily
                                         backups
  oplang move you@server you@another yourdomain.com [path]
                                         take a site to another server
  oplang remove you@server yourdomain.com
                                         take a site off a server, with all it keeps
  oplang explain [path]                  say in plain English what the program can do
  oplang changes [path] [commit]         say what it can do now that it could not do in
                                         the last commit, and the other way around
  oplang notices [path] [-o file]        write down the licenses of all that is built into
                                         the program, for when you give it to others
  oplang demo [path] [--programs]        run it with a throwaway database of its own
  oplang stop [path]                     stop what run or demo has started there
  oplang guide                           print the language guide
  oplang practices                       print what compiles and can still be wrong
  oplang migrating                       print how to move an app here from another
                                         language or framework
  oplang version                         say which version this is

path is a folder of .opl files or a single file. The default is this folder.
";

/// The runtime is built in, so the compiler works from any folder.
const RUNTIME: [(&str, &str); 54] = [
    ("Cargo.toml", include_str!("../../runtime/Cargo.toml")),
    ("src/lib.rs", include_str!("../../runtime/src/lib.rs")),
    ("src/address.rs", include_str!("../../runtime/src/address.rs")),
    ("src/cage.js", include_str!("../../runtime/src/cage.js")),
    ("src/cage.rs", include_str!("../../runtime/src/cage.rs")),
    ("src/markup.rs", include_str!("../../runtime/src/markup.rs")),
    ("src/offline.rs", include_str!("../../runtime/src/offline.rs")),
    ("src/chart.js", include_str!("../../runtime/src/chart.js")),
    ("src/editor.js", include_str!("../../runtime/src/editor.js")),
    ("src/join.js", include_str!("../../runtime/src/join.js")),
    ("src/join.print", include_str!("../../runtime/src/join.print")),
    ("src/map.js", include_str!("../../runtime/src/map.js")),
    ("src/worker.js", include_str!("../../runtime/src/worker.js")),
    ("src/visits.rs", include_str!("../../runtime/src/visits.rs")),
    ("src/work.rs", include_str!("../../runtime/src/work.rs")),
    ("src/hold.rs", include_str!("../../runtime/src/hold.rs")),
    ("src/programs.rs", include_str!("../../runtime/src/programs.rs")),
    ("src/auth.rs", include_str!("../../runtime/src/auth.rs")),
    ("src/crash.rs", include_str!("../../runtime/src/crash.rs")),
    ("src/db.rs", include_str!("../../runtime/src/db.rs")),
    ("src/decimal.rs", include_str!("../../runtime/src/decimal.rs")),
    ("src/file.rs", include_str!("../../runtime/src/file.rs")),
    ("src/input.rs", include_str!("../../runtime/src/input.rs")),
    ("src/jobs.rs", include_str!("../../runtime/src/jobs.rs")),
    ("src/json.rs", include_str!("../../runtime/src/json.rs")),
    ("src/kept.rs", include_str!("../../runtime/src/kept.rs")),
    ("src/key.rs", include_str!("../../runtime/src/key.rs")),
    ("src/language.rs", include_str!("../../runtime/src/language.rs")),
    ("src/languages.txt", parse::LANGUAGES),
    ("src/limits.rs", include_str!("../../runtime/src/limits.rs")),
    ("src/live.js", include_str!("../../runtime/src/live.js")),
    ("src/live.rs", include_str!("../../runtime/src/live.rs")),
    ("src/mail.rs", include_str!("../../runtime/src/mail.rs")),
    ("src/map.rs", include_str!("../../runtime/src/map.rs")),
    ("src/mysql.rs", include_str!("../../runtime/src/mysql.rs")),
    ("src/outside.rs", include_str!("../../runtime/src/outside.rs")),
    ("src/parse.rs", include_str!("../../runtime/src/parse.rs")),
    ("src/password.rs", include_str!("../../runtime/src/password.rs")),
    ("src/pattern.rs", include_str!("../../runtime/src/pattern.rs")),
    ("src/rsa.rs", include_str!("../../runtime/src/rsa.rs")),
    ("src/reload.js", include_str!("../../runtime/src/reload.js")),
    ("src/reload.print", include_str!("../../runtime/src/reload.print")),
    ("src/reply.rs", include_str!("../../runtime/src/reply.rs")),
    ("src/schema.rs", include_str!("../../runtime/src/schema.rs")),
    ("src/server.rs", include_str!("../../runtime/src/server.rs")),
    ("src/settings.rs", include_str!("../../runtime/src/settings.rs")),
    ("src/steps.rs", include_str!("../../runtime/src/steps.rs")),
    ("src/tables.rs", include_str!("../../runtime/src/tables.rs")),
    ("src/time.rs", include_str!("../../runtime/src/time.rs")),
    ("src/tls.rs", include_str!("../../runtime/src/tls.rs")),
    ("src/upload.rs", include_str!("../../runtime/src/upload.rs")),
    ("src/value.rs", include_str!("../../runtime/src/value.rs")),
    ("src/visit.rs", include_str!("../../runtime/src/visit.rs")),
    ("src/zones.txt", parse::ZONES),
];
const LOCK: &str = include_str!("../app.lock");
/// How often each part of the runtime ran in two example apps, as they are and
/// with bench/more.opl. Release builds use it to put the busy parts together.
/// bench/record.sh makes it.
const RECORDING: &[u8] = if cfg!(feature = "alone") { &[] } else { include_bytes!("../app.profdata") };
/// The Rust version it is for, a hash of the code it was made from, and the kind of
/// computer it was made on.
const RECORDED: &str = include_str!("../app.profdata.txt");
const GUIDE: &str = include_str!("../../GUIDE.md");
/// The release sets this.
const VERSION: Option<&str> = option_env!("OPLANG_VERSION");
const PRACTICES: &str = include_str!("../../BEST_PRACTICES.md");
const MIGRATING: &str = include_str!("../../MIGRATING.md");
const MANIFEST: &str = r#"[package]
name = "app"
version = "0.1.0"
edition = "2021"
# Only what is named here is built, whatever else is in the folder.
build = false
autolib = false
autobins = false
autoexamples = false
autotests = false
autobenches = false

[[bin]]
name = "app"
path = "src/main.rs"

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
const MECHANICAL: [&str; 4] = ["OP002", "OP203", "OP301", "OP406"];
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
    // A link can lead out of the folder: to a file that `--fix` would change, or
    // one whose lines nobody should see in a message.
    let mut links = vec![];
    if path.is_dir() {
        let inside = fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (stay, leave) = paths.into_iter().partition(|p| !p.is_symlink() || fs::canonicalize(p).is_ok_and(|to| to.starts_with(&inside)));
        (paths, links) = (stay, leave);
    }
    if paths.is_empty() && links.is_empty() {
        return Err(format!("no .opl files in {}", path.display()));
    }
    let (mut text, mut files) = (String::new(), vec![]);
    let (dir, mut all, mut wrong) = (root.join("public"), vec![], vec![]);
    for p in paths {
        let t = match fs::read_to_string(&p) {
            // A problem like the others, which a program that reads them gets too.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                wrong.push((p, "OP001", "This file is not text in UTF-8.".into(), "Save it as UTF-8. Every .opl file is read that way."));
                continue;
            }
            r => r.map_err(|e| format!("{}: {e}", name(&p)))?,
        };
        files.push((p, text.len()));
        text.push_str(&t);
        text.push('\n');
    }
    for p in links {
        wrong.push((p, "OP001", "This is a link to a file outside the folder, or to nothing.".into(), "A program is the files in its folder. Copy the file here."));
    }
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
    let (mut p, mut all) = syntax::Parser::new(&s.text).files(s.files.iter().map(|f| f.1).collect()).program();
    let mut made = Made::default();
    // Otherwise the rest of the program would only produce confusing follow-ups.
    if !all.iter().chain(&s.problems).any(|d| d.code == "OP001") {
        let (rust, more) = check::check(&mut p, &s.text, &s.public, &|at| s.line(at), &|at| s.within(at));
        made = rust;
        p.seen = std::mem::take(&mut made.seen);
        p.answers = std::mem::take(&mut made.answers);
        p.given = std::mem::take(&mut made.given);
        all.extend(more);
    }
    // Nothing of ours may leave out for whom a query is, so another part looks once more.
    if all.is_empty() {
        for (span, why) in second::check(&made.rust, &p) {
            all.push(Diag { code: "OP999", msg: format!("This is a mistake in oplang, and not in your program: {why}"), span, help: Some("Please report it, with this part of the program. Until then, nothing is built, because this could show or change what belongs to someone else.".into()), edit: None });
        }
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
        let (path, line, start) = self.row(at);
        (path, line, self.text[start..at].chars().count() + 1)
    }
    /// The file, the line in it, and where that begins. The column takes longer in a long line.
    fn row(&self, at: usize) -> (&Path, usize, usize) {
        let (path, start) = &self.files[self.files.partition_point(|f| f.1 <= at).max(1) - 1];
        let line = self.lines.partition_point(|l| *l <= at);
        let above = self.lines.partition_point(|l| l < start);
        (path, line - above, self.lines[line - 1])
    }
    fn line(&self, at: usize) -> String {
        let (f, l, _) = self.row(at);
        format!("{}:{l}", name(f))
    }
    /// The same, from the folder of the program on: this goes into a program that other
    /// people get, and where it was made is nobody's business.
    fn within(&self, at: usize) -> String {
        let (f, l, _) = self.row(at);
        format!("{}:{l}", name(f.strip_prefix(&self.root).unwrap_or(f)))
    }
    fn explain(&self, p: &Program) -> explain::Said {
        explain::explain(p, &self.text, &self.public, &|at| self.line(at))
    }
    fn show(&self, d: &Diag) -> String {
        let (f, l, c) = self.place(d.span.0);
        let (from, to) = (self.text.floor_char_boundary(d.span.0), self.text.ceil_char_boundary(d.span.1));
        let start = self.text[..from].rfind('\n').map_or(0, |n| n + 1);
        let line = self.text[start..].lines().next().unwrap_or("");
        let mut unseen = syntax::unseen_in(line).map(|u| u.0).peekable();
        let line: String = line.char_indices().map(|(i, c)| {
            while unseen.next_if(|u| *u < i).is_some() {}
            if self.keys.at(start + i).is_some() { '*' } else if c == '\r' || unseen.peek() == Some(&i) { '\u{fffd}' } else { c }
        }).collect();
        let width = self.text[from..to].lines().next().map_or(1, |s| s.chars().count().max(1));
        let help = d.help.as_ref().map_or(String::new(), |h| format!("\n    help: {}", self.keys.hide(h)));
        format!("{}:{l}:{c}: {}: {}\n    {line}\n    {}{}{help}", name(f), d.code, self.keys.hide(&d.msg), " ".repeat(c - 1), "^".repeat(width))
    }
    fn json(&self, diags: &[Diag]) -> String {
        let q = quoted;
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

/// A text the way JSON has it. What nobody can see is written as its number, because
/// a file can have any name, and people and their AI read this as it is.
fn quoted(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 32 || syntax::unseen(c) => c.encode_utf16(&mut [0; 2]).iter().for_each(|n| o.push_str(&format!("\\u{n:04x}"))),
            c => o.push(c),
        }
    }
    o + "\""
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

/// The compiler setting that uses the recording, if it fits this Rust version and
/// this computer, and the program is for this one, not for another `processor`.
/// `OP_RECORDING=off` builds without it, any other value is a folder to record to.
fn recording(dir: &Path, processor: Option<&str>) -> Result<Option<String>, String> {
    match std::env::var("OP_RECORDING") {
        Ok(v) if v == "off" => return Ok(None),
        Ok(v) => return Ok(Some(format!("-Cprofile-generate={v}"))),
        Err(_) => {}
    }
    let mut recorded = RECORDED.lines();
    let (want, on) = (recorded.next().unwrap_or_default(), recorded.nth(1).unwrap_or_default());
    let have = Command::new("rustc").current_dir(AWAY).arg("-vV").output().map_err(|e| format!("cannot run rustc: {e}"))?;
    let have = String::from_utf8_lossy(&have.stdout);
    let says = |what: &str| have.lines().find_map(|l| l.strip_prefix(what)).unwrap_or_default();
    if says("release: ") != want {
        eprintln!("Note: built without the speed recording, which needs Rust {want}. The program works the same.");
        return Ok(None);
    }
    // It knows functions by their names, and Rust gives them other ones when it runs
    // on another kind of computer, or builds for one. Then none of it fits, and the
    // program is slower with it than without.
    if processor.is_some() || says("host: ") != on {
        let kind = on.split('-').next().unwrap_or_default();
        eprintln!("Note: built without the speed recording, which is only for programs that are built on {kind} for {kind}. The program works the same.");
        return Ok(None);
    }
    // The name changes with the content, so cargo notices a new recording.
    let hash = RECORDING.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    let path = dir.join(format!("{hash:016x}.profdata"));
    // Cargo takes this character for the end of a setting.
    let Some(flag) = path.to_str().filter(|p| !p.contains('\x1f')).map(|p| format!("-Cprofile-use={p}")) else {
        eprintln!("Note: built without the speed recording, because the name of the folder has a character that cannot be passed on. The program works the same.");
        return Ok(None);
    };
    // A damaged file can have the right size, and would be used without a word.
    if !fs::read(&path).is_ok_and(|old| old == RECORDING) {
        fs::write(&path, RECORDING).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(Some(flag))
}

/// Where cargo and rustc are started. In the folder they are started in, and in
/// every folder above it, they read files that say which programs to build with:
/// `.cargo/config.toml` and `rust-toolchain.toml`. A program's folder must not
/// decide that.
const AWAY: &str = "/";

/// Removes from a folder of the build what oplang did not put there, and every
/// link. Cargo would use it: a `build.rs` is run on this computer, the files in
/// `src/bin` are built, and what is written to a link ends up somewhere else.
fn only(dir: &Path, ours: impl Fn(&str, bool) -> bool) -> Result<(), String> {
    let Ok(all) = fs::read_dir(dir) else { return Ok(()) };
    for e in all {
        let wrong = |e: std::io::Error| format!("{}: {e}", dir.display());
        let e = e.map_err(wrong)?;
        // A link is neither of the two.
        let kind = e.file_type().map_err(wrong)?;
        if (kind.is_file() || kind.is_dir()) && ours(&e.file_name().to_string_lossy(), kind.is_dir()) {
            continue;
        }
        let path = e.path();
        let gone = if kind.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        gone.map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("Note: removed {}, which oplang did not put there.", name(&path));
    }
    Ok(())
}

/// Where cargo keeps what it builds. `./oplang` names a place outside of every
/// program's folder, and each program gets a part of it for itself, or two of
/// them would take each other's work for their own. What is in the folder could
/// have come with it: a ready-made build of other Rust than oplang makes, which
/// cargo takes for its own work as long as the dates fit.
fn build_folder(dir: &Path, named: Option<PathBuf>, outside: Option<PathBuf>) -> PathBuf {
    match (named, outside) {
        (Some(named), _) => named,
        (None, Some(all)) => all.join(dir.strip_prefix("/").unwrap_or(dir)),
        (None, None) => dir.join("target"),
    }
}

/// The same for all of `.oplang`. What a build makes stays: the program, the
/// recordings, and `target` when that is where this build goes.
fn only_ours(dir: &Path, built_here: bool) -> Result<(), String> {
    let old = dir.join("target");
    if !built_here && old.is_dir() && !old.is_symlink() {
        fs::remove_dir_all(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        eprintln!("Note: removed {}. Programs are built outside of their folder now.", name(&old));
    }
    only(dir, |n, folder| match folder {
        true => ["src", "rt"].contains(&n) || (built_here && n == "target"),
        false => [".gitignore", "Cargo.toml", "Cargo.lock", "app"].contains(&n) || n.ends_with(".profdata"),
    })?;
    only(&dir.join("src"), |n, folder| !folder && n == "main.rs")?;
    only(&dir.join("rt"), |n, folder| if folder { n == "src" } else { n == "Cargo.toml" })?;
    only(&dir.join("rt/src"), |n, folder| !folder && RUNTIME.iter().any(|f| f.0.strip_prefix("src/") == Some(n)))
}

/// Whether a link leads into the folder that was named for what a build makes,
/// to a folder with nothing in it or one that oplang built in before. That is
/// the one place where the build folder can be instead: the person chose it, a
/// program's folder cannot set it, and nothing of another project is removed.
fn leads_into(link: &Path, named: Option<std::ffi::OsString>) -> bool {
    let named = named.filter(|t| !t.is_empty()).and_then(|t| fs::canonicalize(t).ok());
    fs::canonicalize(link).ok().zip(named).is_some_and(|(to, named)| {
        let ours = fs::read(to.join(".gitignore")).is_ok_and(|g| g == b"*\n") || fs::read_dir(&to).is_ok_and(|mut all| all.next().is_none());
        to != named && to.starts_with(named) && ours
    })
}

/// Writes the Rust project. Returns its folder, and the one that it is built in.
fn write(s: &Source, made: &Made) -> Result<(PathBuf, PathBuf), String> {
    let dir = s.root.join(".oplang");
    // Through a link, all of this would be written somewhere else, and what is
    // there would be removed.
    if dir.is_symlink() && !leads_into(&dir, std::env::var_os("CARGO_TARGET_DIR")) {
        return Err(format!("{} is a link. The program is built in a folder of its own, so remove the link", dir.display()));
    }
    let wrong = |e: std::io::Error| format!("{}: {e}", dir.display());
    fs::create_dir_all(&dir).map_err(wrong)?;
    // The whole path, because cargo is started somewhere else.
    let dir = fs::canonicalize(&dir).map_err(wrong)?;
    let named = |n: &str| std::env::var_os(n).filter(|t| !t.is_empty()).map(PathBuf::from);
    let target = build_folder(&dir, named("CARGO_TARGET_DIR"), named("OPLANG_BUILD"));
    let target = std::path::absolute(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    only_ours(&dir, target == dir.join("target"))?;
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
    let kept = |k| made.kept == Some(k);
    let parts: Vec<_> = [(made.patterns, "patterns"), (made.signs, "rs256"), (made.stores, "tls"), (made.away, "mysql"), (made.outside, "outside"), (made.jobs, "jobs"), (made.programs, "programs"), (kept(Kept::Bcrypt), "bcrypt"), (kept(Kept::Pbkdf2), "pbkdf2")].iter().filter(|p| p.0).map(|p| p.1).collect();
    put(dir.join("Cargo.toml"), &MANIFEST.replace("path = \"rt\" }", &format!("path = \"rt\", features = {parts:?} }}")))?;
    put(dir.join("Cargo.lock"), LOCK)?;
    // For cargo all of our programs have the same name. After another one in this
    // build folder, only a file that is newer tells it that this is not that one.
    let last = target.join("oplang-last");
    if !fs::read(&last).is_ok_and(|l| l == dir.as_os_str().as_encoded_bytes()) {
        let _ = fs::remove_file(dir.join("src/main.rs"));
    }
    fs::create_dir_all(&target).and_then(|_| fs::write(&last, dir.as_os_str().as_encoded_bytes())).map_err(|e| format!("{}: {e}", last.display()))?;
    put(dir.join("src/main.rs"), &made.rust)?;
    for (n, t) in RUNTIME {
        put(dir.join("rt").join(n), t)?;
    }
    Ok((dir, target))
}
/// Writes the Rust project and builds it, for this computer or for one with that
/// `processor`. Returns the program's path.
fn build(s: &Source, made: &Made, release: bool, processor: Option<&str>) -> Result<PathBuf, String> {
    let (dir, target) = write(s, made)?;
    let mut c = Command::new("cargo");
    c.current_dir(AWAY).args(["build", "--quiet", "--locked", "--manifest-path"]).arg(dir.join("Cargo.toml"));
    if release {
        c.arg("--release");
        if let Some(flag) = recording(&dir, processor)? {
            let own = std::env::var("CARGO_ENCODED_RUSTFLAGS").ok();
            let own = own.or_else(|| std::env::var("RUSTFLAGS").ok().map(|f| f.split_whitespace().collect::<Vec<_>>().join("\x1f")));
            let flags: Vec<String> = own.into_iter().filter(|f| !f.is_empty()).chain([flag]).collect();
            c.env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"));
        }
    }
    c.env("CARGO_TARGET_DIR", &target);
    // Cargo puts what it builds for another one in a folder of its own.
    let kind = processor.map_or(String::new(), |p| format!("{p}-unknown-linux-gnu"));
    if !kind.is_empty() {
        c.args(["--target", &kind]);
    }
    let out = c.output().map_err(|e| format!("cannot run cargo: {e}"))?;
    if !out.status.success() {
        let log = String::from_utf8_lossy(&out.stderr);
        let why = match our_fault(&log) {
            true => "the generated Rust did not build. This is a bug in oplang, not in your program.",
            false => "cargo could not finish. The reason is below, and is not in your program.",
        };
        return Err(format!("{why}\n{log}"));
    }
    Ok(target.join(kind).join(if release { "release/app" } else { "debug/app" }))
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
        // For some programs, such a character ends the line, and what follows is a setting too.
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return wrong("there is a character in it that nobody can see. Type it again");
        }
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
        eprintln!("Note: {}, line {line}: this is left out, because no program reads that name. The names of settings start with APP_.", name(&path));
    }
    Ok(all.into_iter().filter(|(_, n, _)| known(n) && !set(n)).map(|(_, n, v)| (n, v)).collect())
}
/// The settings for trying a program out on this computer. A file that came with a folder does not
/// decide that others in the network get to it, so an address for that is left out.
fn settings_here(dir: &Path, set: impl Fn(&str) -> bool) -> Result<Vec<(String, String)>, String> {
    let mut all = settings_in(".env", dir, set)?;
    let away = |(n, v): &mut (String, String)| n == "HOST" && !is_here(v);
    for (_, host) in all.extract_if(.., away) {
        let host: String = host.chars().map(keys::shown).collect();
        eprintln!("Note: HOST in {} is left out, because it lets others in the network get to the program. If you want that, say it yourself: HOST={host} oplang run", name(&dir.join(".env")));
    }
    Ok(all)
}
/// Whether only this computer gets to a program that listens there. An empty one is not there.
fn is_here(host: &str) -> bool {
    let host = host.trim();
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    host.is_empty() || host == "localhost" || bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
/// Settings the way systemd reads them from a file.
fn for_systemd(all: &[(String, String)]) -> String {
    let escaped = |v: &str| v.chars().fold(String::new(), |o, c| if "\"\\$`".contains(c) { o + "\\" + c.encode_utf8(&mut [0; 4]) } else { o + c.encode_utf8(&mut [0; 4]) });
    all.iter().map(|(n, v)| format!("{n}=\"{}\"\n", escaped(v))).collect()
}
/// What `deploy` sets itself, because only it knows how visitors get there, and when a
/// server that a site moves to may begin with its jobs.
/// Whether scripts of others can have this address. It gets into the settings of Caddy.
fn is_guests(v: &str) -> bool {
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !l.starts_with('-') && !l.ends_with('-');
    v.strip_prefix("https://").is_some_and(|h| h.len() <= 200 && h.contains('.') && h.split('.').all(label))
}
const DEPLOYED: [&str; 5] = ["HOST", "PORT", "OP_URL", "OP_PROXIES", "OP_JOBS_LATER"];
/// Whether this names the proxy in front of a server: Cloudflare, or the addresses
/// of another one. Everyone who comes from there may say who a visitor is. So a
/// range of half the world is a mistake.
fn is_proxy(given: &str) -> bool {
    let address = |one: &str| {
        let (ip, bits) = one.split_once('/').map_or((one, None), |(ip, bits)| (ip, Some(bits)));
        let Ok(ip) = ip.parse::<std::net::IpAddr>() else { return false };
        let (least, most) = if ip.is_ipv4() { (8, 32) } else { (16, 128) };
        bits.is_none_or(|b| b.parse().is_ok_and(|b: u8| (least..=most).contains(&b)))
    };
    let mut all = given.split([' ', ',']).filter(|one| !one.is_empty()).peekable();
    given == "cloudflare" || all.peek().is_some() && all.all(address)
}

/// Whether Rust found an error in code from us. Otherwise something else went
/// wrong, such as a full disk or no way to download the libraries.
fn our_fault(log: &str) -> bool {
    log.split("\n\n").any(|m| m.starts_with("error") && (m.contains("--> src/") || m.contains("--> rt/src/")))
}

/// An option that a command does not have is refused. Otherwise `explain --json` would
/// give something else than JSON, and `explain --fix` would change the program.
fn fits(command: &str, options: &[String]) -> Result<(), String> {
    let has: &[&str] = match command {
        "check" => &["--json", "--fix"],
        "build" | "notices" => &["-o"],
        "deploy" => &["-o", "--site", "--for"],
        "run" => &["--programs"],
        _ => &[],
    };
    match options.iter().find(|o| !has.contains(&o.as_str())) {
        Some(o) => Err(format!("`{command}` has no option {o}. Run `oplang help`.")),
        None => Ok(()),
    }
}

/// Everything that a program is made of, and when that last changed.
fn state(root: &Path) -> Vec<(PathBuf, Option<std::time::SystemTime>, u64)> {
    let (mut out, mut dirs) = (vec![], vec![root.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (path, name) = (e.path(), e.file_name());
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if !name.to_string_lossy().starts_with('.') || name == ".well-known" {
                    dirs.push(path);
                }
            } else if path.extension().is_some_and(|x| x == "opl") || name == ".env" || path.starts_with(root.join("public")) {
                out.push((path, m.modified().ok(), m.len()));
            }
        }
    }
    out.sort();
    out
}
/// Builds a program and brings its database up to date. Gives what starts it, or `None`
/// if its settings or the database say no.
fn ready(s: &Source, made: &Made, programs: bool) -> Result<Option<Ready>, String> {
    // For a program, an empty setting is one that is not there.
    let local = settings_here(&s.root, |n| std::env::var_os(n).is_some_and(|v| !v.to_string_lossy().trim().is_empty()))?;
    let app = build(s, made, false, None)?;
    // The next version is built in the same place, while this one still runs.
    let own = app.with_file_name("app-now");
    let new = app.with_file_name("app-next");
    fs::copy(&app, &new).and_then(|_| fs::rename(&new, &own)).map_err(|e| format!("{}: {e}", own.display()))?;
    let command = |what: &str| {
        let mut c = Command::new(&own);
        c.arg(what).envs(local.iter().map(|(n, v)| (n, v)));
        c
    };
    // One whose settings are missing or wrong would end at once, and by then the version before it has stopped.
    let fits = command("check").stdout(std::process::Stdio::null()).status().map_err(|e| e.to_string())?.success();
    if !fits || (made.stores || made.away) && !command("migrate").status().map_err(|e| e.to_string())?.success() {
        return Ok(None);
    }
    let work = match std::env::var_os("OPLANG_PROGRAMS").map(PathBuf::from) {
        _ if !programs || !made.programs => None,
        Some(dir) => {
            hand_over(&own, &local, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            None
        }
        None => Some(command("work")),
    };
    Ok(Some(Ready { serve: command("serve"), work }))
}
/// What starts a program that is built.
struct Ready {
    serve: Command,
    /// What starts the programs of the server, if that happens in here.
    work: Option<Command>,
}
/// Puts the app with its settings into a folder for `tool/run.sh`, which starts `work` outside
/// of the container. Only there are the programs of this computer.
fn hand_over(app: &Path, local: &[(String, String)], dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let n = fs::read_to_string(dir.join("now")).ok().and_then(|n| n.trim().parse::<u32>().ok()).map_or(1, |n| n + 1);
    fs::copy(app, dir.join(format!("app-{n}")))?;
    let ours = |n: &str| ["APP_", "OP_"].iter().any(|s| n.starts_with(s)) || n == "DATABASE_URL";
    let given = std::env::vars_os().filter_map(|(n, v)| Some((n.into_string().ok()?, v.into_string().ok()?))).filter(|(n, v)| ours(n) && !v.is_empty());
    let settings = dir.join(format!("settings-{n}"));
    // From a time before this, when it did not get to its end.
    let _ = fs::remove_file(&settings);
    let mut to = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(settings)?;
    for (n, v) in given.chain(local.iter().filter(|(n, _)| ours(n)).cloned()) {
        write!(to, "{n}={v}\0")?;
    }
    // Only once all of it is there.
    fs::write(dir.join("next"), format!("{n}\n"))?;
    fs::rename(dir.join("next"), dir.join("now"))
}
/// Runs a program, and a new version of it whenever a file changes. One with a mistake
/// in it changes nothing: the version before goes on.
fn watch(path: &Path, s: Source, made: Made, programs: bool) -> Result<bool, String> {
    let root = s.root.clone();
    let mut seen = state(&root);
    let Some(first) = ready(&s, &made, programs)? else { return Ok(false) };
    // It ends when nobody holds the other end of its input any more, so also with us.
    let start = |mut c: Command| c.env("OP_WRITING", "1").stdin(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string());
    let mut app = start(first.serve)?;
    let mut workers = vec![];
    if let Some(w) = first.work {
        workers.push(start(w)?);
    }
    loop {
        std::thread::sleep(std::time::Duration::from_millis(200));
        workers.retain_mut(|w| matches!(w.try_wait(), Ok(None)));
        if let Some(end) = app.try_wait().map_err(|e| e.to_string())? {
            return Ok(end.success());
        }
        let now = state(&root);
        if now == seen {
            continue;
        }
        // An editor can still be writing.
        std::thread::sleep(std::time::Duration::from_millis(100));
        if state(&root) != now {
            continue;
        }
        seen = now;
        let next = load(path).and_then(|s| {
            let (_, made, diags) = analyze(&s);
            diags.iter().take(SHOWN).for_each(|d| eprintln!("{}", s.show(d)));
            if diags.is_empty() { ready(&s, &made, programs) } else { Ok(None) }
        });
        match next {
            Ok(Some(new)) => {
                drop(app.stdin.take());
                app.wait().map_err(|e| e.to_string())?;
                app = start(new.serve)?;
                // The ones before only wait for what they have started.
                for to in workers.iter_mut().filter_map(|w| w.stdin.as_mut()) {
                    let _ = to.write_all(b"\n");
                }
                if let Some(w) = new.work {
                    workers.push(start(w)?);
                }
            }
            Ok(None) => eprintln!("The version before this change goes on."),
            Err(e) => eprintln!("error: {e}\nThe version before this change goes on."),
        }
    }
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    #[cfg(feature = "alone")]
    if let Some(done) = alone::run(&command)? {
        return Ok(done);
    }
    // For the release, which puts them next to the file.
    if command == "notices" && std::env::args().nth(2).as_deref() == Some("--own") {
        print!("{}", notices::own(Path::new(&std::env::args().nth(3).ok_or("Usage: oplang notices --own folder")?))?);
        return Ok(true);
    }
    let (mut json, mut fix, mut programs, mut output, mut site, mut processor, mut paths) = (false, false, false, None, None, None, vec![]);
    let mut options = vec![];
    while let Some(a) = args.next() {
        if a.starts_with('-') {
            options.push(a.clone());
        }
        match a.as_str() {
            "--json" => json = true,
            "--fix" => fix = true,
            "--programs" => programs = true,
            "-o" => output = Some(PathBuf::from(args.next().ok_or("-o needs a file name")?)),
            // For tool/run.sh, whose other half needs ssh.
            "--site" => site = args.next(),
            "--for" => processor = args.next(),
            a if a.starts_with('-') => return Err(format!("unknown option {a}")),
            a => paths.push(PathBuf::from(a)),
        }
    }
    match command.as_str() {
        "check" | "test" | "build" | "run" | "explain" | "notices" | "tables" => {}
        // tool/run.sh gets the older version out of git.
        "changes" if paths.len() == 2 && paths.iter().all(|p| p.exists()) => {}
        "changes" => return Err("`changes` is a part of the script ./oplang, because it needs git. Run that, or give this the folders of both versions, the older one first".into()),
        "deploy" if site.is_some() && output.is_some() => {}
        c @ ("demo" | "stop" | "deploy" | "backup" | "restore" | "move" | "remove") => return Err(format!("`{c}` is a part of the script ./oplang, because it needs more than there is in here. Run that")),
        "guide" => {
            print!("{GUIDE}");
            return Ok(true);
        }
        // Only the part for whoever writes the code. The rest is for people.
        "practices" => {
            print!("{}", &PRACTICES[PRACTICES.find("## For the AI").unwrap_or(0)..]);
            return Ok(true);
        }
        "migrating" => {
            print!("{MIGRATING}");
            return Ok(true);
        }
        "version" | "--version" | "-V" => {
            println!("oplang {}", VERSION.unwrap_or("from its sources"));
            return Ok(true);
        }
        "" | "help" | "--help" | "-h" => {
            print!("{HELP}");
            #[cfg(feature = "alone")]
            print!("{}", alone::HELP);
            return Ok(true);
        }
        c => return Err(format!("unknown command `{c}`. Run `oplang help`.")),
    }
    fits(&command, &options)?;
    if command != "changes" && paths.len() > 1 {
        return Err(format!("`{command}` takes one folder, and this has {}. Run it once for each.", paths.len()));
    }
    let path = paths.pop().unwrap_or_else(|| ".".into());
    let mut s = match load(&path) {
        // Who reads the problems as JSON gets an answer in every case.
        Err(e) if json => {
            println!("{{\"ok\":false,\"problems\":[],\"error\":{}}}", quoted(&e));
            return Err(e);
        }
        r => r?,
    };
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
        "explain" => print!("{}", s.explain(&p)),
        "changes" => {
            let old = load(&paths[0])?;
            let (before, _, wrong) = analyze(&old);
            // An older version can be from before a rule that this compiler has.
            if let Some(d) = wrong.first() {
                eprintln!("Note: the older version does not pass `check`, so this can miss something. {}\n", old.show(d));
            }
            print!("{}", explain::changes(&old.explain(&before), &s.explain(&p)));
        }
        "test" => {
            let app = build(&s, &made, false, None)?;
            return Ok(Command::new(app).arg("test").status().map_err(|e| e.to_string())?.success());
        }
        "tables" => {
            // Without a table of its own, a program does not know yet how to encrypt that.
            made.stores = true;
            let local = settings_here(&s.root, |n| std::env::var_os(n).is_some_and(|v| !v.to_string_lossy().trim().is_empty()))?;
            let app = build(&s, &made, false, None)?;
            return Ok(Command::new(app).arg("tables").envs(local).status().map_err(|e| e.to_string())?.success());
        }
        "build" => {
            let app = build(&s, &made, true, None)?;
            let to = output.unwrap_or_else(|| s.root.join(".oplang/app"));
            fs::copy(&app, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            println!("Built {}", to.display());
        }
        "notices" => {
            let text = notices::all(&write(&s, &made)?.0)?;
            match output {
                Some(to) => {
                    fs::write(&to, text).map_err(|e| format!("{}: {e}", to.display()))?;
                    println!("Wrote {}", to.display());
                }
                None => print!("{text}"),
            }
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
            if let Some((n, _)) = settings.iter().find(|(n, v)| n == "OP_BEHIND" && !v.is_empty() && !is_proxy(v)) {
                return Err(format!("{n} in {file} has to be cloudflare, or the addresses of the proxy that this site is behind, like 203.0.113.0/24"));
            }
            if let Some((n, _)) = settings.iter().find(|(n, v)| n == "OP_GUESTS" && !v.is_empty() && !is_guests(v)) {
                return Err(format!("{n} in {file} has to be https:// and a name of its own, like https://guests.example.com"));
            }
            // The program does not get to know where its backups are. Whoever breaks
            // into it could remove them all.
            let (backup, settings): (Vec<_>, Vec<_>) = settings.into_iter().partition(|(n, _)| n.starts_with("OP_BACKUP"));
            if !p.tests.is_empty() {
                let r = Command::new(build(&s, &made, false, None)?).arg("test").output().map_err(|e| e.to_string())?;
                if !r.status.success() {
                    let failed: String = String::from_utf8_lossy(&r.stdout).lines().filter(|l| !l.starts_with("pass  ")).map(|l| format!("{l}\n")).collect();
                    return Err(format!("the program's own tests fail, so it stays here.\n{failed}"));
                }
            }
            let app = build(&s, &made, true, processor.as_deref())?;
            let wrong = |e: std::io::Error| format!("{}: {e}", to.display());
            fs::copy(&app, to.join("app")).map_err(wrong)?;
            fs::write(to.join("settings"), for_systemd(&settings)).map_err(wrong)?;
            fs::write(to.join("backup"), for_systemd(&backup)).map_err(wrong)?;
            // Which databases the server has to look at before it starts.
            if made.stores {
                fs::write(to.join("stores"), "").map_err(wrong)?;
            } else if made.away {
                fs::write(to.join("elsewhere"), "").map_err(wrong)?;
            }
            // Whether something there starts the programs that it names.
            if made.programs {
                fs::write(to.join("programs"), "").map_err(wrong)?;
            }
        }
        "run" => {
            if let (Some(v), false) = (p.programs.first(), programs) {
                eprintln!("Note: this app starts a program of this computer, `{}`. Because it can do all that you can, `run` only starts it when you say so: `oplang run --programs`. Until then, what a job starts waits.", v.name);
            }
            return watch(&path, s, made, programs);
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
            // It can have the name of a file in it, or what another program says.
            let e: String = e.chars().map(keys::shown).collect();
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_options_that_a_command_has() {
        let fits = |command: &str, options: &[&str]| fits(command, &options.iter().map(|o| o.to_string()).collect::<Vec<_>>()).is_ok();
        assert!(fits("check", &["--fix", "--json"]) && fits("build", &["-o"]) && fits("deploy", &["--site", "-o", "--for"]));
        for command in ["test", "build", "run", "explain", "changes", "deploy"] {
            assert!(fits(command, &[]) && !fits(command, &["--json"]) && !fits(command, &["--fix"]), "{command}");
        }
        assert!(fits("run", &["--programs"]) && !fits("test", &["--programs"]));
        assert!(fits("notices", &["-o"]) && !fits("notices", &["--json"]));
        assert!(!fits("check", &["--json", "-o"]) && !fits("build", &["-o", "--site"]));
    }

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
            let shared = if title.ends_with(" (alone)") { "" } else { shared };
            let diags = every_problem(format!("{shared}\n{code}"));
            let mut got: Vec<&str> = diags.iter().map(|d| d.code).collect();
            got.sort();
            if got != want {
                let all: Vec<_> = diags.iter().map(|d| format!("    {}: {}", d.code, d.msg)).collect();
                wrong.push(format!("{title}\n{}", all.join("\n")));
            }
        }
        assert!(wrong.is_empty(), "\n{} cases are wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Many programs in here take a field only to have one, and are about something else.
    /// The cases, the guide and the random programs hear about that, and about whoever
    /// picks their own role.
    fn analyze(s: &Source) -> (Program, Made, Vec<Diag>) {
        let (p, made, mut all) = super::analyze(s);
        all.retain(is_said);
        (p, made, all)
    }
    fn is_said(d: &Diag) -> bool {
        !d.msg.ends_with(" and does nothing with it.") && !d.msg.contains(", people choose their own ")
    }

    /// Finds the problems, and writes them out in both ways.
    fn problems(text: String) -> Vec<Diag> {
        let mut all = every_problem(text);
        all.retain(is_said);
        all
    }
    fn every_problem(text: String) -> Vec<Diag> {
        let s = Source::new(text, vec![("case".into(), 0)], ".".into());
        let (p, _, all) = super::analyze(&s);
        // An older version that someone compares with can have any problem.
        let said = s.explain(&p);
        assert_eq!(explain::changes(&said, &said), "Nothing is different.\n");
        s.json(&all);
        all.iter().take(SHOWN).for_each(|d| assert!(s.show(d).contains(&d.msg)));
        all.iter().for_each(|d| assert!(d.span.0 <= d.span.1 && s.text.get(d.span.0..d.span.1).is_some(), "bad span in {d:?}"));
        all
    }
    fn codes(text: String) -> Vec<String> {
        every_problem(text).iter().map(|d| format!("{}: {}", d.code, d.msg)).collect()
    }

    /// The guide is what AIs learn from, so what it says has to be true.
    #[test]
    fn guide() {
        let blocks: Vec<&str> = GUIDE.split("```").skip(1).step_by(2).collect();
        let whole = |start: &str| *blocks.iter().find(|b| b.trim_start().starts_with(start)).unwrap();
        let app = [whole("table User"), whole("route GET \"/login\"")].concat();
        assert_eq!(codes(app), Vec::<String>::new());
        let accounts_start = "table User { email: Email unique password: Password }\n";

        let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0.replace("form { title: Text max 9, pin: Secret } { let _title = form.title let _pin = form.pin", "{");
        let without = shared.lines().filter(|l| !l.starts_with("settings ")).collect::<Vec<_>>().join("\n");
        assert_eq!(codes([&without, whole("settings {\n"), whole("// Sign something.")].concat()), Vec::<String>::new());
        let more = ["table Photo owned", "fn languages()", "route POST \"/forgot\"", "route POST \"/link\"", "route POST \"/email\"", "settings { github_key", "settings { stripe_hook", "settings { office"];
        let without = without.replace("admin: Bool = false", "admin: Bool = false confirmed: Bool = false") + "\nroute GET \"/tasks\" access public { return not_found() }";
        assert_eq!(codes(more.iter().fold(without, |all, start| all + "\n" + whole(start))), Vec::<String>::new());
        // All about accounts in one app, where anyone can sign up.
        let accounts = ["table User", "route GET \"/login\"", "route POST \"/forgot\"", "route POST \"/link\"", "route POST \"/email\""].map(whole).concat().replacen("email: Email unique", "confirmed: Bool = false email: Email unique", 1);
        let office = "\nsettings { owner: Email }\nroute GET \"/office\" access signed_in(user) when user.confirmed and user.email == settings.owner { return not_found() }";
        assert_eq!(codes(accounts.clone() + office), Vec::<String>::new());
        let less = accounts.replace("  if not user.confirmed { db.update(User where .id == user.id set .confirmed = true, .password = password.none()) }\n", "").replace("  if user.id != me.id { return forbidden() }\n", "");
        let who = |text: String| codes(text).into_iter().filter(|c| c.starts_with("OP300: ")).count();
        assert_eq!((who(less.clone()), who(less + office)), (2, 3));
        // Programs of the server: one that starts, one with a token, and one that goes on.
        let runs = accounts_start.to_string() + "enum RunState in any order { Waiting, Working, Done, Failed }
table Run owned by person { person: Id<User> cascade question: Text max 900 model: Text max 9 state: RunState = RunState.Waiting why: Text max 900 = \"\" }
table Output owned by run { run: Id<Run> cascade part: Int lines: [Text] unique .run, .part }
route GET \"/login\" access public { return not_found() }\n";
        let (begin, heard) = ("job begin(id: Id<Run>) uses programs { coder.start(id, [], heard, ended) }\n", "job heard(id: Id<Run>, part: Int, lines: [Text]) uses log { log.info(\"{id} {part} {lines.len()}\") }\n");
        let ended = "job ended(id: Id<Run>, how: Ended) uses log { log.info(\"{id} {how.why()}\") }\n";
        for app in [whole("settings { agent_key").to_string(), [whole("settings { hub_app"), begin, heard, ended].concat(), [whole("program coder"), begin, heard].concat()] {
            assert_eq!(codes(runs.clone() + &app), Vec::<String>::new());
        }
        // Who may do what: the tables, a route that starts a team, and every query in a route of its own.
        let tables = accounts_start.to_string() + whole("table Paper owned") + whole("table Team {") + "\nroute GET \"/teams\" access public { return not_found() }\n";
        assert_eq!(codes(tables.clone()), Vec::<String>::new());
        let queries: Vec<&str> = whole("db.all(Paper for user").trim().lines().collect();
        assert!(queries.len() > 8, "{queries:?}");
        for q in queries {
            let of = if q.contains("Remark") { "Remark" } else { "Paper" };
            let value = if q.starts_with("db.") { "let x = " } else { "" };
            let one = format!("route POST \"/t/{{id: Id<{of}>}}\" access signed_in(user) form {{ title: Text max 120, text: Text max 900, friend: Id<User> }} uses db.read, db.write {{ let friend = db.one(User any_owner where .id == form.friend)? let _title = form.title let _text = form.text\n{value}{q}\nreturn redirect(\"/teams\") }}");
            assert_eq!(codes(tables.clone() + &one).into_iter().filter(|c| !c.starts_with("OP203")).collect::<Vec<_>>(), Vec::<String>::new(), "the guide says this works: {q}");
        }
        assert_eq!(codes(tables + whole("route GET \"/search\"")), Vec::<String>::new());
        // The rest about tables, each in a program of its own.
        let login = "route GET \"/login\" access public { return not_found() }\n";
        let enums = "enum Status { Open, Done }\n";
        let made = format!("{accounts_start}{login}");
        assert_eq!(codes(format!("{made}{enums}{}", whole("table Post owned by author"))), Vec::<String>::new());
        assert_eq!(codes(format!("{made}{}", whole("table Paper as \"document\""))), Vec::<String>::new());
        assert_eq!(codes(whole("table Customer existing").into()), Vec::<String>::new());
        assert_eq!(codes(whole("settings { shop_db").into()), Vec::<String>::new());
        assert_eq!(codes(login.to_string() + whole("enum Role { Reader, Editor }")), Vec::<String>::new());
        let page = |path: &str| format!("{made}route GET \"{path}\" access public {{ return not_found() }}\n");
        assert_eq!(codes(page("/bills") + whole("enum Stage {")), Vec::<String>::new());
        assert_eq!(codes(page("/bills") + &whole("enum Stage {").replace(" then Sent, Sent then Paid or Draft", ", Sent")).len(), 1);
        assert_eq!(codes(page("/visits") + whole("table Visit owned")), Vec::<String>::new());
        let lines = whole("type Line { id: Id<Post>").split_once("\n\n").unwrap();
        let posts = format!("table User {{ email: Email unique password: Password name: Text max 80 read .name by signed_in }}\n{login}{enums}{}{}", whole("table Post owned by author").replace("read by everyone", "index .status, .created desc created: Time = now read by everyone"), lines.0);
        assert_eq!(codes(format!("{posts}\nroute GET \"/x\" access signed_in(user) uses db.read {{ {} return json([l.author for l in lines]) }}", lines.1.replace("// [Line]", ""))), Vec::<String>::new());
        let table = GUIDE.split_once("| Not this | This |").unwrap().1.split_once("\n\n").unwrap().0;
        let mut rows = 0;
        for row in table.lines().filter(|l| l.starts_with("| `")) {
            let (bad, good) = row.trim_matches(['|', ' ']).split_once("` | `").unwrap();
            let problems = |code: &str| {
                let code = code.trim_matches('`');
                let text = match ["fn ", "import ", "//"].iter().any(|k| code.starts_with(k)) {
                    true => format!("{shared}\n{code}\n"),
                    false => format!("{shared}\nroute POST \"/t\" access signed_in(user) form {{ title: Text max 9, on: Bool }} {{ let _title = form.title let _on = form.on let notes = db.all(Note where .owner == user.id limit 5)\n{code}\nreturn redirect(\"/login\") }}\n"),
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

    /// As a statement, as a value and in a page. `tests/random_programs.py` has
    /// the longest one for Rust.
    #[test]
    fn long_rows_of_else_if() {
        let row = |n: usize, each: &str, last: &str| (0..=n).map(|i| format!("if n == {i} {{ {} }} else ", each.replace('#', &i.to_string()))).collect::<String>() + "{ " + last + " }";
        let said = |n| {
            let all = [("Int", row(n, "return #", "return 0")), ("Int", format!("return {}", row(n, "#", "0"))), ("Html", format!("return <p>{{{}}}</p>", row(n, "<b>#</b>", "\"none\"")))];
            all.map(|(gives, body)| problems(format!("fn f(n: Int) -> {gives} {{ {body} }}\n")))
        };
        for found in said(500) {
            assert!(found.is_empty(), "{found:?}");
        }
        for found in said(501) {
            assert_eq!(found[0].msg, "After 500 times `else if`, this is too long.");
            assert!(found.len() == 1 && found[0].help.as_ref().is_some_and(|h| h.contains("use `match`, or a lookup table")), "{found:?}");
        }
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

    #[test]
    fn links_out_of_the_folder() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("oplang-links-{}", std::process::id()));
        let dir = base.join("app");
        fs::create_dir_all(dir.join(".oplang/rt/src")).unwrap();
        fs::create_dir_all(dir.join(".oplang/src/bin")).unwrap();
        fs::create_dir_all(base.join("far")).unwrap();
        let fixable = "fn far() -> Int { return 1 };";
        fs::write(base.join("far.opl"), fixable).unwrap();
        fs::write(dir.join("a.opl"), "fn a() -> Int { return 1 };").unwrap();
        fs::write(dir.join("near.txt"), "fn near() -> Int { return 1 };").unwrap();
        symlink("near.txt", dir.join("b.opl")).unwrap();
        symlink("../far.opl", dir.join("c.opl")).unwrap();
        symlink("nothing", dir.join("d.opl")).unwrap();
        fs::write(dir.join("e.opl"), b"fn e() -> Text { return \"caf\xe9\" }").unwrap();

        // A program is not read through a link that leaves its folder, and not fixed through one.
        let s = load(&dir).unwrap();
        let all = analyze(&s).2;
        let said: Vec<_> = all.iter().map(|d| format!("{} {}", d.code, s.line(d.span.0).rsplit('/').next().unwrap())).collect();
        assert_eq!(said, ["OP002 a.opl:1", "OP002 b.opl:1", "OP001 c.opl:1", "OP001 d.opl:1", "OP001 e.opl:1"]);
        assert!(s.json(&all).contains("\"message\":\"This file is not text in UTF-8.\",\"file\":\"") && s.json(&all).contains("e.opl\",\"start\":{\"line\":1,\"column\":1}"));
        assert_eq!(s.fix(&all), Ok(2));
        assert_eq!(fs::read_to_string(base.join("far.opl")).unwrap(), fixable);
        assert_eq!(fs::read_to_string(dir.join("near.txt")).unwrap(), "fn near() -> Int { return 1 }");

        // Nothing in the build folder is used that oplang did not put there, and nothing is written through a link.
        let at = dir.join(".oplang");
        for n in [".gitignore", "Cargo.toml", "Cargo.lock", "app", "0123.profdata", "src/main.rs", "rt/Cargo.toml", "rt/src/lib.rs", "rt/src/zones.txt", "target"] {
            fs::write(at.join(n), "ours").unwrap();
        }
        for n in ["build.rs", "rust-toolchain.toml", "src/lib.rs", "src/bin/more.rs", "rt/build.rs", "rt/src/more.rs", ".cargo"] {
            fs::write(at.join(n), "planted").unwrap();
        }
        fs::create_dir_all(at.join("rt/src/auth")).unwrap();
        fs::remove_file(at.join("rt/src/zones.txt")).unwrap();
        fs::remove_file(at.join("app")).unwrap();
        symlink(base.join("far.opl"), at.join("rt/src/zones.txt")).unwrap();
        symlink(base.join("far.opl"), at.join("app")).unwrap();
        symlink(base.join("far"), at.join("tests")).unwrap();
        fs::write(base.join("far/kept"), "").unwrap();
        only_ours(&at, true).unwrap();
        let mut left = vec![];
        let mut look = vec![at.clone()];
        while let Some(d) = look.pop() {
            for e in fs::read_dir(&d).unwrap().map(|e| e.unwrap()) {
                match e.file_type().unwrap().is_dir() {
                    true => look.push(e.path()),
                    false => left.push(e.path().strip_prefix(&at).unwrap().display().to_string()),
                }
            }
        }
        left.sort();
        // `target` was a file here, and a build makes a folder of that name.
        assert_eq!(left, [".gitignore", "0123.profdata", "Cargo.lock", "Cargo.toml", "rt/Cargo.toml", "rt/src/lib.rs", "src/main.rs"]);
        assert!(base.join("far/kept").exists() && fs::read_to_string(base.join("far.opl")).unwrap() == fixable);

        // And the build folder itself is not a link, except into the folder that was named for what a build makes.
        fs::remove_dir_all(&at).unwrap();
        symlink(base.join("far"), &at).unwrap();
        let s = load(&dir.join("a.opl")).unwrap();
        assert!(build(&s, &Made::default(), false, None).unwrap_err().contains(".oplang is a link"));
        assert_eq!(fs::read_dir(base.join("far")).unwrap().count(), 1);
        // Not to a folder with something else in it, wherever that is. Only where oplang built before, or where nothing is yet.
        assert!(!leads_into(&at, Some(base.clone().into())));
        fs::write(base.join("far/.gitignore"), "*\n").unwrap();
        assert!(leads_into(&at, Some(base.clone().into())));
        fs::create_dir(base.join("new")).unwrap();
        fs::remove_file(&at).unwrap();
        symlink(base.join("new"), &at).unwrap();
        assert!(leads_into(&at, Some(base.clone().into())));
        for named in [Some(base.join("new")), Some(dir.clone()), Some(base.join("nowhere")), Some("".into()), None] {
            assert!(!leads_into(&at, named.clone().map(Into::into)), "{named:?}");
        }
        fs::remove_dir_all(&base).unwrap();
    }

    /// A file is blamed for what is wrong in it, and not for the one before it.
    #[test]
    fn every_file_is_whole() {
        let said = |files: &[&str]| {
            let (mut text, mut starts) = (String::new(), vec![]);
            for (n, f) in files.iter().enumerate() {
                starts.push((PathBuf::from(format!("{}.opl", (b'a' + n as u8) as char)), text.len()));
                text += &format!("{f}\n");
            }
            let s = Source::new(text, starts, ".".into());
            s.json(&analyze(&s).2);
            analyze(&s).2.iter().map(|d| format!("{} {}", s.line(d.span.0), d.msg)).collect::<Vec<_>>()
        };
        let (good, open) = ("fn b() -> Int { return 2 }\nfn c() -> Int { return 3 }", "What starts here is not finished where its file ends.");
        assert_eq!(said(&["fn a() -> Int { return 1 }", good]), Vec::<String>::new());
        for (unfinished, line) in [("fn a() -> Int { return 1", 1), ("fn z() -> Int { return 0 }\nfn a() -> Int {\n  if true { return 1 }\n  return (2", 2), ("fn a() -> Int { return 1 }\ntable", 2),
            ("fn a() -> Html { return <p>a }", 1), ("fn a() -> [Int] { return [1,", 1), ("fn a() -> Text { return \"a }", 1), ("fn a() -> Text { return \"\"\"a }", 1), ("style \"\"\"\np { color: red }", 1)] {
            let all = said(&[unfinished, good]);
            assert!(all.len() == 1 && all[0].starts_with(&format!("a.opl:{line} ")), "{unfinished}: {all:?}");
            assert_eq!(said(&[good, unfinished, good]).len(), 1, "{unfinished}");
        }
        assert_eq!(said(&["fn a() -> Int { return 1", good]), [format!("a.opl:1 {open}")]);
        // The next file is read from its start, so what is wrong there is found too.
        assert_eq!(said(&["fn a() -> Int { return 1", "fn b() -> Int { return 2 }\nfn c() -> Int { return 3 ) }"]).iter().map(|l| &l[..7]).collect::<Vec<_>>(), ["a.opl:1", "b.opl:2"]);
        // What is wrong with the first word of a file is not about the file before it.
        assert_eq!(said(&[good, ";fn a() -> Int { return 1 }", "fn z() -> Bool { return !true }"]).iter().map(|l| &l[..7]).collect::<Vec<_>>(), ["b.opl:1", "c.opl:1"]);
        assert!(said(&[good, "'a'"]).iter().all(|l| l.starts_with("b.opl:1 ")));
        // One that runs through a whole file into the third: the second is read from its start, and all of it.
        let through = said(&["fn a() -> Int {", "return 1\nfn b() -> Int { return 2 ) }", "fn c() -> Int { return 3 }\nfn d() -> Int { return 4 ) }"]);
        assert_eq!(through.iter().map(|l| &l[..7]).collect::<Vec<_>>(), ["a.opl:1", "b.opl:1", "b.opl:2", "c.opl:2"], "{through:?}");
        // A closing brace in the next file does not make one program of the two.
        assert_eq!(said(&["fn a() -> Int { return 1", "}\nfn b() -> Int { return 2 }"])[0], format!("a.opl:1 {open}"));
        // A style block that would only end at the marks of one in a later file.
        let style = said(&["style \"\"\"\np { color: red }", good, "style \"\"\"\"\"\"\nfn d() -> Int { return 4 }"]);
        assert_eq!(style, [format!("a.opl:1 {open}")]);
        // In the last file, the end of the program is where it stops.
        assert_eq!(said(&[good, "fn a() -> Int { return 1"]).iter().map(|l| &l[..6]).collect::<Vec<_>>(), ["b.opl:"]);
    }

    /// A ready-made build that came with a folder is not used: `./oplang` builds
    /// outside of the folder, and then what is in it goes.
    #[test]
    fn where_a_program_is_built() {
        let (dir, all) = (Path::new("/work/shop/.oplang"), Some(PathBuf::from("/build/0123")));
        assert_eq!(build_folder(dir, None, None), Path::new("/work/shop/.oplang/target"));
        assert_eq!(build_folder(dir, None, all.clone()), Path::new("/build/0123/work/shop/.oplang"));
        assert_eq!(build_folder(Path::new("/work/.oplang"), None, all.clone()), Path::new("/build/0123/work/.oplang"));
        assert_eq!(build_folder(dir, Some("/t/mine".into()), all), Path::new("/t/mine"));

        let at = std::env::temp_dir().join(format!("oplang-built-{}", std::process::id())).join(".oplang");
        fs::create_dir_all(at.join("target/release")).unwrap();
        fs::write(at.join("target/release/app"), "planted").unwrap();
        fs::write(at.join("Cargo.toml"), "ours").unwrap();
        only_ours(&at, true).unwrap();
        assert!(at.join("target/release/app").exists());
        only_ours(&at, false).unwrap();
        assert!(!at.join("target").exists() && at.join("Cargo.toml").exists());
        fs::remove_dir_all(at.parent().unwrap()).unwrap();
    }

    /// Cargo runs a `build.rs` that it finds, and builds what is in `src/bin`.
    #[test]
    fn manifests_name_what_is_built() {
        let runtime = RUNTIME.iter().find(|f| f.0 == "Cargo.toml").unwrap().1;
        for text in [MANIFEST, runtime] {
            for key in ["build", "autobins", "autoexamples", "autotests", "autobenches"] {
                assert!(text.split("\n[").next().unwrap().contains(&format!("\n{key} = false\n")), "{key} in {text}");
            }
        }
        assert!(MANIFEST.contains("\nautolib = false\n") && MANIFEST.contains("[[bin]]\nname = \"app\"\npath = \"src/main.rs\"\n"));
    }

    /// The recording is only used whole, and only where its path can be passed on.
    #[test]
    fn the_recording_is_checked() {
        let dir = std::env::temp_dir().join(format!("oplang-recording-{}", std::process::id()));
        fs::create_dir_all(dir.join("a\x1fb")).unwrap();
        // With another Rust, or when someone records, there is nothing to look at.
        if let Some(flag) = recording(&dir, None).unwrap().filter(|_| std::env::var_os("OP_RECORDING").is_none()) {
            let path = PathBuf::from(flag.strip_prefix("-Cprofile-use=").unwrap());
            assert!(fs::read(&path).unwrap() == RECORDING);
            // Damaged, with the size that it should have.
            fs::write(&path, vec![0; RECORDING.len()]).unwrap();
            assert_eq!(recording(&dir, None).unwrap(), Some(flag));
            assert!(fs::read(&path).unwrap() == RECORDING);
            assert_eq!(recording(&dir, Some("aarch64")).unwrap(), None);
            assert_eq!(recording(&dir.join("a\x1fb"), None).unwrap(), None);
            assert_eq!(fs::read_dir(dir.join("a\x1fb")).unwrap().count(), 0);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// An `&` that starts an entity stays one, and the others are written out.
    #[test]
    fn text_in_a_page() {
        for (text, want) in [("a & b < c > d", "a &amp; b &lt; c &gt; d"), ("&amp; &#38; &#x26; &x; &lt;", "&amp; &#38; &#x26; &x; &lt;"), ("&; & ; &a b; &thisisnotanentity; &twelveletter;", "&amp;; &amp; ; &amp;a b; &amp;thisisnotanentity; &amp;twelveletter;"),
            ("&tenletters; &elevenlette; &é; &", "&tenletters; &amp;elevenlette; &amp;é; &amp;")] {
            assert_eq!(syntax::escaped(text), want);
        }
        assert_eq!(syntax::escaped(&"&".repeat(100_000)).len(), 500_000);
    }

    /// A table that points to a person says whose its rows are.
    #[test]
    fn whose_rows_they_are() {
        let user = "table User { email: Email unique password: Password }\n";
        let said = |code: &str| problems(format!("{user}{code}"));
        let one = |code: &str| {
            let all = said(code);
            assert!(matches!(&all[..], [d] if d.code == "OP301"), "{code}: {all:?}");
            (all[0].msg.clone(), all[0].help.clone().unwrap(), all[0].edit.clone())
        };
        let read = "\nroute GET \"/x/{id: Id<Grade>}\" access signed_in(user) uses db.read { return json(db.one(Grade where .id == id)?.mark) }";
        for (cols, who, advice) in [
            ("student: Id<User>", "`student`", "`table Grade owned by student { ... }`"),
            ("by: Id<User>? student: Id<User> other: Id<User>", "`by` and `student` and `other`", "`table Grade owned by student { ... }`"),
            ("student: Id<User>?", "`student`", "make its column an `Id<User>` without the `?`, and write `table Grade owned by` with the name of that column"),
        ] {
            let table = |owned: &str| format!("table Grade {owned}{{ {cols} mark: Int }}");
            let (msg, help, edit) = one(&format!("{}{read}", table("")));
            assert!(msg.starts_with(&format!("Grade points to a person with {who}, ")) && help.contains(advice) && edit.is_none(), "{msg} {help}");
            // With what the advice says, the route that forgets to ask is found.
            let (msg, ..) = one(&format!("{}{read}", table("owned by student ").replace("student: Id<User>?", "student: Id<User>")));
            assert!(msg.starts_with("Grade rows belong to `student`"), "{msg}");
            let text = format!("{user}{}{read}", table("owned by nobody "));
            let s = Source::new(text.clone(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, diags) = analyze(&s);
            assert!(diags.is_empty(), "{diags:?}");
            let shown = s.explain(&p).to_string();
            assert!(shown.contains("\n  Grade (belongs to nobody)\n") && shown.ends_with(&format!("(worth a human look)\n  Grade (a.opl:2)\n    points to a person with {who}, but belongs to nobody, so each route decides who may see and change it\n")), "{shown}");
        }
        // Accounts cannot be a part of something else. A route that sets the password
        // of any of them is still found.
        let team = "table User owned by team { team: Id<Team> cascade email: Email unique password: Password }\ntable Team owned by lead { lead: Id<User> name: Text max 9 }
route POST \"/x/{id: Id<User>}\" access signed_in(user) form { password: Secret min 10 } uses auth, db.write { db.update(User where .id == id set .password = password.hash(form.password)) return json(1) }";
        let all = problems(team.into());
        assert!(matches!(&all[..], [a, b] if a.msg == "An account always belongs to the person it is for." && b.msg.starts_with("User rows belong to")), "{all:?}");
        // Not to be switched off for accounts, and only where it says something.
        let accounts = "table User owned by nobody { email: Email unique password: Password boss: Id<User>? }\nroute GET \"/x/{id: Id<User>}\" access signed_in(user) uses db.read { return json(db.one(User where .id == id)?.boss) }";
        let all = problems(accounts.into());
        assert!(matches!(&all[..], [a, b] if a.msg.starts_with("An account always") && b.msg.starts_with("User rows belong to")), "{all:?}");
        let all = problems(accounts.replace("owned by nobody ", ""));
        assert!(matches!(&all[..], [d] if d.msg.starts_with("User rows belong to")), "{all:?}");
        for code in ["table Grade owned by nobody { mark: Int }", "table Grade owned by nobody { mark: Int next: Id<Grade>? }"] {
            let (msg, _, edit) = one(code);
            let ((a, b), new) = edit.unwrap();
            let fixed = format!("{user}{code}");
            assert!(msg.contains("means nothing here") && new.is_empty() && problems(format!("{}{}", &fixed[..a], &fixed[b..])).is_empty(), "{msg}");
        }
    }

    /// What a test makes up for the address of a service is one, whatever its limits are.
    #[test]
    fn addresses_in_tests() {
        for (limits, want) in [("", "https://test.invalid"), ("max 300", "https://test.invalid"), ("max 19", "https://a.invalid"), ("max 9", "https://a"), ("min 21", "https://test.invalid/"), ("min 25 max 25", "https://test.invalid/aaaa")] {
            let text = format!("settings {{ at: Text {limits}  name: Text max 9 }}\nservice api settings.at\nfn f() uses http.read, log {{ let a = api.get(\"/{{settings.name}}\") log.info(\"x\") }}");
            let (_, made, all) = analyze(&Source::new(text, vec![("a.opl".into(), 0)], ".".into()));
            assert!(all.is_empty() && parse::service(want).is_ok(), "{limits}: {all:?}");
            assert!(made.rust.contains(&format!("(\"APP_AT\", {want:?}), (\"APP_NAME\", \"testtestt\")")) || made.rust.contains(&format!("(\"APP_AT\", {want:?}), (\"APP_NAME\", \"test\")")), "{limits}: {}", made.rust);
        }
    }
    /// And the same for where a program is.
    #[test]
    fn paths_in_tests() {
        for (limits, want) in [("", "/test"), ("max 3", "/te"), ("min 7", "/testte")] {
            let text = format!("settings {{ at: Text {limits} }}\nprogram tool settings.at\ntable User {{ email: Email unique password: Password }}\njob stop(id: Id<User>) uses programs {{ tool.stop(id) }}");
            let (_, made, all) = analyze(&Source::new(text, vec![("a.opl".into(), 0)], ".".into()));
            assert!(all.is_empty(), "{limits}: {all:?}");
            assert!(made.rust.contains(&format!("(\"APP_AT\", {want:?})")), "{limits}: {}", made.rust);
        }
    }
    /// A drawing says what to write instead, and `--fix` only changes what stands there once.
    #[test]
    fn advice_for_drawings() {
        for (inside, want, edit) in [
            ("<path strokeWidth=\"1\"/>", "Did you mean `stroke-width`?", Some("stroke-width")),
            ("<path preserveaspectratio=\"none\"/>", "Did you mean `preserveAspectRatio`?", Some("preserveAspectRatio")),
            ("<path xmlns=\"x\"/>", "Leave it out. In a page, an `<svg>` needs no such thing.", None),
            ("<circl r=\"1\"></circl>", "Did you mean `circle`?", None),
            ("<path fill=\"URL(#a)\"/>", "`currentColor` is the color of the text around it. For a pattern or a gradient, put the picture in `public/`, and show it with an `<img>`.", None),
        ] {
            let all = problems(format!("fn f() -> Html {{ return <svg>{inside}</svg> }}"));
            assert!(matches!(&all[..], [d] if d.help.as_deref() == Some(want) && d.edit.as_ref().map(|e| e.1.as_str()) == edit), "{inside}: {all:?}");
        }
        // What is read to people who cannot see it.
        let rust = |inside: &str| analyze(&Source::new(format!("fn f(n: Int) -> Html {{ return {inside} }}"), vec![("a.opl".into(), 0)], ".".into())).1.rust;
        for (inside, want) in [
            ("<svg><path d=\"M0 0\"/></svg>", "<svg aria-hidden=\\\"true\\\"><path"), ("<svg aria-label=\"Up\"><path/></svg>", "<svg role=\\\"img\\\" aria-label"), ("<svg><title>Up</title></svg>", "<svg role=\\\"img\\\"><title>Up"),
            ("<svg><g><text>{n}</text></g></svg>", "<svg><g><text>"), ("<svg role=\"presentation\"><path/></svg>", "<svg role=\\\"presentation\\\"><path"),
        ] {
            assert!(rust(inside).contains(want), "{inside}: {}", rust(inside));
        }
    }

    /// Two visitors at once, who both see that there is a place left.
    #[test]
    fn advice_for_two_at_once() {
        let help = |body: &str| {
            let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0;
            let code = format!("table Course {{ places: Int taken: Int = 0 }}\ntable Booking owned by nobody {{ who: Id<User> course: Id<Course> day: Int = 0 index .course, .day }}\nroute POST \"/x/{{id: Id<Course>}}\" access signed_in(user) uses db.read, db.write {{ {body} return redirect(\"/login\") }}");
            let all = problems(format!("{shared}{code}"));
            assert!(matches!(&all[..], [d] if d.code == "OP407" && d.edit.is_none()), "{body}: {all:?}");
            all[0].help.clone().unwrap()
        };
        let add = "db.insert(Booking { who: user.id, course: id })";
        let course = "oad a row that they share with `lock` before this, like `db.one(Course where .id == id lock)?`, and others wait until this is done.";
        for (look, want) in [
            ("if db.count(Booking where .course == id) < 5", format!("If there can only be one, write `unique` after the type of `.course` in the table. Otherwise l{course}")),
            ("if db.one(Booking where .day == 1 and .course == id) == none", format!("If there can only be one, say so in the table: `unique .day, .course`. Otherwise l{course}")),
            // That is never about only one.
            ("if db.count(Booking where .course == id and .day > 5) < 5", format!("L{course}")),
            ("if db.sum(Booking .day where .course == id) < 5", format!("L{course}")),
            ("if let last = db.one(Booking where .course == id order .day desc)", format!("L{course}")),
            ("if db.count(Booking) < 5", "Load a row that they share with `lock` before this, for example one in a table of its own, and others wait until this is done.".into()),
        ] {
            assert_eq!(help(&format!("{look} {{ {add} }}")), want);
        }
        let load = "let course = db.one(Course where .id == id)? if course.taken > 5 { return redirect(\"/login\") }";
        let lock = "oad the row with `lock`, and others wait until this is done: `db.one(Course where .id == id lock)`.";
        assert_eq!(help(&format!("{load} db.update(Course where .id == id set .taken = .taken + 1)")), format!("L{lock} Or ask for that in the `where` of the update too, which gives 0 when someone else was faster."));
        // The update cannot work it out itself, after a look at what was there.
        assert_eq!(help(&format!("{load} db.update(Course where .id == id set .taken = course.taken + 1)")), format!("L{lock}"));
    }

    /// What only happens once, and one for each person: whoever does what the help says is done.
    #[test]
    fn advice_for_doing_something_once() {
        let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0;
        let gift = "let gift = db.one(Gift where .code == form.code)? if gift.used { return bad_request(\"Used.\") }";
        let paid = "db.insert(Order { points: gift.points })";
        let set = "db.update(Gift where .id == gift.id set .used = true)";
        let vote = "if db.count(Vote for user where .course == id) > 0 { return bad_request(\"You voted already.\") } db.insert(Vote { who: user.id, course: id })";
        let liked = "if db.one(Like for user where .course == id) == none { let new = db.insert(Like { who: user.id, course: id }) db.insert(Order { points: 1 }) return json(new != none) }";
        for (body, said, steps) in [
            (format!("{gift} {set} {paid}"), "`db.one(Gift where .code == form.code lock)`", vec![("form.code)?", "form.code lock)?")]),
            (format!("{gift} {set} {paid}"), "ask for that in the `where` of this update too, and stop when it gives 0", vec![(set, "if db.update(Gift where .id == gift.id and not .used set .used = true) == 0 { return bad_request(\"Used.\") }")]),
            (format!("{gift} db.delete(Gift where .id == gift.id) {paid}"), "`if db.delete(Gift where .id == gift.id) == 0 { return not_found() }`", vec![("db.delete(Gift where .id == gift.id)", "if db.delete(Gift where .id == gift.id) == 0 { return not_found() }")]),
            (liked.into(), "write `?` after it", vec![("course: id }) db", "course: id })? db"), ("return json(new != none)", "return json(new.id)")]),
            (liked.into(), "or ask for that with `if`", vec![("let new = db.insert(Like { who: user.id, course: id }) db.insert(Order { points: 1 }) return json(new != none)", "if db.insert(Like { who: user.id, course: id }) != none { db.insert(Order { points: 1 }) }")]),
            (vote.into(), "If each person can only have one, say so in the table: `unique .who, .course`.", vec![("/* one */", "unique .who, .course"), ("course: id })", "course: id })?")]),
            (vote.replace("Vote", "Star"), "If each person can only have one, ask for `.who == user.id` too, and say so in the table: `unique .who, .course`.", vec![("/* two */", "unique .who, .course"), ("where .course == id", "where .who == user.id and .course == id"), ("course: id })", "course: id })?")]),
        ] {
            let code = format!("{shared}table Course {{ places: Int = 5 }}
table Gift {{ code: Text max 40 unique points: Int = 10 used: Bool = false }}
table Order {{ points: Int }}
table Like owned by who {{ who: Id<User> cascade course: Id<Course> cascade unique .who, .course }}
table Vote owned by who {{ who: Id<User> cascade course: Id<Course> cascade index .who, .course /* one */ }}
table Star owned by who {{ who: Id<User> cascade course: Id<Course> cascade index .who, .course read by everyone /* two */ }}
route POST \"/x/{{id: Id<Course>}}\" access signed_in(user) form {{ code: Text max 40 }} uses db.read, db.write {{ {body} return redirect(\"/login\") }}");
            let clean = |code: &str| code.replace("/* one */", "").replace("/* two */", "");
            let all = problems(clean(&code));
            assert!(matches!(&all[..], [d] if d.code == "OP407" && d.help.as_ref().is_some_and(|h| h.contains(said))), "{body}: {all:?}");
            let after = steps.iter().fold(code.clone(), |code, (old, new)| {
                assert!(code.contains(old), "{old}");
                code.replace(old, new)
            });
            let left = problems(clean(&after));
            assert!(left.is_empty(), "{after}: {left:?}");
        }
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
            ("table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at.date() == d) }", "table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at >= d.start() and .at < d.plus_days(1).start()) }"),
            ("table Post { at: Time = now index .at } fn f(d: Date, z: Zone) -> Int uses db.read { return db.count(Post where d >= .at.date_in(z)) }", "table Post { at: Time = now index .at } fn f(d: Date, z: Zone) -> Int uses db.read { return db.count(Post where .at < d.plus_days(1).at(time_of_day(\"00:00\"), z)) }"),
            ("table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where d <= .at.date()) }", "table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at >= d.start()) }"),
            ("table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at.date() > d) }", "table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at >= d.plus_days(1).start()) }"),
            ("table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where d > .at.date()) }", "table Post { at: Time = now index .at } fn f(d: Date) -> Int uses db.read { return db.count(Post where .at < d.start()) }"),
            ("table Stay { a: Time b: Time index .a index .b } fn f(d: Date) -> Int uses db.read { return db.count(Stay where .a.date() == d or .b.date() == d) }", "table Stay { a: Time b: Time index .a index .b } fn f(d: Date) -> Int uses db.read { return db.count(Stay where .a >= d.start() and .a < d.plus_days(1).start() or .b >= d.start() and .b < d.plus_days(1).start()) }"),
            ("table Post { a: Int b: Int } fn f() -> Int uses db.read { return db.count(Post where .a == 1 and .a < 5 and .a > 0) }", "table Post { a: Int b: Int index .a } fn f() -> Int uses db.read { return db.count(Post where .a == 1 and .a < 5 and .a > 0) }"),
            ("table Post { a: Int b: Int } fn f() -> Int uses db.read { return db.count(Post where .a == 1 or .b == 2) }", "table Post { a: Int b: Int index .a index .b } fn f() -> Int uses db.read { return db.count(Post where .a == 1 or .b == 2) }"),
            ("table Post { shop: Int a: Int b: Int } fn f() -> Int uses db.read { return db.count(Post where .shop == 1 and (.a == 1 or .b == 2)) }", "table Post { shop: Int a: Int b: Int index .shop } fn f() -> Int uses db.read { return db.count(Post where .shop == 1 and (.a == 1 or .b == 2)) }"),
            ("table Post { by: Int tags: [Text max 9] max 9 } fn f() -> Int uses db.read { return db.count(Post where .by == 1 and \"a\" in .tags) }", "table Post { by: Int tags: [Text max 9] max 9 index .by } fn f() -> Int uses db.read { return db.count(Post where .by == 1 and \"a\" in .tags) }"),
            ("table Post { a: Int b: Int } fn f() -> [Post] uses db.read { return db.all(Post where .a > 1 and .a < 9 order .b limit 5) }", "table Post { a: Int b: Int index .a } fn f() -> [Post] uses db.read { return db.all(Post where .a > 1 and .a < 9 order .b limit 5) }"),
            ("table Post { a: Int b: Int } fn f() -> [Post] uses db.read { return db.all(Post where .a > 1 and .a < 9 order .a, .b desc limit 5) }", "table Post { a: Int b: Int index .a, .b desc } fn f() -> [Post] uses db.read { return db.all(Post where .a > 1 and .a < 9 order .a, .b desc limit 5) }"),
        ] {
            let (text, left) = followed(code);
            assert_eq!(text, want);
            assert!(left.is_empty() || code.contains("unique"), "{left:?} in {text}");
        }
        // An update can only work it out itself if that saves the same.
        let update = |set: &str| format!("table Item {{ stock: Int }} fn touch(id: Id<Item>) uses db.write {{ db.update(Item where .id == id set .stock = 5) }}
route POST \"/x/{{id: Id<Item>}}\" access public form {{ other: Id<Item> }} uses db.read, db.write {{ let item = db.one(Item where .id == id)? {set} return redirect(\"/login\") }}");
        for (set, want, left) in [
            ("db.update(Item where .id == id set .stock = item.stock - 1)", "db.update(Item where .id == id set .stock = .stock - 1)", 0),
            ("db.update(Item where .id == id set .stock = 2 * item.stock)", "db.update(Item where .id == id set .stock = 2 * .stock)", 0),
            ("db.update(Item where .id == id set .stock = item.stock - item.stock)", "db.update(Item where .id == id set .stock = item.stock - item.stock)", 1),
            // It was saved before, here or in a function.
            ("db.update(Item where .id == id set .stock = item.stock - 1) db.update(Item where .id == id set .stock = item.stock - 2)", "db.update(Item where .id == id set .stock = .stock - 1) db.update(Item where .id == id set .stock = item.stock - 2)", 1),
            ("touch(id) db.update(Item where .id == id set .stock = item.stock - 1)", "touch(id) db.update(Item where .id == id set .stock = item.stock - 1)", 1),
            // Only one of these happens.
            ("if form.other == id { db.update(Item where .id == id set .stock = item.stock - 1) } else { db.update(Item where .id == id set .stock = item.stock + 1) }", "if form.other == id { db.update(Item where .id == id set .stock = .stock - 1) } else { db.update(Item where .id == id set .stock = .stock + 1) }", 0),
            // It was asked for before, and someone else can have changed it since.
            ("if item.stock > 5 { db.update(Item where .id == id set .stock = item.stock - 1) }", "if item.stock > 5 { db.update(Item where .id == id set .stock = item.stock - 1) }", 1),
            // One out of a list.
            ("let all = db.all(Item order .id limit 9) let last = all.get(all.len() - 1)? db.update(Item where .id == last.id set .stock = last.stock - 1)", "let all = db.all(Item order .id limit 9) let last = all.get(all.len() - 1)? db.update(Item where .id == last.id set .stock = .stock - 1)", 0),
            // It can be about two rows.
            ("let one = db.one(Item where .id == form.other) ?? item db.update(Item where .id == one.id set .stock = one.stock - 1)", "let one = db.one(Item where .id == form.other) ?? item db.update(Item where .id == one.id set .stock = one.stock - 1)", 1),
        ] {
            assert_eq!(followed(&update(set)), (update(want), vec!["OP407"; left]), "{set}");
        }
        // Also when that is far away.
        let code = update("near(id) db.update(Item where .id == id set .stock = item.stock - 1)") + " fn near(id: Id<Item>) uses db.write { touch(id) }";
        assert_eq!(followed(&code), (code, vec!["OP407"]));
        // What to load with `lock` is written out.
        let help = |code: &str| {
            let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0;
            problems(format!("{shared}{code}")).into_iter().filter_map(|d| d.help).collect::<Vec<_>>().join("\n")
        };
        for (code, load) in [
            (update("db.update(Item where .id == id set .stock = item.stock - 1)"), "Otherwise load the row with `lock`, and others wait until this is done: `db.one(Item where .id == id lock)`."),
            (update("for i in db.all(Item order .id limit 9) { db.update(Item where .id == i.id set .stock = i.stock - 1) }"), "Otherwise load the row with `lock`, and others wait until this is done: `db.all(Item order .id limit 9 lock)`."),
            (update("touch(id) db.update(Item where .id == id set .stock = 5) db.update(Item where .id == id set .stock = item.stock - 1)"), "Load the row with `lock`, and others wait until this is done: `db.one(Item where .id == id lock)`."),
            ("route POST \"/in\" access public form { token: Text max 100 } uses auth, db.write { let user = auth.redeem(form.token, \"in\")? db.update(User where .id == user.id set .name = \"{user.name}!\") return json(1) }
route POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"x\", <p>{auth.token(user.id, \"in\", 60)}</p>) return json(1) }".into(), "Otherwise load the row with `lock`, and others wait until this is done: `db.one(User where .id == user.id lock)`."),
        ] {
            assert!(help(&code).ends_with(load), "{}", help(&code));
        }
        // A day can be missing, and an index cannot help with that.
        let code = "table Post { at: Time? index .at } fn f(d: Date?) -> Int uses db.read { return db.count(Post where .at.date() == d) }";
        assert_eq!(followed(code), (code.into(), vec!["OP406"]));
    }

    /// What is said about who may do what. An AI does what is written there, so it
    /// may never lead to more than the tables let someone do.
    #[test]
    fn advice_for_sharing() {
        let shared = include_str!("../../tests/cases.opl").split_once("//# ").unwrap().0;
        let get = |access: &str, value: &str| format!("route GET \"/x/{{id: Id<Paper>}}\" access {access} uses db.read {{ return json({value}) }}");
        let post = |body: &str| format!("route POST \"/x/{{id: Id<Paper>}}\" access signed_in(user) form {{ to: Id<User>, paper: Id<Paper> }} uses db.write {{ {body} return json(1) }}");
        let table = |lines: &str| format!("table A owned by who {{ who: Id<User> t: Text max 9 open: Bool {lines} }}");
        let (one, all) = ("signed_in(user)", "public");
        for (code, msg, help, fixed) in [
            (get(one, "db.one(Paper where .id == id)?.title"), "Paper rows belong to `owner`, but this does not limit itself to the signed-in user.",
                "Write `Paper for user` for all that the table lets them do. Add `.owner == user.id` for only their own, or write `Paper any_owner` if this is meant to cross accounts.", Some(get(one, "db.one(Paper for user where .id == id)?.title"))),
            (get("signed_in(me)", "db.count(Note where .title == \"a\")"), "Note rows belong to `owner`, but this does not limit itself to the signed-in user.",
                "Write `Note for me`, or `Note any_owner` if this is meant to cross accounts. If others may do this too, say who in the table, like `read by everyone where .published`.", Some(get("signed_in(me)", "db.count(Note for me where .title == \"a\")"))),
            (get(one, "db.count(Sheet where .paper == id)"), "The table Sheet says who may do what with its rows, but this does not limit itself to the signed-in user.",
                "Write `Sheet for user`, or `Sheet any_owner` if this is meant to cross accounts.", Some(get(one, "db.count(Sheet for user where .paper == id)"))),
            // Nobody is signed in there, so it is about what everyone may do, or nothing.
            (get(all, "db.one(Paper where .id == id)?.title"), "Paper rows belong to `owner`, but this does not say for whom it is.",
                "Write `Paper for everyone`, or `Paper any_owner` if this is meant to cross accounts.", Some(get(all, "db.one(Paper for everyone where .id == id)?.title"))),
            (get(all, "db.count(Share where .paper == id)"), "The table Share says who may do what with its rows, but this does not limit itself to the signed-in user.",
                "Write `Share for user`, or `Share any_owner` if this is meant to cross accounts. The name comes from `access signed_in(user)`, or from a parameter `user: SignedIn`.", None),
            (get(all, "db.count(User)"), "User rows belong to the person they are for, but this does not limit itself to the signed-in user.",
                "Add `.id == user.id`, or write `User any_owner` if this is meant to cross accounts. The name comes from `access signed_in(user)`, or from a parameter `user: SignedIn`.", None),
            // Whoever wrote that meant to limit it, so nothing takes it out.
            (get(one, "db.count(Tag for user)"), "Tag does not say who may do what with its rows, so this means nothing.", "Say it in the table, like `read by everyone`. Or leave this out.", None),
            (get(one, "db.count(Paper any_owner for user)"), "`any_owner` finds the rows of everyone, and `for` only those that someone may see or change.", "Keep one of them.", Some(get(one, "db.count(Paper  for user)"))),
            (post("db.insert(Note { owner: form.to, title: \"x\" })"), "Note rows belong to `owner`, but this does not limit itself to the signed-in user.", "Set `owner: user.id`, or write `Note any_owner` if this is meant to cross accounts.", None),
            (post("db.insert(Remark { paper: id, author: user.id, body: \"x\" })"), "This adds a row to a Paper in `paper` without asking whether `user` may do that.", "Write `Remark for user`. Then it only happens if they may.",
                Some(post("db.insert(Remark for user { paper: id, author: user.id, body: \"x\" })"))),
            (post("db.update(Remark where .author == user.id set .paper = form.paper)"), "This moves a row to a Paper in `paper` without asking whether `user` may do that.", "Write `Remark for user`. Then it only happens if they may.",
                Some(post("db.update(Remark for user where .author == user.id set .paper = form.paper)"))),
            (post("db.insert(Paper for user { owner: form.to, title: \"x\" })"), "This row would belong to someone else, and no line in Paper lets anyone add one for others.", "Set `owner: user.id`. Or say in the table who may, like `add by .sender`.", None),
            (post("db.update(Paper for user where .id == id set .owner = form.to)"), "`owner` says whose the row is, and nobody can give theirs to someone else like this.", "If the owner may do that, write `Paper any_owner where ... and .owner == user.id`.", None),
            (post("db.update(Paper for user where .id == id set .title = \"x\", .public = true)"), "A line in Paper lets others change `.title`, but none lets them change `.public`, so this only works for the owner.",
                "Add `.public` to that line in the table. Or if only the owner may do this, write `.owner == user.id` in the `where`, without `for`.", None),
            (post("db.delete(Team for user where true)"), "No line in Team lets anyone delete a Team.", "Say who may, like `delete by Member.person`, `delete by .author` or `delete by signed_in`.", None),
            (post("db.update(Paper for everyone where .id == id set .title = \"x\")"), "No line in Paper lets everyone change `.title`.",
                "Say it there, like `change .title by everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`.", None),
            // The words that others use, in the tables.
            (table("read by public"), "`public` does not say who that is.", "Write `everyone` for all visitors, also who is not signed in.", Some(table("read by everyone"))),
            (table("read by owner"), "`owner` does not say who that is.", "The owner of a row may do everything, so leave this line out. Or write `.owner` for the person in that column.", Some(table("read by .owner"))),
            (table("view by everyone"), "Write `read`, not `view`.", "", Some(table("read by everyone"))),
            (table("edit .t by everyone"), "Write `change`, not `edit`.", "", Some(table("change .t by everyone"))),
            (table("read by everyone if .open"), "Write `where`, not `if`.", "", Some(table("read by everyone where .open"))),
            (table("read by In.person") + " table In owned by person { a: Id<A> cascade person: Id<User> cascade }", "With a row in In people get in here, and whoever adds one owns it. So they could let themselves in.",
                "Write `table In owned by a`. Then whoever has that decides who is in there.", None),
            (table("read by In.person") + " table In { a: Id<A> cascade person: Id<User> cascade read by .person add by .a }", "With a row in In people get in here, and nothing says whose that list is. So they could let themselves in.",
                "Write `table In owned by a`. Then whoever has that decides who is in there.", None),
            (table("read by In.person") + " table In owned by note { a: Id<A> cascade note: Id<Note> cascade person: Id<User> cascade }", "With a row in In people get in here, and whoever has its `note` decides that. So they could let themselves in.",
                "Write `table In owned by a`. Then whoever has that decides who is in there.", None),
            // Nobody has said who may add one of these.
            ("table Letter { sender: Id<User> to: Id<User> read by .sender read by .to } ".to_string() + &post("db.insert(Letter { sender: user.id, to: form.to })"), "The table Letter says who may do what with its rows, but this does not limit itself to the signed-in user.",
                "Say in the table who may add one, like `add by .sender`, and write `Letter for user`. Or write `Letter any_owner` if this is meant to cross accounts.", None),
            ("table Letter { sender: Id<User> to: Id<User> read by .sender read by .to } ".to_string() + &post("db.insert(Letter for user { sender: user.id, to: form.to })"), "No line in Letter lets anyone add one.",
                "Say who may, like `add by Member.person`, `add by .sender` or `add by signed_in`.", None),
            ("table Wish { team: Id<Team> cascade read by .team add by everyone } route POST \"/w/{id: Id<Team>}\" access public uses db.write { db.insert(Wish for everyone { team: id }) return json(1) }".to_string(),
                "This never works, because not everyone may read the Team in `team`, and nobody can add something to what they cannot see.",
                "Say in Team who may read it, like `read by everyone`, with a `where` if that is not for all of them. Or ask for whoever is signed in: `for user`.", None),
            (table("read by In.person where .yes") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade yes: Bool = false add by .person where not .yes change .yes by .person where not .yes }", "`.yes` decides what people in In may do, and with this line they can change it after they have added themselves.",
                "Let others decide one of the two: who gets in there, like `add by In.person where .yes`, or who may change this, like `change .yes by In.person where .yes`.", None),
            (table("read by In.person change .t by In.person where .edit and .yes") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool yes: Bool gone: Bool change .edit by .person where not .gone }", "`.edit` decides what people in In may do, and with this line they can change it themselves.",
                "Leave `.edit` out of this line, or say who may, like `change .edit by In.person where .edit and .yes`.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool gone: Bool add by .person where not .gone }", "`.edit` decides what people in In may do, and with this line they can add themselves with any `.edit`.",
                "Say what they cannot choose, like `add by .person where not .edit and ...`. Or say who may add one, like `add by In.person where .edit`.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool change .edit by .person }", "`.edit` decides what people in In may do, and with this line they can change it themselves.",
                "Leave `.edit` out of this line, or say who may, like `change .edit by In.person where .edit`.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool add by .person }", "`.edit` decides what people in In may do, and with this line they can add themselves with any `.edit`.",
                "Say what they cannot choose, like `add by .person where not .edit`. Or say who may add one, like `add by In.person where .edit`.", None),
            (table("change .t by In.person where .n > 2") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade n: Int add by signed_in }", "`.n` decides what people in In may do, and with this line they can add themselves with any `.n`.",
                "Say what they cannot choose, like `add by signed_in where not (.n > 2)`. Or say who may add one, like `add by In.person where .n > 2`.", None),
            (table("read by In.person") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade change .person by In.person }", "`.person` decides what people in In may do, and with this line they can change it themselves.",
                "Leave `.person` out of this line, or let people give away only their own place: `change .person by .person`.", None),
            (table("read by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool change .person by signed_in }", "`.person` decides what people in In may do, and with this line they can change it themselves.",
                "Leave `.person` out of this line, or let people give away only their own place: `change .person by .person where .edit`.", None),
            // Who leaves a list and joins again is new there.
            (table("read by In.person where not .out") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade out: Bool = false unique .a, .person read, delete by .person add by .person where not .out }", "`.out` decides what people in In may do, and with this line they can leave and add themselves again, with another one.",
                "Let them do that only while it changes nothing, in a line of its own: `delete by .person where not .out`.", None),
            (table("read by In.person where not .out") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade out: Bool = false n: Int unique .a, .person change .person by .person where .n == 1 or .n == 2 add by .person where not .out }", "`.out` decides what people in In may do, and with this line they can give their place away and add themselves again, with another one.",
                "Let them do that only while it changes nothing, in a line of its own: `change .person by .person where (.n == 1 or .n == 2) and not .out`.", None),
            (table("read by In.person where not .out") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade out: Bool = false add by .person where not .out }", "`.out` decides what people in In may do, and whoever is in there already can add themselves once more, with another one.",
                "Let nobody be in there twice: `unique .a, .person`.", None),
            // Someone else decides, who may not do that either.
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool change .edit by .a to read }", "This lets people decide who may change `.t` of an A, and some of them may not do that themselves.",
                "Leave `.edit` out of this line, or let only those change it who may do that too, like `change .edit by In.person where .edit`.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool add by .a to read }", "This lets people decide who may change `.t` of an A, and some of them may not do that themselves.",
                "Say what the new row cannot have, like `add by .a to read where not .edit`. Or let only those add one who may do that too, like `add by In.person where .edit`.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool boss: Bool change .edit by In.person where .boss }", "This lets people decide who may change `.t` of an A, and some of them may not do that themselves.",
                "If they may do that too, say so in A, like `by In.person where .edit or .boss`. Or leave `.edit` out of this line.", None),
            (table("read by In.person change .t by In.person where .edit") + " table In owned by a { a: Id<A> cascade person: Id<User> cascade edit: Bool boss: Bool add by In.person where .boss }", "This lets people decide who may change `.t` of an A, and some of them may not do that themselves.",
                "If they may do that too, say so in A, like `by In.person where .edit or .boss`. Or let only those add one who may do that, like `add by In.person where .edit`.", None),
            ("table Event owned by host { host: Id<User> title: Text max 9 cost: Int code: Text max 40 unique read .title, .code by signed_in read by .code } route POST \"/event\" access signed_in(user) uses db.write, random { return json(db.insert(Event { host: user.id, title: \"a\", cost: 1, code: random.token() }) != none) }".to_string(),
                "Whoever this line is about can also read `.code`, and with that anyone may read all of an Event.", "Say which columns they may read, without that one: `read .host, .title by ...`.", None),
            // Everyone may change something there, but that is not what this means.
            ("table Book owned by owner { owner: Id<User> title: Text max 9 likes: Int = 0 read by everyone change .likes by signed_in } table Word owned by who { who: Id<User> book: Id<Book> delete by .book }".to_string(),
                "Everyone who is signed in may change something in a Book, so this has to say what it takes.", "Write `delete by .book to change .title`, with a column that not everyone may change there. Or only `to change`, if this is for all of them.", None),
            ("table Book owned by owner { owner: Id<User> title: Text max 9 cost: Int read .title by everyone read .cost by In.person } table In owned by book { book: Id<Book> person: Id<User> } table Word owned by who { who: Id<User> book: Id<Book> read by .book }".to_string(),
                "Not everyone who may read something of a Book may read all of it, so this has to say what it takes.", "Write `read by .book to read`, for whoever may read all of it. Or `to read .cost`, for whoever may read that column there.", None),
        ] {
            let said = problems(format!("{shared}{code}"));
            let [d] = &said[..] else { panic!("{code}: {said:?}") };
            assert_eq!((d.msg.as_str(), d.help.as_deref().unwrap_or("")), (msg, help), "{code}");
            assert_eq!(d.edit.is_some(), fixed.is_some(), "{code}: {:?}", d.edit);
            if let Some(fixed) = fixed {
                assert_eq!(followed(&code).0, fixed);
            }
        }
    }

    /// A fix must not change what a program means: without its braces, `n {-n}` is
    /// the one value `n - n`.
    #[test]
    fn braces_after_a_value_stay() {
        for (code, want, left) in [("{ n {-n} }", "{ n {-n} }", 1), ("{ n {(n)} }", "{ n {(n)} }", 1), ("{ {n} {-n} }", "{ <>{n}</> -n }", 0), ("{ {-n} }", "{ -n }", 0),
            ("{ <b>a</b> {-n} }", "{ <b>a</b> -n }", 0), ("{ n {if n > 1 { n }} }", "{ n if n > 1 { n } }", 0), ("{ {n} <b>x</b> }", "{ <>{n}</> <b>x</b> }", 0)] {
            let (text, problems) = followed(&format!("fn f(n: Int) -> Html {{ return <p>{{if n > 0 {code}}}</p> }}"));
            assert_eq!((text.as_str(), problems.len()), (format!("fn f(n: Int) -> Html {{ return <p>{{if n > 0 {want}}}</p> }}").as_str(), left), "{code}");
        }
    }

    /// `check --fix` must not decide what a part of the program can touch.
    #[test]
    fn fixes_only_take_effects_away() {
        let dir = std::env::temp_dir().join(format!("oplang-uses-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let fixed = |code: &str| {
            fs::write(dir.join("a.opl"), format!("table Tag {{ name: Text max 40 unique }}\n{code}")).unwrap();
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

    /// Large programs, one for each thing that a program can have many of. One
    /// with 8 times as many takes about as long as 8 of them. When each is
    /// compared with all others, it takes 8 times as long as those.
    #[test]
    #[cfg_attr(not(target_os = "linux"), ignore = "only Linux says how long a thread has been at work")]
    fn large_programs() {
        // What it is, how many of them, how many mistakes there are in that many, and the program.
        type Kind = (&'static str, usize, fn(usize) -> usize, fn(usize) -> String);
        fn many(n: usize, one: impl Fn(usize) -> String) -> String {
            (0..n).map(one).collect()
        }
        fn list(n: usize, one: impl Fn(usize) -> String) -> String {
            (0..n).map(one).collect::<Vec<_>>().join(", ")
        }
        const JOIN: &str = "settings { owner: Email }\ntable User { email: Email unique password: Password confirmed: Bool = false }\nroute GET \"/login\" access public { return not_found() }\nroute POST \"/join\" access public form { email: Email, password: Secret min 10 } uses db.write { db.update(User any_owner where .email == form.email set .email = form.email) return json(1) }\n";
        const ASK: &str = "settings { owner: Email }\ntable User { email: Email unique password: Password confirmed: Bool = false }\nroute GET \"/login\" access public { return not_found() }\nroute POST \"/join\" access public form { email: Email, password: Secret min 10 } uses db.write, auth { return json(db.insert(User { email: form.email, password: password.hash(form.password) }) != none) }\nroute POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"x\", <p>{auth.token(user.id, \"confirm\", 60)}</p>) return json(1) }\nroute GET \"/admin\" access signed_in(user) when user.confirmed and user.email == settings.owner { return json(1) }\n";
        let all: [Kind; 71] = [
            ("some of everything", 100, |_| 0, |n| "table User { email: Email unique password: Password }\nroute GET \"/\" access public { return page(\"a\", <a href=\"/t0\">x</a>) }\n".to_string() + &many(n, |i| format!(
                "enum E{i} {{ A, B }}\ntable T{i} owned by owner {{ owner: Id<User> cascade name: Text max 20 kind: E{i} index .owner, .name desc }}\n\
                 type B{i} {{ name: Text max 20 }}\nfn list{i}(all: [T{i}]) -> Html {{ return <ul>{{for t in all {{ <li>{{t.name}}</li> }}}}</ul> }}\n\
                 route GET \"/t{i}\" access signed_in(user) uses db.read {{ let all = db.all(T{i} where .owner == user.id order .name limit 10)\nreturn page(\"a\", <>{{list{i}(all)}}\
                 <form method=\"post\" action=\"/t{i}\"><label>Name <input name=\"name\" required maxlength=\"20\"></label></form><a href=\"/t{}\">next</a></>) }}\n\
                 route POST \"/t{i}\" access signed_in(user) form {{ name: Text max 20 }} uses db.write {{ db.insert(T{i} {{ owner: user.id, name: form.name, kind: E{i}.A }})\nreturn redirect(\"/t{i}\") }}\n\
                 route POST \"/api/t{i}\" access signed_in(user) body B{i} {{ return json(body.name) }}\ntest \"t{i}\" {{ assert \"a\" != \"b\" }}\n", (i + 1) % n))),
            ("functions", 1500, |_| 0, |n| many(n, |i| format!("fn f{i}() -> Int {{ return {i} }}\n"))),
            ("calls", 1000, |_| 0, |n| many(n, |i| format!("fn f{i}() -> Int {{ return {}1 }}\n", many(3, |k| if i + k + 1 < n { format!("f{}() + ", i + k + 1) } else { String::new() })))),
            ("calls in a circle", 1500, |n| n, |n| many(n, |i| format!("fn f{i}() -> Int {{ return f{}() }}\n", (i + 1) % n))),
            ("names that build on each other", 1500, |_| 0, |n| format!("fn f() -> Int {{\nlet v0 = 0\n{}return v{n} }}\n", many(n, |i| format!("let v{} = {i} + v{i}\n", i + 1)))),
            ("uses of the first name", 1500, |_| 0, |n| format!("fn f(a: Int) -> Int {{\n{}return a }}\n", many(n, |i| format!("let v{i} = {i} + a\n")))),
            ("changes of a name", 1500, |_| 0, |n| format!("fn f(a: Int) -> Int {{\nvar x = 0\n{}return x }}\n", "x = x + a\n".repeat(n))),
            ("ifs", 1500, |_| 0, |n| format!("fn f(a: Int) -> Int {{\nvar x = 0\n{}return x }}\n", many(n, |i| format!("if a == {i} {{ x = {i} }}\n")))),
            ("loops", 1000, |_| 0, |n| format!("fn f(a: [Int]) -> Int {{\nvar x = 0\n{}return x }}\n", "for n in a { x = x + n }\n".repeat(n))),
            ("parameters", 1500, |_| 0, |n| format!("fn f({}) -> Int {{ return p0 }}\nfn g() -> Int {{ return f({}) }}\n", list(n, |i| format!("p{i}: Int")), list(n, |i| i.to_string()))),
            ("choices", 1500, |_| 0, |n| format!("enum E {{ {} }}\nfn f(e: E) -> Int {{ return match e {{ {} }} }}\n", list(n, |i| format!("C{i}")), list(n, |i| format!("E.C{i} => {i}")))),
            ("choices that are left out", 1500, |_| 1, |n| format!("enum E {{ {} }}\nfn f(e: E) -> Int {{ return match e {{ {} }} }}\n", list(n, |i| format!("C{i}")), list(n / 2, |i| format!("E.C{i} => {i}")))),
            ("enums", 1000, |_| 0, |n| many(n, |i| format!("enum E{i} {{ A, B }}\nfn f{i}() -> E{i} {{ return E{i}.B }}\n"))),
            ("types", 1000, |_| 0, |n| many(n, |i| format!("type T{i} {{ a: Int }}\nfn f{i}() -> T{i} {{ return T{i} {{ a: 1 }} }}\n"))),
            ("fields", 1500, |_| 0, |n| format!("type T {{ {} }}\nfn f() -> T {{ return T {{ {} }} }}\nfn g(t: T) -> [Int] {{ return [{}] }}\n", many(n, |i| format!("c{i}: Int ")), list(n, |i| format!("c{i}: {i}")), list(n, |i| format!("t.c{i}")))),
            ("tables", 400, |_| 0, |n| "table T0 { a: Int }\n".to_string() + &many(n, |i| format!("table T{} {{ to: Id<T{i}> }}\n", i + 1))),
            ("columns", 300, |_| 0, |n| format!("table T {{ {} }}\nfn f() uses db.write {{ db.insert(T {{ {} }}) }}\n", many(n, |i| format!("c{i}: Int ")), list(n, |i| format!("c{i}: {i}")))),
            ("indexes", 400, |_| 0, |n| format!("table T {{ {} }}\n", many(n, |i| format!("c{i}: Int\nindex .c{i}\n")))),
            ("queries", 500, |_| 0, |n| "table T { a: Int unique }\n".to_string() + &many(n, |i| format!("fn f{i}() -> T? uses db.read {{ return db.one(T where .a == {i}) }}\n"))),
            ("settings", 1500, |_| 0, |n| format!("settings {{ {} }}\n{}", many(n, |i| format!("s{i}: Int ")), many(n, |i| format!("fn f{i}() -> Int {{ return settings.s{i} }}\n")))),
            ("services", 500, |_| 0, |n| many(n, |i| format!("service s{i} \"https://a{i}.example.com\"\nfn f{i}() -> Text? uses http.read {{ return s{i}.get(\"/\").text() }}\n"))),
            ("effects", 1000, |_| 0, |n| many(n, |i| format!("fn f{i}() uses log {{ log.info(\"a\") }}\n"))),
            ("routes", 500, |_| 0, |n| many(n, |i| format!("route GET \"/p{i}/{{id: Int min 1 max 9}}\" access public {{ return json(id) }}\n"))),
            ("routes that begin alike", 500, |_| 0, |n| many(n, |i| format!("route GET \"/a/p{i}/{{id: Int min 1 max 9}}\" access public {{ return json(id) }}\n"))),
            ("links", 500, |_| 0, |n| many(n, |i| format!("route GET \"/p{i}\" access public {{ return page(\"a\", <a href=\"/p{}\">x</a>) }}\n", (i + 1) % n))),
            ("links that begin alike", 500, |_| 0, |n| many(n, |i| format!("route GET \"/a/p{i}/{{id: Int min 1 max 9}}\" access public {{ return page(\"a\", <a href=\"/a/p{}/{{id}}\">x</a>) }}\n", (i + 1) % n))),
            ("forms", 300, |_| 0, |n| many(n, |i| format!("route GET \"/g{i}\" access public {{ return page(\"a\", <form method=\"post\" action=\"/x{i}\"><label>A <input name=\"a\" type=\"number\" required></label></form>) }}\nroute POST \"/x{i}\" access public form {{ a: Int min 0 max 9 }} {{ return json(form.a) }}\n"))),
            ("forms from functions", 300, |_| 0, |n| many(n, |i| format!("fn field{i}(v: Text) -> Html {{ return <input name=\"a\" value={{v}}/> }}\nfn all{i}() -> Html {{ return <form method=\"post\" action=\"/x{i}\"><label>A {{field{i}(\"a\")}}</label></form> }}\nroute POST \"/x{i}\" access public form {{ a: Text max 9 }} {{ return json(form.a) }}\n"))),
            ("rows that are loaded and changed", 300, |_| 0, |n| "table T { a: Int b: Int }\n".to_string() + &many(n, |i| format!("fn f{i}(id: Id<T>) uses db.read, db.write {{\nif let t = db.one(T where .id == id lock) {{ let n = t.a + {i} db.update(T where .id == t.id set .a = n) }} }}\n"))),
            ("rows that one function changes", 300, |_| 0, |n| format!("table T {{ a: Int }}\nfn f(id: Id<T>) uses db.read, db.write {{\nif let t = db.one(T where .id == id lock) {{\n{}}} }}\n", many(n, |i| format!("let n{i} = t.a + {i} db.update(T where .id == t.id set .a = n{i})\n")))),
            ("queries that need an index", 400, |n| n, |n| many(n, |i| format!("table T{i} {{ a: Int }}\nfn f{i}() -> Int uses db.read {{ return db.count(T{i} where .a == {i}) }}\n"))),
            ("queries that need the same index", 400, |_| 1, |n| "table T { a: Int }\n".to_string() + &many(n, |i| format!("fn f{i}() -> Int uses db.read {{ return db.count(T where .a == {i}) }}\n"))),
            // An expression has at most 500 of them in a row.
            ("queries with many sides", 60, |_| 0, |n| "table T { a: Int b: Int c: Int index .a index .b }\n".to_string() + &many(20, |k| format!("fn f{k}() -> Int uses db.read {{ return db.count(T where .a == 0{}) }}\n", many(n, |i| format!(" or .c == {i} and .b == {i}"))))),
            ("queries with many choices", 60, |_| 0, |n| "table T { a: Int b: Int c: Int index .a index .b }\n".to_string() + &many(20, |k| format!("fn f{k}() -> Int uses db.read {{ return db.count(T where .a == 0{}) }}\n", many(n, |i| format!(" and (.c == {i} or .b == {i})"))))),
            ("names for rows", 100, |_| 0, |n| "table T { a: Int b: Int index .a }\n".to_string() + &many(n, |i| format!("fn f{i}() -> Int uses db.read {{ let a = T where .a == {i} let b = a where .b != 1 let c = b where .b != 2 return db.count(b) + db.count(c) }}\n"))),
            // Of which one can go by the next, and so on, for 100 of them.
            ("names for rows that build on each other", 99, |n| usize::from(n > 99), |n| format!("table T {{ a: Int b: Int index .a }}\nfn f() uses db.read, log {{ let r0 = T where .a == 1 {} }}\n", many(n, |i| format!("let r{} = r{i} where .b != {i} log.info(\"{{db.count(r{0})}}\")\n", i + 1)))),
            ("questions about a list in questions about a list", 12, |_| 0, |n| format!("fn f(a: [Int]) -> Bool {{ return {}true{} }}\n", many(n, |i| if i % 2 == 0 { "any(".into() } else { "all(".into() }), many(n, |i| format!(" for x{i} in a)")))),
            ("rows that change places", 300, |_| 0, |n| format!("table T {{ a: Int }}\nfn f(x: T, y: T) -> Int {{\nvar a = x\nvar b = y\n{}return a.a }}\n", many(n, |i| format!("if a.a > {i} {{ a = b b = a }}\n")))),
            ("rows that go from function to function", 500, |_| 0, |n| "table T { a: Int }\nfn f0(t: T) -> Int { return t.a }\n".to_string() + &many(n, |i| format!("fn f{}(t: T) -> Int {{ return f{i}(t) + 1 }}\n", i + 1))),
            ("parts of a page that go from function to function", 500, |_| 0, |n| "fn f0(x: Html) -> Html { return <p>{x}</p> }\n".to_string() + &many(n, |i| format!("fn f{}(x: Html) -> Html {{ return <b>{{f{i}(x)}}</b> }}\n", i + 1)) + &format!("fn all() -> Html {{ return <label>A {{f{n}(<input name=\"a\"/>)}}</label> }}\n")),
            ("fields with a label elsewhere", 500, |_| 0, |n| many(n, |i| format!("fn f{i}() -> Html {{ return <input id=\"i{i}\" name=\"a\"/> }}\nroute GET \"/p{i}\" access public {{ return page(\"a\", <p><label for=\"i{i}\">A</label>{{f{i}()}}</p>) }}\n"))),
            ("functions that confirm an address", 300, |n| n, |n| JOIN.to_string()
                + &many(n, |i| format!("fn f{i}(user: SignedIn) -> Bool {{ return user.email == settings.owner }}\nfn g{i}(user: SignedIn) uses db.write {{ if user.confirmed {{ db.update(User where .id == user.id set .confirmed = true) }} }}\n"))),
            ("names for conditions about an address", 300, |_| 1, |n| format!("{JOIN}fn f(user: SignedIn) -> Bool {{\nlet c0 = user.email == settings.owner\n{}return c{n} }}\n", many(n, |i| format!("let c{} = not c{i} and user.confirmed\n", i + 1)))),
            ("functions that look at an address", 300, |_| 1, |n| format!("{JOIN}fn f0(a: Email) -> Bool {{ return a == settings.owner }}\n{}fn all(user: SignedIn) -> Bool {{ return f{n}(user.email) }}\n", many(n, |i| format!("fn f{}(a: Email) -> Bool {{ return not f{i}(a) }}\n", i + 1)))),
            ("functions on the way to an account", 300, |_| 0, |n| format!("{JOIN}fn f0(ok: Bool, id: Id<User>) uses db.write {{ if ok {{ db.update(User any_owner where .id == id set .confirmed = true) }} }}\n{}route POST \"/x\" access signed_in(user) uses db.write {{ f{n}(user.confirmed, user.id) return json(1) }}\n",
                many(n, |i| format!("fn f{}(ok: Bool, id: Id<User>) uses db.write {{ let yes = not ok f{i}(not yes, id) }}\n", i + 1)))),
            // As many rounds as there are roles, and each looks at all that are left.
            ("roles that open the next route", 25, |_| 0, |n| format!("enum Role in any order {{ {} }}\ntable User {{ email: Email unique password: Password role: Role = Role.C0 }}\nroute GET \"/login\" access public {{ return not_found() }}\n{}route POST \"/x\" access signed_in(user) when user.role == Role.C{n} form {{ to: Email }} uses mail {{ mail.send(form.to, \"x\", <p>x</p>) return json(1) }}\n", list(n + 1, |i| format!("C{i}")),
                many(n, |i| format!("route POST \"/r{i}\" access signed_in(user) when user.role == Role.C{i} uses db.write {{ db.update(User where .id == user.id set .role = Role.C{}) return json(1) }}\n", i + 1)))),
            // No more than that are followed out of one function.
            ("functions that look and then take", 100, |n| n.min(100), |n| format!("table Item {{ n: Int = 0 }}\ntable Log {{ item: Id<Item> n: Int = 0 index .item, .n }}\nroute GET \"/login\" access public {{ return not_found() }}\nfn f0(id: Id<Item>, n: Int) {{}}\n{}route POST \"/x/{{id: Id<Item>}}\" access public uses db.read, db.write {{ f{n}(id, 1) return redirect(\"/login\") }}\n", many(n, |i| format!("fn f{}(id: Id<Item>, n: Int) uses db.read, db.write {{ if db.count(Log where .item == id and .n > {i}) > {i} {{ db.insert(Log {{ item: id, n: n }}) }} f{i}(id, n) f{i}(id, n + 1) }}\n", i + 1)))),
            // Each of them has all the locks twice of the one before it.
            ("functions that lock and then look", 16, |_| 0, |n| format!("table Org {{ seats: Int = 5 }}\ntable Team {{ org: Id<Org> taken: Int = 0 }}\ntable Member {{ team: Id<Team> index .team }}\n\
                fn f0(id: Id<Team>) -> Team? uses db.read, db.write {{ let t = db.one(Team where .id == id)? let o = db.one(Org where .id == t.org lock)? if db.count(Member where .team == t.id) >= o.seats {{ return none }} db.update(Team where .id == id set .taken = .taken + 1) return t }}\n{}",
                many(n, |i| format!("fn f{}(id: Id<Team>) -> Team? uses db.read, db.write {{ let _ = f{i}(id) return f{i}(id) }}\n", i + 1)))),
            ("questions before the one that matters", 100, |_| 1, |n| format!("table Item {{ n: Int = 0 }}\ntable Course {{ taken: Int = 0 }}\nroute GET \"/login\" access public {{ return not_found() }}\nroute POST \"/x/{{id: Id<Course>}}/{{item: Id<Item>}}\" access public uses db.read, db.write {{ {}let course = db.one(Course where .id == id)? if course.taken > 5 {{ return redirect(\"/login\") }} db.update(Course where .id == id set .taken = .taken + 1) return redirect(\"/login\") }}\n", many(n, |i| format!("db.one(Item where .id == item and .n > {i})? ")))),
            ("links that let someone in", 100, |_| 0, |n| ASK.to_string() + &many(n, |i| format!("route POST \"/in{i}\" access public form {{ token: Text max 100 }} uses db.write, auth {{ let user = auth.redeem(form.token, \"confirm\")? if not user.confirmed {{ db.update(User where .id == user.id set .confirmed = true) db.update(User where .id == user.id set .password = password.none()) }} auth.sign_in(user) return json(1) }}\n"))),
            ("routes that confirm an address", 100, |_| 0, |n| ASK.to_string() + &many(n, |i| format!("route POST \"/in{i}\" access signed_in(me) form {{ token: Text max 100 }} uses db.write, auth {{ let user = auth.redeem(form.token, \"confirm\")? if user.id != me.id {{ return forbidden() }} db.update(User where .id == user.id set .confirmed = true) return json(1) }}\n"))),
            ("changes of a name before someone signs up", 300, |_| 1, |n| format!("{JOIN}route POST \"/x\" access public form {{ email: Email, password: Secret min 10, n: Int min 0 max 9 }} uses db.write, auth {{\nvar yes = false\nif form.email == settings.owner {{ yes = true }}\n{}return json(db.insert(User {{ email: form.email, password: password.hash(form.password), confirmed: yes }}) != none) }}\n",
                many(n, |i| format!("var v{i} = yes\nif form.n == {} {{ yes = not v{i} }}\n", i % 9)))),
            ("changes of the password that someone signs up with", 75, |_| 1, |n| format!("{JOIN}route POST \"/x\" access public form {{ email: Email, password: Secret min 10, n: Int min 0 max 9 }} uses db.write, auth {{\nvar secret = password.none()\n{}return json(db.insert(User {{ email: form.email, password: secret, confirmed: form.email == settings.owner }}) != none) }}\n",
                many(n, |i| format!("let v{i} = secret\nif form.n == {} {{ secret = v{i} }}\nif form.n == 9 {{ secret = password.hash(form.password) }}\n", i % 9)))),
            ("elements", 2000, |_| 0, |n| format!("fn f() -> Html {{ return <div>{}</div> }}\n", many(n, |i| format!("<p>{i}</p>")))),
            ("values in a page", 2000, |_| 0, |n| format!("fn f(x: Int) -> Html {{ return <div>{}</div> }}\n", "<p>{x}</p>".repeat(n))),
            ("values in a text", 3000, |_| 0, |n| format!("fn f(x: Int) -> Text {{ return \"{}\" }}\n", " {x}".repeat(n))),
            ("letters", 100_000, |_| 0, |n| format!("fn f() -> Text {{ return \"{}\" }}\n", "x".repeat(n))),
            ("items of a list", 3000, |_| 0, |n| format!("fn f() -> [Int] {{ return [{}] }}\n", list(n, |i| i.to_string()))),
            ("fields of JSON", 2000, |_| 0, |n| format!("route GET \"/\" access public {{ return json({{{}}}) }}\n", list(n, |i| format!("\"k{i}\": {i}")))),
            ("patterns", 100, |_| 0, |n| many(n, |i| format!("fn f{i}(t: Text) -> Bool {{ return t.matches(\"a{i}+\") }}\n"))),
            ("styles", 1500, |_| 0, |n| many(n, |i| format!("style \"\"\"\n.c{i} {{ margin: 0 }}\n\"\"\"\n"))),
            ("comments", 5000, |_| 0, |n| "// nothing\n".repeat(n) + "fn f() -> Int { return 1 }\n"),
            ("empty lines", 100_000, |_| 0, |n| "\n".repeat(n) + "fn f() -> Int { return 1 }\n"),
            ("tests", 1000, |_| 0, |n| many(n, |i| format!("test \"t{i}\" {{ assert 1 == 1 }}\n"))),
            ("things that one test asserts", 1000, |_| 0, |n| format!("test \"t\" {{\n{}}}\n", "assert 1 == 1\n".repeat(n))),
            ("functions with one name", 1500, |n| n - 1, |n| "fn f() -> Int { return 1 }\n".repeat(n)),
            ("unknown names", 1000, |n| n, |n| many(n, |i| format!("fn f{i}() -> Int {{ return missing{i} }}\n"))),
            // From here on, there are more than the ones that a name is suggested for.
            ("unknown names in one function", 1000, |n| n, |n| format!("fn f() -> Int {{\n{}return 1 }}\n", many(n, |i| format!("let v{i} = missing{i}\n")))),
            ("unknown functions", 600, |n| n, |n| many(n, |i| format!("fn f{i}() -> Int {{ return missing{i}() }}\n"))),
            ("unknown fields", 600, |n| 2 * n, |n| format!("type T {{ {} }}\nfn f() -> T {{ return T {{ {} }} }}\n", many(n, |i| format!("c{i}: Int ")), list(n, |i| format!("d{i}: {i}")))),
            ("unknown tables", 600, |n| n, |n| format!("table T {{ a: Int }}\n{}", many(n, |i| format!("fn f{i}() uses db.write {{ db.delete(M{i} where true) }}\n")))),
        ];
        // How long this thread has been at work. Unlike a clock, that does not
        // count when others have the processor. The kernel only adds up when a
        // thread rests, or once in a millisecond, and some of this takes less.
        let worked = || {
            std::thread::sleep(std::time::Duration::from_micros(20));
            fs::read_to_string("/proc/thread-self/schedstat").unwrap().split(' ').next().unwrap().parse::<u64>().unwrap()
        };
        let took = |programs: usize, text: &str, wrong: usize, what: &str| {
            let all: Vec<_> = (0..programs).map(|_| Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into())).collect();
            let start = worked();
            // All of it is kept until the end, so that both need as much memory.
            let done: Vec<_> = all.iter().map(|s| {
                let (p, made, found) = analyze(s);
                (s.json(&found), p, made, found)
            }).collect();
            let took = worked() - start;
            done.iter().for_each(|d| assert_eq!(d.3.len(), wrong, "{what}: {:?}", d.3.first()));
            took
        };
        let slow = std::sync::Mutex::new(vec![]);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            while let Some((what, n, wrong, make)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let (one, large) = (make(*n), make(8 * n));
                let (mut few, mut more) = (u64::MAX, u64::MAX);
                // A computer that is busy can make one of the two look slow, but not every time.
                let calm = (0..8).any(|_| {
                    few = few.min(took(8, &one, wrong(*n), what));
                    more = more.min(took(1, &large, wrong(8 * n), what));
                    more < 3 * few
                });
                if !calm {
                    slow.lock().unwrap().push(format!("{what}: {} in one program take {} ms, and {n} in each of 8 take {} ms", 8 * n, more / 1_000_000, few / 1_000_000));
                }
            }
        };
        std::thread::scope(|s| (0..4).for_each(|_| _ = s.spawn(work)));
        let slow = slow.into_inner().unwrap();
        assert!(slow.is_empty(), "\n{}", slow.join("\n"));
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
        for (n, t) in [("logo.png", "a"), ("img/a-1.jpg", "b"), ("img/B-1.JPG", "c"), ("favicon.ico", "d"), (".DS_Store", "e"), (".git/config", "f"), (".well-known/x", "g")] {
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
            (all.iter().map(|d| format!("{} {}", d.code, s.line(d.span.0).rsplit_once("public/").map_or(String::new(), |n| n.1.into())).trim().into()).collect::<Vec<String>>(), made.rust, s.explain(&p).to_string())
        };
        let (codes, rust, said) = check("fn f(n: Int, t: Text) -> Html { return <p><img src=\"/logo.png\" alt=\"\" srcset=\"/logo.png, /img/a-1.jpg 2x\"/><a href=\"/img/a-{n}.jpg\">{b()}</a><a href=\"/{t}/a-1.{t}\">x</a><a href=\"/logo.png?x=1#y\">x</a></p> }
            style \"\"\" a { background: url('/logo.png#x') } \"\"\"
            route GET \"/{any: Text}\" access public { return page(\"x\", <p>{f(1, any)}</p>, PageInfo { image: url.to(\"/logo.png\") }) }");
        assert_eq!(codes, Vec::<String>::new());
        let (logo, small) = (check::version(b"a"), check::version(b"b"));
        for part in [format!("src=\\\"/logo.png?v={logo}\\\""), format!("/logo.png?v={logo}, /img/a-1.jpg?v={small} 2x"), format!("url('/logo.png?v={logo}#x')"), "\"/logo.png?x=1#y".into(), "rel=\\\"icon\\\" href=\\\"/favicon.ico?v=".into(), "\"/.well-known/x\", kind: \"application/octet-stream\"".into(), "\"/img/B-1.JPG\", kind: \"image/jpeg\"".into()] {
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
route POST \"/w\" access public limit 5 per hour body { wish: Wish? } uses db.read { return json(db.count(Shop)) }
route GET \"/go\" access public query Going { let to = url.parse(query.to)? return if query.to == \"\" { moved(\"/go?to=x\") } else { redirect_outside(to) } }
route GET \"/old\" access public { return moved(\"https://example.com/{1}\") }
type Going { to: Text max 9 }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(s.explain(&p).to_string(), "DATA
  Shop
    name: Text, at least 1, at most 20, no duplicates
    lines: [Line], at most 9
    tags: [Text], at most 3, each at least 2, each at most 5, [] unless given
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
    who:   anyone, at most 5 times for each visitor in an hour
    does:  reads Shop
    takes: wish (Wish?)
  GET /go
    who:   anyone
    does:  only shows a page
    takes: to (Text)
  GET /old
    who:   anyone
    does:  only shows a page

COOKIES (kept in the browser of a visitor)
  none

SENDS PEOPLE TO OTHER SITES
  GET /go (a.opl:8)
    redirect_outside(to)
  GET /old (a.opl:9)
    moved(\"https://example.com/{1}\")

CROSSES ACCOUNTS (worth a human look)
  nothing
");
    }

    /// What people see without an account, and what everyone with one does.
    #[test]
    fn explains_who_sees() {
        let text = "table User { email: Email unique password: Password name: Text max 9 admin: Bool = false read .name by everyone }
table Patient { name: Text max 9 ills: Text max 9 }
table Post owned by author { author: Id<User> title: Text max 9 text: Text max 9 = \"\" draft: Text max 9 = \"\" code: Text max 40 unique read .title, .text, .author by everyone read .draft by .code }
table Diary owned by who { who: Id<User> text: Text max 9 }
table Shop { name: Text max 9 till: Int = 0 index .name }
type Line { title: Text by: Text? }
type Whose { who: Id<User> }
fn names() -> [Text] uses db.read { return [p.name for p in db.all(Patient order .id limit 9)] }
fn shown(t: Text) -> Html { return <b>{t}</b> }
route GET \"/in\" access public uses db.read { return json(names()) }
route GET \"/posts\" access public(visitor) uses db.read {
  let mine = db.all(Diary for visitor order .id limit 9)
  let all = db.all(Post for visitor into Line { title: .title, by: .author.name } order .id limit 9)
  return json([mine.len(), all.len()])
}
route GET \"/whose\" access public uses db.read {
  for p in db.all(Post for everyone into Whose { who: .author } order .id limit 9) { return json(p.who) }
  return not_found()
}
route GET \"/draft\" access public query { code: Text max 40 } uses db.read {
  let p = db.one(Post with query.code into Line { title: .draft, by: none } where .code == query.code)?
  return page(p.title, <p>x</p>)
}
route POST \"/lost\" access public form { email: Email } uses db.read, mail {
  if let u = db.one(User any_owner where .email == form.email) { mail.send(u.email, \"a\", <p>{u.name}</p>) }
  return page(\"Sent\", <p>To {form.email} {shown(\"a\")}</p>)
}
route GET \"/shops\" access signed_in(user) uses db.read {
  let s = db.all(Shop order .id limit 9)
  let p = db.all(Patient order .id limit 9)
  return json([s.len(), db.sum(Shop.till), p.len()])
}
route GET \"/body\" access public uses db.read { let body = db.one(Shop where .name == \"a\")? return json(body.name) }
route GET \"/form\" access public uses db.read { if let form = db.one(Shop where .name == \"a\") { return plain_text(form.name) } return not_found() }
route POST \"/new\" access signed_in(user) uses db.write, random { db.insert(Post { author: user.id, title: \"a\", code: random.token() })? return redirect(\"/posts\") }
route GET \"/mine\" access signed_in(user) uses db.read { return json(db.all(Diary for user order .id limit 9)) }
route GET \"/boss\" access signed_in(user) when user.admin uses db.read { return json(db.all(Shop order .id limit 9)) }
route GET \"/staff\" access signed_in(user) when user.name == \"x\" uses db.read { return json(db.all(Shop order .id limit 9)) }
";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, wrong) = analyze(&s);
        assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|d| s.show(d)).collect::<Vec<_>>());
        let said = s.explain(&p).to_string();
        let from = said.find("ANYONE CAN SEE").unwrap();
        assert_eq!(&said[from..said.find("SENDS MAIL").unwrap()], "ANYONE CAN SEE (without an account, worth a human look)
  User
    GET /posts: name
  Patient
    GET /in: name
  Post
    GET /posts: title
    GET /whose: author
    GET /draft: draft, for whoever has the code of a row
  Shop
    GET /body: name
    GET /form: name

EVERY ACCOUNT CAN SEE (of tables that do not say whose their rows are, worth a human look)
  Shop
    GET /shops: till
    GET /staff: till

COOKIES (kept in the browser of a visitor)
  none

");
    }

    /// Who else gets something has to be complete, or nobody asks about it.
    #[test]
    fn explains_guests() {
        let text = "guest pay \"/pay.js\" own address takes Int
guest note \"/note.js\"
route GET \"/a\" access public query { q: Text? max 9 } { return page(\"A\", <form action=\"/a\"><guest is=\"note\" title=\"Note\" name=\"q\" value={query.q ?? \"\"}/><guest is=\"pay\" title=\"Pay\" takes={1}/></form>) }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, _) = analyze(&s);
        let said = s.explain(&p).to_string();
        let part = |name: &str| said.split(name).nth(1).unwrap().split(".js").next().unwrap().to_string();
        assert!(part("/note.js").contains("also gets what is in the field that it fills in"), "{said}");
        assert!(part("/pay.js").contains("open windows and send forms") && !part("/pay.js").contains("the field"), "{said}");
    }

    /// What happens later, or by itself, is also something that a program can do.
    #[test]
    fn explains_programs() {
        let of = |text: &str| {
            let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|d| s.show(d)).collect::<Vec<_>>());
            s.explain(&p)
        };
        let app = |access: &str, program: &str| of(&format!("table User {{ email: Email unique password: Password may_run: Bool = false }}
table Bill owned by owner {{ owner: Id<User> title: Text max 99 }}
settings {{ tool_key: SecretKey }}
program tool \"/bin/tool\" {program}
route GET \"/login\" access public {{ return not_found() }}
route POST \"/bills/{{id: Id<Bill>}}\" access {access} uses db.read, jobs {{ let b = db.one(Bill for user where .id == id)? go(b.id) return json(1) }}
route POST \"/stop\" access signed_in(user) uses db.read, jobs {{ if let b = db.one(Bill for user where .title == \"x\") {{ jobs.start(stop(b.id)) }} return json(1) }}
fn go(id: Id<Bill>) uses jobs {{ jobs.start(begin(id)) }}
job begin(id: Id<Bill>) uses programs {{ tool.start(id, [\"--print\"], heard, ended) }}
job stop(id: Id<Bill>) uses programs {{ tool.stop(id) }}
job heard(id: Id<Bill>, part: Int, lines: [Text]) uses log {{ log.info(\"{{id}} {{part}} {{lines.len()}}\") }}
job ended(id: Id<Bill>, how: Ended) uses log {{ log.info(\"{{id}} {{how.why()}}\") }}"));
        let old = app("signed_in(user) when user.may_run", "{ \"KEY\": \"{settings.tool_key}\" } max 90 minutes");
        let text = old.to_string();
        let part = text.split("\nSTARTS PROGRAMS").nth(1).unwrap().split("\n\n").next().unwrap();
        assert_eq!(part, " (on the server, where each can do all that its user there can)
  tool: /bin/tool
    for at most 90 minutes, and 10 minutes without a word
    gets in its environment KEY: \"{settings.tool_key}\"
    job begin (a.opl:9)
      tool.start(id, [\"--print\"], heard, ended)
    job stop (a.opl:10)
      tool.stop(id)
    POST /bills/{id: Id<Bill>} can get it started, for signed-in users when user.may_run");
        assert!(text.contains("the program tool, from job begin (a.opl:9), starts it at the end") && text.contains("used by program tool, which can do with it what it likes"), "{text}");
        // A service gives its token, and it can go on.
        let text = of("table User { email: Email unique password: Password }
table Bill owned by owner { owner: Id<User> title: Text max 99 }
settings { hub_key: SecretKey }
service hub \"https://hub.example.com\"
type Access { token: SecretKey }
fn asks(t: Text) -> SecretKey? uses http.write { return hub.post(\"/token\", {\"for\": t}).read(Access)?.token }
fn token(id: Id<Bill>) -> SecretKey? uses db.read, http.write { return asks(db.one(Bill any_owner where .id == id)?.title) }
program tool \"/bin/tool\" { \"HUB_TOKEN\": token } again 2 times
route GET \"/login\" access public { return not_found() }
route POST \"/go/{id: Id<Bill>}\" access signed_in(user) uses db.read, jobs { let b = db.one(Bill for user where .id == id)? jobs.start(begin(b.id)) return json(1) }
job begin(id: Id<Bill>) uses programs { tool.start(id, [], heard, ended) }
job heard(id: Id<Bill>, part: Int, lines: [Text]) uses log { log.info(\"{id} {part} {lines.len()}\") }
job ended(id: Id<Bill>, how: Ended) uses programs { if tool.again(how, id, [\"--resume\"], heard, ended) { return } }").to_string();
        let tool = text.split("  tool: /bin/tool\n").nth(1).unwrap().split("\n\n").next().unwrap();
        for says in ["HUB_TOKEN: what `token` gives just before each start", "`token` asks hub for it", "when its server stops, a job can start it again, at most 2 times", "tool.again(how, id, [\"--resume\"], heard, ended)"] {
            assert!(tool.contains(says), "{says}: {tool}");
        }
        // What a program tells a job leads on from there, to another program and to mail.
        let text = of("table User { email: Email unique password: Password }
table Bill owned by owner { owner: Id<User> title: Text max 99 }
settings { to: Email }
program one \"/bin/one\"
program two \"/bin/two\"
route GET \"/login\" access public { return not_found() }
route POST \"/go/{id: Id<Bill>}\" access signed_in(user) uses db.read, jobs { let b = db.one(Bill for user where .id == id)? jobs.start(begin(b.id)) return json(1) }
job begin(id: Id<Bill>) uses programs { one.start(id, [], heard, next) }
job next(id: Id<Bill>, how: Ended) uses programs { if how.ok() { two.start(id, [], heard, last) } }
job heard(id: Id<Bill>, part: Int, lines: [Text]) uses log { log.info(\"{id} {part} {lines.len()}\") }
job last(id: Id<Bill>, how: Ended) uses mail { mail.send(settings.to, how.why(), <p>{id}</p>) }").to_string();
        let two = text.split("  two: /bin/two\n").nth(1).unwrap().split("\n\n").next().unwrap();
        assert!(two.contains("POST /go/{id: Id<Bill>} can get it started, for signed-in users"), "{two}");
        let route = text.split("POST /go/").nth(1).unwrap().split("\n\n").next().unwrap();
        assert!(route.contains("leads to"), "{route}");
        let new = app("signed_in(user)", "{ \"KEY\": \"{settings.tool_key}\" } max 2 hours");
        let changed = explain::changes(&old, &new).to_string();
        assert!(changed.contains("can get it started, for signed-in users\n") && changed.contains("for at most 2 hours"), "{changed}");
    }
    #[test]
    fn explains_jobs() {
        let of = |text: &str| {
            let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|d| s.show(d)).collect::<Vec<_>>());
            s.explain(&p)
        };
        let old = "table User { email: Email unique password: Password }
table Bill owned by owner { owner: Id<User> title: Text max 99 paid: Bool = false }
service bank \"https://bank.example\" { \"x-app\": \"bills\" }
route GET \"/login\" access public { return not_found() }
route POST \"/bills/{id: Id<Bill>}\" access signed_in(user) uses db.read, jobs, clock {
  let b = db.one(Bill for user where .id == id)?
  jobs.start(pay(b.id))
  jobs.start(remind(user, b.title), time.now().plus_days(1))
  return json(1)
}
job pay(id: Id<Bill>) uses db.write, http.write, jobs {
  if not bank.post(\"/pay\", {\"bill\": \"{id}\"}).ok() { return try_later(\"no\") }
  db.update(Bill any_owner where .id == id set .paid = true)
  thank(id)
}
fn thank(id: Id<Bill>) uses jobs { jobs.start(tell(id)) }
job tell(id: Id<Bill>) uses db.read, mail {
  let b = db.one(Bill any_owner where .id == id)?
  mail.send(db.one(User any_owner where .id == b.owner)?.email, \"Paid\", <p>{b.title}</p>)
}
job remind(me: SignedIn, title: Text) uses mail { mail.send(me.email, \"Remember\", <p>{title}</p>) }
job nightly every day at time_of_day(\"03:00\") in zone(\"UTC\") uses db.read, mail {
  for u in db.all(User any_owner order .id limit 9) { mail.send(u.email, \"Hi\", <p>Hi</p>) }
}
job never { return }
";
        let said = of(old).to_string();
        assert_eq!(said[..said.find("\nCROSSES").unwrap()].split_once("PAGES AND ACTIONS\n").unwrap().1, "  GET /login
    who:   anyone
    does:  only shows a page
  POST /bills/{id: Id<Bill>}
    who:   signed-in users
    does:  reads Bill, starts the jobs pay and remind, leads to mail (at most 100 for each person in 5 minutes, and 10 to each address), reads the time

JOBS (work that nobody waits for)
  pay
    POST /bills/{id: Id<Bill>} (a.opl:7) starts it
    does:  changes Bill, starts the job tell, leads to mail, which counts for whoever started it, sends to other services
    takes: id (Id<Bill>)
  tell
    function thank (a.opl:16) starts it
    does:  reads Bill and User, sends mail, which counts for whoever started it
    takes: id (Id<Bill>)
  remind
    POST /bills/{id: Id<Bill>} (a.opl:8) starts it, not before `time.now().plus_days(1)`
    does:  sends mail, which counts for whoever started it
    takes: me (whoever started it), title (Text)
  nightly
    when:  every day at time_of_day(\"03:00\") in zone(\"UTC\")
    does:  reads User, sends any number of mails
  never
    when:  never, because nothing starts it
    does:  nothing that anyone sees

OTHER SERVICES
  bank: \"https://bank.example\"
    every call says x-app: \"bills\"
    job pay (a.opl:12)
      bank.post(\"/pay\", {\"bill\": \"{id}\"})

COOKIES (kept in the browser of a visitor)
  none

SENDS MAIL
  job tell (a.opl:19)
    mail.send(db.one(User any_owner where .id == b.owner)?.email, \"Paid\", <p>{b.title}</p>)
  job remind (a.opl:21)
    mail.send(me.email, \"Remember\", <p>{title}</p>)
  job nightly (a.opl:23)
    mail.send(u.email, \"Hi\", <p>Hi</p>)
");
        let new = old.replace("\"03:00\"", "\"04:00\"").replace("job never { return }", "job never(again: Bool) uses db.write { if again { db.delete(Bill any_owner where .paid) } }")
            .replace("  thank(id)\n", "  db.delete(Bill any_owner where .id == id and .paid)\n").replace("jobs.start(remind(user, b.title), time.now().plus_days(1))", "jobs.start(never(true))")
            .replace(" uses db.read, jobs, clock", " uses db.read, jobs").replace("http.write, jobs {", "http.write {");
        assert_eq!(explain::changes(&of(old), &of(&new)), "PAGES AND ACTIONS
  changed: POST /bills/{id: Id<Bill>}
    does:  reads Bill, starts the jobs never and pay
      was: reads Bill, starts the jobs pay and remind, leads to mail (at most 100 for each person in 5 minutes, and 10 to each address), reads the time

JOBS (work that nobody waits for)
  changed: pay
    does:  changes Bill, deletes Bill, sends to other services
      was: changes Bill, starts the job tell, leads to mail, which counts for whoever started it, sends to other services
  changed: remind
    new: when:  never, because nothing starts it
    gone: POST /bills/{id: Id<Bill>} starts it, not before `time.now().plus_days(1)`
  changed: nightly
    when:  every day at time_of_day(\"04:00\") in zone(\"UTC\")
      was: every day at time_of_day(\"03:00\") in zone(\"UTC\")
  changed: never
    new: POST /bills/{id: Id<Bill>} (a.opl:8) starts it
    does:  deletes Bill
      was: nothing that anyone sees
    new: takes: again (Bool)
    gone: when:  never, because nothing starts it

CROSSES ACCOUNTS (worth a human look)
  changed: job pay
    new: db.delete(Bill any_owner where .id == id and .paid) (a.opl:14)
  new: job never
    db.delete(Bill any_owner where .paid) (a.opl:25)

OTHER CODE
  changed: POST /bills/{id: Id<Bill>} (a.opl:5), see also above
  changed: job pay (a.opl:11), see also above
  changed: job nightly (a.opl:22), see also above
  changed: job never (a.opl:25), see also above
");
    }

    /// Each query loads what its own table is asked for, and not what another one has under
    /// the same name.
    #[test]
    fn loads_only_the_columns_of_its_own_table() {
        let text = "table Author { name: Text max 50 bio: Text }
            table Note { title: Text max 50 name: Text max 50 bio: Text }
            type Card { bio: Text }
            fn named(a: Author) -> Text { return a.name }
            fn f(id: Id<Author>, n: Id<Note>, c: Card) -> Text? uses db.read {
                let a = db.one(Author where .id == id)?
                let b = db.one(Note where .id == n)?
                return \"{named(a)} {b.title} {c.bio}\"
            }
            route GET \"/{a: Id<Author>}/{n: Id<Note>}\" access public uses db.read {
                return page(\"x\", <p>{f(a, n, Card { bio: \"x\" }) ?? \"\"}</p>)
            }";
        let source = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (_, made, wrong) = analyze(&source);
        assert!(wrong.is_empty(), "{}", wrong.iter().map(|d| source.show(d)).collect::<String>());
        let sql = |t: &str| made.rust.lines().find(|l| l.starts_with("static Q") && l.contains(&format!("FROM \\\"{t}\\\""))).unwrap().to_string();
        let (author, note) = (sql("author"), sql("note"));
        assert!(author.contains("name") && !author.contains("bio"), "{author}");
        assert!(note.contains("title") && !note.contains("name\\") && !note.contains("bio"), "{note}");
    }

    /// What open pages follow, and what makes them ask again. What nobody can tell from the
    /// query has to be everything.
    #[test]
    fn knows_what_a_query_looks_at_and_changes() {
        let tables = "table Topic { name: Text }
            table Room { name: Text }
            table Message { room: Id<Room> cascade topic: Id<Topic> text: Text pinned: Bool = false index .room, .id }
            table Post { slug: Text max 50 unique title: Text views: Int = 0 }
            fn seen(id: Id<Room>) -> Html uses db.read { return <main live id=\"a\">{db.count(Room where .id == id)}</main> }";
        let made = |body: &str, uses: &str| {
            let text = format!("{tables} fn f(id: Id<Room>, n: Int, t: Text, who: Id<Topic>, p: Id<Post>, m: Id<Message>) uses {uses} {{ {body} }}");
            let source = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (_, made, mut wrong) = analyze(&source);
            // Whether that is slow does not matter here.
            wrong.retain(|d| d.code != "OP406");
            assert!(wrong.is_empty(), "{body}: {}", wrong.iter().map(|d| source.show(d)).collect::<String>());
            let rust = made.rust;
            let query = rust.lines().rfind(|l| l.starts_with("static Q")).unwrap_or_else(|| panic!("{body}: no query")).to_string();
            let follows = rust.lines().find(|l| l.starts_with("const FOLLOWS: ")).unwrap().to_string();
            // By their names: `message(text rows room=1)`.
            let table = |n: usize| follows.split("Follow { name: ").nth(n + 1).unwrap().to_string();
            let list = |t: &str, what: &str| t.split_once(what).unwrap().1.split(']').next().unwrap().split(", ").map(|c| c.trim_matches('"').to_string()).collect::<Vec<_>>();
            let one = |all: &str, writes: bool| all.split(" { table: ").skip(1).map(|r| {
                let t = table(r.split(',').next().unwrap().parse().unwrap());
                let cols = u64::from_str_radix(r.split_once("cols: 0x").unwrap().1.split(',').next().unwrap(), 16).unwrap();
                let mut says: Vec<String> = if cols == u64::MAX { vec!["all".into()] } else { list(&t, "cols: &[").into_iter().enumerate().filter(|(i, _)| cols >> i & 1 == 1).map(|c| c.1).collect() };
                says.extend((cols != u64::MAX && cols >> 63 == 1).then(|| "rows".into()));
                let keys = list(&t, "keys: &[");
                if writes {
                    let all = r.split_once("Keys(").unwrap().1.split(')').next().unwrap().split(", ").map(str::to_string).collect::<Vec<_>>();
                    says.extend(keys.iter().zip(all).filter(|k| k.1 != "0").map(|(k, n)| format!("{k}={n}")));
                } else if let Some((n, v)) = r.split_once("Some((").and_then(|k| k.1.split(')').next()?.split_once(", ")) {
                    says.push(format!("{}={v}", keys[n.parse::<usize>().unwrap()]));
                }
                format!("{}({})", t[1..].split('"').next().unwrap(), says.join(" "))
            }).collect::<Vec<_>>().join(" ");
            let (reads, writes) = query.split_once(", reads: ").unwrap().1.split_once(", writes: ").unwrap();
            (one(reads, false), one(writes, true))
        };
        // These are there so that queries find rows by them.
        let by = "let _k = [db.count(Message where .room == id), db.count(Message where .id == m), db.count(Post where .slug == t), db.count(Post where .id == p)]";
        let mut wrong = vec![];
        for (body, want) in [
            ("let _x = db.count(Message where .room == id)", "message(room rows room=1)"),
            ("let _x = db.count(Message where .room == id and .text == t)", "message(room text rows room=1)"),
            ("let _x = db.count(Message where .room == id or .text == t)", "message(room text rows)"),
            ("let _x = db.count(Message where not (.room == id))", "message(room rows)"),
            ("let _x = db.count(Message where .room != id)", "message(room rows)"),
            ("let _x = db.count(Message where .topic == who)", "message(topic rows topic=1)"),
            ("let _x = db.count(Message where .id == m)", "message(rows id=1)"),
            ("let _x = db.count(Post where .slug == t)", "post(slug rows slug=1)"),
            // Nothing finds rows by a title, so that is no key.
            ("let _x = db.count(Post where .title == t)", "post(title rows)"),
            ("let _x = db.count(Post where .slug contains t)", "post(slug rows)"),
            // Of the room, only its name, and not which rooms there are.
            ("let _x = db.count(Message where .room.name == t)", "message(room rows) room(name)"),
            ("let _x = db.sum(Post .views where true)", "post(views rows)"),
        ] {
            let is = made(body, "db.read").0;
            if is != want {
                wrong.push(format!("{body}: {is}, and not {want}"));
            }
        }
        for (body, want) in [
            ("db.insert(Message { room: id, topic: who, text: t })", "message(rows room=1)"),
            ("let _x = db.insert(Message { room: id, topic: who, text: t }).id", "message(rows id=255 room=1)"),
            ("db.update(Message where .id == m set .text = t)", "message(text id=2)"),
            ("db.update(Message where .room == id set .pinned = true)", "message(pinned room=2)"),
            // It was in another room before that.
            ("db.update(Message where .id == m set .room = id)", "message(room id=2)"),
            ("db.update(Message where .room == id set .room = id)", "message(room)"),
            ("db.update(Post where .id == p set .views = .views + 1, .title = t)", "post(title views id=3)"),
            ("db.delete(Message where .id == m)", "message(all id=1)"),
            ("db.delete(Message where .room == id)", "message(all room=1)"),
            ("db.delete(Message where .room == id or .id == m)", "message(all)"),
            // Its messages go too.
            ("db.delete(Room where .id == id)", "room(all id=1) message(all)"),
        ] {
            let is = made(&format!("{by} {body}"), "db.read, db.write").1;
            if is != want {
                wrong.push(format!("{body}: {is}, and not {want}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Only what is the same for everyone may be given to someone else.
    #[test]
    fn knows_what_can_be_kept() {
        let text = "settings { shop_db: SecretKey link_key: SecretKey }
database shop mysql settings.shop_db
table User { email: Email unique password: Password name: Text max 9 = \"\" read .name by everyone }
table Post owned by who { who: Id<User> title: Text max 99 photo: File? read by everyone }
table Tag { name: Text max 9 }
table Offer { name: Text max 9 until: Time index .until read by everyone where .until > time.now() }
table Old existing \"old\" { name: Text max 9 }
table Far existing \"far\" in shop { name: Text max 9 }
fn posts() -> [Text] uses db.read { return [p.title for p in db.all(Post for everyone order .id limit 9)] }
fn old() -> Int uses db.read { return db.count(Old) }
fn offers() -> Int uses db.read { return db.count(Offer for everyone) }
service bank \"https://bank.example\" {}
route GET \"/login\" access public { return page(\"In\", <p>In</p>) }
route GET \"/direct\" access public uses db.read { return json(db.count(Tag)) }
route GET \"/inside\" access public uses db.read { return json(posts()) }
route GET \"/visitor\" access public(visitor) uses db.read { return page(\"x\", <p>{posts().len()} {if let v = visitor { v.email } else { \"nobody\" }}</p>) }
route GET \"/way\" access public uses db.read { return json([p.title for p in db.all(Post for everyone where .who.name != \"\" order .id limit 9)]) }
route GET \"/mine\" access signed_in(user) uses db.read { return json(db.count(Post for user)) }
route POST \"/add\" access public uses db.read { return json(db.count(Tag)) }
route GET \"/time\" access public uses db.read, clock { return json([time.now().iso(), \"{db.count(Tag)}\"]) }
route GET \"/offers\" access public uses db.read { return json([o.name for o in db.all(Offer for everyone order .id limit 9)]) }
route GET \"/offers/number\" access public uses db.read { return json(offers()) }
route GET \"/random\" access public uses db.read, random { return json([random.token(), \"{db.count(Tag)}\"]) }
route GET \"/asked\" access public uses db.read, request { return json([request.header(\"x-a\") ?? \"\", \"{db.count(Tag)}\"]) }
route GET \"/log\" access public uses db.read, log { log.info(\"x\") return json(db.count(Tag)) }
route GET \"/secret\" access public uses db.read, secrets { return json([settings.link_key.sign(\"a\"), \"{db.count(Tag)}\"]) }
route GET \"/bank\" access public uses db.read, http.read { return json([\"{bank.get(\"/a\").status()}\", \"{db.count(Tag)}\"]) }
route GET \"/old\" access public uses db.read { return json(old() + db.count(Tag)) }
route GET \"/far\" access public uses db.read { return json(db.count(Far)) }
route GET \"/photo/{id: Id<Post>}\" access public uses db.read { return file(db.one(Post for everyone where .id == id)?.photo?) }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, made, wrong) = analyze(&s);
        assert!(wrong.is_empty(), "{}", wrong.iter().map(|d| s.show(d)).collect::<String>());
        let said = s.explain(&p).to_string();
        let of = |path: &str| {
            let (_, rest) = said.split_once(&format!(" {path}\n")).unwrap();
            rest.lines().take_while(|l| l.starts_with("    ")).find_map(|l| l.trim().strip_prefix("kept:  ")).unwrap_or("").to_string()
        };
        let until = |t: &str| format!("for everyone who asks the same, until something in {t} changes");
        for (path, is) in [
            ("/login", String::new()), ("/mine", String::new()), ("/add", String::new()),
            ("/direct", until("Tag")), ("/inside", until("Post")), ("/visitor", until("Post")), ("/way", until("Post or User")),
            ("/time", "no, because it reads the time".into()), ("/offers", "no, because it reads the time".into()), ("/offers/number", "no, because it reads the time".into()), ("/random", "no, because it makes random tokens".into()),
            ("/asked", "no, because it reads what the browser says".into()), ("/log", "no, because it writes to the log".into()),
            ("/secret", "no, because it uses secret keys".into()), ("/bank", "no, because it asks other services".into()),
            ("/old", "no, because another program takes care of what it reads".into()), ("/far", "no, because another program takes care of what it reads".into()),
            ("/photo/{id: Id<Post>}", "no, because it answers with a file".into()),
        ] {
            assert_eq!(of(path), is, "{path}");
            // What it says is also what the server does.
            let i = p.routes.iter().position(|r| r.path == path).unwrap();
            assert!(made.rust.contains(&format!("const KEEP_{i}: bool = {};", is.starts_with("for"))), "{path}");
        }
    }
    /// What another version can do, for a person who does not read code. Neither does
    /// it say anything about what only moved.
    #[test]
    fn compares_versions() {
        let of = |text: &str, file: &str| {
            let s = Source::new(text.into(), vec![(file.into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|d| s.show(d)).collect::<Vec<_>>());
            s.explain(&p)
        };
        let old = "settings { limit: Int = 5 }
enum Status { Draft then Sent, Sent then Paid, Paid }
table User { email: Email unique password: Password }
table Bill owned by owner { owner: Id<User> title: Text max 99 status: Status = Status.Draft old: Text = \"\" }
table Gone { n: Int }
route GET \"/login\" access public { return not_found() }
route GET \"/bills\" access signed_in(user) uses db.read { return json(db.all(Bill for user order .id limit 9)) }
route POST \"/bills/{id: Id<Bill>}/send\" access signed_in(user) uses db.write, mail {
  mail.send(user.email, \"a\", <p>a</p>)
  return json(db.update(Bill for user where .id == id set .status = Status.Sent))
}
route GET \"/old\" access public uses db.read { return json(db.count(Gone)) }
fn price(n: Int) -> Int { return n * 2 }
test \"twice\" { assert price(1) == 2 }
test \"never less\" { assert price(0) == 0 }
";
        assert_eq!(explain::changes(&of(old, "a.opl"), &of(old, "a.opl")), "Nothing is different.\n");
        let moved = format!("// More.\n{}", old.replace("n * 2 }", "n *\n    2 // twice\n}"));
        assert_eq!(explain::changes(&of(old, "a.opl"), &of(&moved, "b.opl")), "Nothing is different.\n");
        assert_eq!(explain::changes(&of(old, "a.opl"), &of(&old.replace("n * 2", "n + n"), "a.opl")), "Nothing that `explain` says is different, only code.\n\nOTHER CODE\n  changed: function price (a.opl:13)\n");
        let new = old.replace("limit: Int = 5", "limit: Int = 50").replace("Sent then Paid, Paid", "Sent then Paid or Draft, Paid then Draft").replace("old: Text = \"\"", "note: Text max 5 = \"\" read by everyone where .title == \"x\" index .title")
            .replace("\"/bills\" access signed_in(user) uses db.read { return json(db.all(Bill for user", "\"/bills\" access public uses db.read { if db.count(User any_owner) > 9 { return json(1) } return json(db.all(Bill for everyone")
            .replace("  mail.send(user.email, \"a\", <p>a</p>)\n", "").replace(", mail {", " {").replace("Status.Sent)", "Status.Paid)").replace("table Gone { n: Int }\n", "").replace("route GET \"/old\" access public uses db.read { return json(db.count(Gone)) }\n", "")
            .replace("test \"never less\" { assert price(0) == 0 }\n", "fn less(n: Int) -> Int { return n - 1 }\ntest \"less\" { assert less(1) == 0 }\n");
        assert_eq!(explain::changes(&of(old, "a.opl"), &of(&new, "a.opl")), "DATA
  changed: Bill (each belongs to its `owner`)
    new: note: Text, at most 5, \"\" unless given
    gone: old: Text, \"\" unless given
  gone: Gone

WHAT CAN BECOME WHAT
  changed: Bill.status
    Sent: can become Paid or Draft
      was: can become Paid
    Paid: can become Draft
      was: stays that
    new: POST /bills/{id: Id<Bill>}/send (a.opl:8) sets `Status.Paid`
    gone: POST /bills/{id: Id<Bill>}/send sets `Status.Sent`

PAGES AND ACTIONS
  changed: GET /bills
    who:   anyone
      was: signed-in users
    does:  reads Bill and User
      was: reads Bill
    new: kept:  for everyone who asks the same, until something in Bill or User changes
  changed: POST /bills/{id: Id<Bill>}/send
    does:  changes Bill
      was: changes Bill, sends mail (at most 100 for each person in 5 minutes, and 10 to each address)
  gone: GET /old

ANYONE CAN SEE (without an account, worth a human look)
  new: Bill
    GET /bills: owner, title, status, note

SETTINGS OF THE SERVER
  changed: APP_LIMIT: Int, 50 if not set
    was: APP_LIMIT: Int, 5 if not set

SENDS MAIL
  gone: POST /bills/{id: Id<Bill>}/send

WHO ELSE MAY DO WHAT (worth a human look)
  new: Bill
    everyone, also without an account, may read it, if `.title == \"x\"` (a.opl:4)

CROSSES ACCOUNTS (worth a human look)
  new: GET /bills
    db.count(User any_owner) (a.opl:6)

OTHER CODE
  changed: settings (a.opl:1), see also above
  changed: enum Status (a.opl:2)
  changed: table Bill (a.opl:4), see also above
  changed: GET /bills (a.opl:6), see also above
  changed: POST /bills/{id: Id<Bill>}/send (a.opl:7), see also above
  new: function less (a.opl:12)
  new: test \"less\" (a.opl:13)
  gone: test \"never less\"
");
        // Two calls in one place stay apart, each with where it is.
        let two = old.replace("  mail.send(user.email, \"a\", <p>a</p>)\n", "  mail.send(user.email, \"a\", <p>a</p>)\n  mail.send(user.email, \"b\", <p>b</p>)\n");
        assert_eq!(explain::changes(&of(old, "a.opl"), &of(&two, "a.opl")), "SENDS MAIL
  changed: POST /bills/{id: Id<Bill>}/send
    new: mail.send(user.email, \"b\", <p>b</p>) (a.opl:10)

OTHER CODE
  changed: POST /bills/{id: Id<Bill>}/send (a.opl:8), see also above
");
    }

    /// What is said about a part of something does not hide that the rest is different too.
    #[test]
    fn tells_all_that_changed() {
        let of = |text: &str| {
            let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|d| s.show(d)).collect::<Vec<_>>());
            s.explain(&p)
        };
        let old = "settings { office: Email = \"a@example.com\" limit: Int = 5 }
table User { email: Email unique password: Password trusted: Bool = false }
table Paper owned by owner { owner: Id<User> cascade title: Text max 80 = \"\" public: Bool = false made: Time = now read by everyone where .public }
route GET \"/login\" access public { return not_found() }
route GET \"/p/{id: Id<Paper>}\" access signed_in(user) uses db.read {
  let p = db.one(Paper for user where .id == id)?
  if p.title == \"\" and p.owner != user.id { return forbidden() }
  return json(p.title)
}
";
        let said = of(old).to_string();
        assert!(said.contains("
  Paper (each belongs to its `owner`)
    owner: Id<User>, deleted together
    title: Text, at most 80, \"\" unless given
    public: Bool, false unless given
    made: Time, now unless given
"), "{said}");
        // The guard is gone, and so is the reason to say that nothing else is different.
        let new = old.replace("  if p.title == \"\" and p.owner != user.id { return forbidden() }\n", "  log.info(\"shown\")\n").replace("uses db.read {", "uses db.read, log {")
            .replace("public: Bool = false", "public: Bool = true note: Text max 9 = \"\"").replace("trusted: Bool = false", "trusted: Bool = true")
            .replace("\"a@example.com\" limit: Int = 5", "\"b@example.com\" limit: Int = 5");
        assert_eq!(explain::changes(&of(old), &of(&new)), "DATA
  changed: User
    trusted: Bool, true unless given
      was: Bool, false unless given
  changed: Paper (each belongs to its `owner`)
    public: Bool, true unless given
      was: Bool, false unless given
    new: note: Text, at most 9, \"\" unless given

PAGES AND ACTIONS
  changed: GET /p/{id: Id<Paper>}
    does:  reads Paper, writes to the log
      was: reads Paper

SETTINGS OF THE SERVER
  changed: APP_OFFICE: Email, \"b@example.com\" if not set
    was: APP_OFFICE: Email, \"a@example.com\" if not set

OTHER CODE
  changed: settings (a.opl:1), see also above
  changed: table User (a.opl:2), see also above
  changed: table Paper (a.opl:3), see also above
  changed: GET /p/{id: Id<Paper>} (a.opl:5), see also above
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
        let said = s.explain(&p).to_string();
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

COOKIES (kept in the browser of a visitor)
  none

CROSSES"), "{said}");
    }

    /// Who else may do what, for a person who looks whether that is what they want.
    #[test]
    fn explains_sharing() {
        let text = "table User { email: Email unique password: Password }
table Paper owned by owner { owner: Id<User> cascade title: Text max 99 text: Text max 99 kind: Text max 9 public: Bool = false
  read by everyone where .public
  read by Share.person
  change .title, .text, .kind by Share.person where .can_edit and .until > time.now()
  change .kind by signed_in }
table Share owned by paper { paper: Id<Paper> cascade person: Id<User> cascade can_edit: Bool = false until: Time = now unique .paper, .person
  read, delete by .person }
table Remark owned by author { paper: Id<Paper> cascade author: Id<User> cascade body: Text max 99
  read by .paper delete by .paper to change .title, .text }
table Team { name: Text max 9
  change .name by Member.person where .admin }
table Member owned by team { team: Id<Team> cascade person: Id<User> cascade admin: Bool = false unique .team, .person
  read by Member.person
  add, delete by Member.person where .admin }
table Line { team: Id<Team> cascade text: Text max 9
  read, delete by .team }
table Only owned by who { who: Id<User> }
table Fan owned by team { team: Id<Team> cascade person: Id<User> cascade
  add, delete by .person }
table News owned by team { team: Id<Team> cascade text: Text max 9
  read by Fan.person }
table Photo owned by owner { owner: Id<User> cascade
  read by Friend.friend }
table Friend owned by me { me: Id<User> cascade friend: Id<User> cascade }
table Frame owned by photo { photo: Id<Photo> cascade
  read by Friend.friend }
table Message { sender: Id<User> to: Id<User>
  read by .to }
table Club { name: Text max 9 open: Bool = false
  read by everyone where .open
  change .name, .open by Seat.person where .yes }
table Seat owned by club { club: Id<Club> cascade person: Id<User> cascade yes: Bool = false
  read by Seat.person
  add by Seat.person where .yes
  change .yes by .person where not .yes }
table Buddy owned by me { of: Id<User> cascade me: Id<User> cascade
  read by Buddy.of }
table Page owned by author { author: Id<User> cascade helper: Id<User>? team: Id<Team> cascade n: Int = 0
  change .n, .team by .helper
  delete by Member.person }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = s.explain(&p).to_string();
        for whose in ["\n  Paper (each belongs to its `owner`)\n", "\n  Share (each belongs to whoever has its `paper`)\n", "\n  Team\n"] {
            assert!(said.contains(whose), "{said}");
        }
        assert!(said.ends_with("
WHO ELSE MAY DO WHAT (worth a human look)
  Paper
    everyone, also without an account, may read it, if `.public` (a.opl:3)
    whoever is in `Share.person` for it may read it (a.opl:4)
    whoever is in `Share.person` for it may change its `title`, `text` and `kind`, if `.can_edit and .until > time.now()` there (a.opl:5)
    everyone with an account may change its `kind`, and then also read it (a.opl:6)
  Share
    the person in its `person` may read it and delete it (a.opl:8)
  Remark
    whoever may read its `paper` may read it (a.opl:10)
    whoever may change the `title` and `text` of its `paper` may delete it, and then also read it (a.opl:10)
  Team
    whoever is in `Member.person` for it may change its `name`, if `.admin` there, and then also read it (a.opl:12)
    every route may add one (a.opl:11)
  Member
    whoever is in `Member.person` for its `team` may read it (a.opl:14)
    whoever is in `Member.person` for its `team` may add one and delete it, if `.admin` there (a.opl:15)
  Line
    whoever may read its `team` may read it (a.opl:17)
    whoever may change its `team` may delete it (a.opl:17)
    nobody may add one (a.opl:16)
  Fan
    the person in its `person` may add one and delete it, and then also read it. So people can let themselves in (a.opl:20)
  News
    whoever is in `Fan.person` for its `team` may read it (a.opl:22)
  Photo
    whoever is in `Friend.friend` for its `owner` may read it (a.opl:24)
  Frame
    whoever is in `Friend.friend` for the same `me` may read it (a.opl:27)
  Message
    the person in its `to` may read it (a.opl:29)
    nobody may add one (a.opl:28)
  Club
    everyone, also without an account, may read it, if `.open` (a.opl:31)
    whoever is in `Seat.person` for it may change its `name` and `open`, if `.yes` there, and then also read it. So they can change who may do what (a.opl:32)
    every route may add one (a.opl:30)
  Seat
    whoever is in `Seat.person` for its `club` may read it (a.opl:34)
    whoever is in `Seat.person` for its `club` may add one, if `.yes` there (a.opl:35)
    the person in its `person` may change its `yes`, if `not .yes`, and then also read it. So they can change who may do what (a.opl:36)
  Buddy
    whoever is in `Buddy.of` for its `me` may read it (a.opl:38)
  Page
    the person in its `helper` may change its `n` and `team`, and then also read it. So they can change who may do what (a.opl:40)
    whoever is in `Member.person` for its `team` may delete it, and then also read it (a.opl:41)

CROSSES ACCOUNTS (worth a human look)
  nothing
"), "{said}");
    }

    /// What people choose about themselves can be fine, like a color, or not.
    #[test]
    fn explains_what_people_choose_for_themselves() {
        let text = |looks: &str| format!("table User {{ email: Email unique password: Password admin: Bool = false }}
route GET \"/login\" access public {{ return not_found() }}
route GET \"/s\" access signed_in(user) {{ {looks} }}
route POST \"/me\" access signed_in(user) form {{ admin: Bool }} uses db.write {{ return json(db.update(User where .id == user.id set .admin = form.admin)) }}");
        for (looks, says) in [("if not user.admin { return redirect(\"/login\") } return json(1)", true), ("return json(if user.admin { 1 } else { 0 })", true), ("return json(user.admin)", false)] {
            let s = Source::new(text(looks), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{looks}: {}", wrong.iter().map(|d| s.show(d)).collect::<String>());
            let said = s.explain(&p).to_string();
            assert_eq!(said.matches("note:  everyone chooses their own `.admin` here, and `GET /s` asks for it").count(), usize::from(says), "{looks}: {said}");
        }
    }
    /// What a route asks for can be given by people who do not have it, or only by those who do.
    #[test]
    fn explains_who_gives_what_a_route_asks_for() {
        let said = |text: String| {
            let s = Source::new(text.clone(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{text}: {}", wrong.iter().map(|d| s.show(d)).collect::<String>());
            let said = s.explain(&p).to_string();
            said.lines().filter(|l| l.contains("people can give that who may not have it themselves")).map(|l| l.trim().to_string()).collect::<Vec<_>>()
        };
        let team = |lines: &str, body: &str| format!("enum Role {{ Member, Admin, Owner }}
table User {{ email: Email unique password: Password }}
table Team {{ name: Text max 9 read by Member.person }}
table Member owned by team {{ team: Id<Team> cascade person: Id<User> cascade role: Role = Role.Member level: Int = 0 note: Text max 9 = \"\" unique .team, .person read by Member.person {lines} }}
fn is_owner(m: Member) -> Bool {{ return m.role == Role.Owner }}
fn rank(r: Role) -> Int {{ return match r {{ Role.Owner => 2 else => 1 }} }}
route GET \"/login\" access public {{ return not_found() }}
route GET \"/t/{{id: Id<Team>}}\" access signed_in(user) uses db.read {{ let m = db.one(Member for user where .team == id and .person == user.id)? {body} }}");
        let both = "add, change .role, delete by Member.person where .role == Role.Admin or .role == Role.Owner";
        let owner = "add, change .role, delete by Member.person where .role == Role.Owner";
        for (lines, body, any) in [
            (both, "if not is_owner(m) { return forbidden() } return json(1)", true),
            (both, "if m.role != Role.Owner { return forbidden() } return json(1)", true),
            (both, "if m.role != Role.Owner { return redirect(\"/login\") } return json(1)", true),
            (both, "let own = m.role == Role.Owner if not own { return forbidden() } return json(1)", true),
            (both, "let own = m.role == Role.Owner return json(own)", true),
            (both, "return json(is_owner(m))", true),
            (both, "return json(if m.role == Role.Owner { 2 } else { 1 })", true),
            (both, "return json(match m.role { Role.Owner => 2 else => 1 })", true),
            (both, "if rank(m.role) < 2 { return forbidden() } return json(1)", true),
            (both, "let o = db.one(Member for user where .team == id and .person == user.id and .role == Role.Owner)? return json(o.id)", true),
            (both, "if db.count(Member for user where .team == id and .person == user.id and .role == Role.Owner) == 0 { return forbidden() } return json(m.id)", true),
            (both, "if db.count(Member for user where .team == id and .role == Role.Owner) == 0 { return forbidden() } return json(m.id)", false),
            (both, "if user.id == m.person and m.role == Role.Owner { return json(2) } return json(1)", true),
            // Everyone who can give it has it, or it is not about what they may do.
            (both, "if m.role == Role.Member { return forbidden() } return json(1)", false),
            (both, "if not (m.role in [Role.Admin, Role.Owner]) { return forbidden() } return json(1)", false),
            (both, "return json(m.role)", false),
            (owner, "if not is_owner(m) { return forbidden() } return json(1)", false),
            (owner, "if rank(m.role) < 2 { return forbidden() } return json(1)", false),
            ("delete by .person", "if not is_owner(m) { return forbidden() } return json(1)", false),
            // Another column, that they may change or not.
            ("change .level by Member.person where .role == Role.Admin", "if m.level < 5 { return forbidden() } return json(1)", true),
            ("change .level by Member.person where .level >= 5", "if m.level < 5 { return forbidden() } return json(1)", false),
            ("change .note by .person", "if not is_owner(m) { return forbidden() } return json(1)", false),
            ("change .role by .person", "if not is_owner(m) { return forbidden() } return json(1)", true),
            ("add by .person where .role == Role.Member", "if not is_owner(m) { return forbidden() } return json(1)", false),
            ("add by .person", "if not is_owner(m) { return forbidden() } return json(1)", true),
        ] {
            assert_eq!(!said(team(lines, body)).is_empty(), any, "{lines}: {body}");
        }
        assert_eq!(said(team(both, "if not is_owner(m) { return forbidden() } return json(1)")), ["note:  goes by `m.role == Role.Owner` in `is_owner`, and with `add, change .role by Member.person where .role == Role.Admin or .role == Role.Owner` in Member, people can give that who may not have it themselves"]);
        let account = |when: &str, line: &str| said(format!("enum Role {{ Member, Admin, Super }}
table User {{ email: Email unique password: Password role: Role = Role.Member {line} }}
route GET \"/login\" access public {{ return not_found() }}
route GET \"/x\" access signed_in(user) when {when} {{ return json(1) }}")).len();
        let line = "change .role by User where .role == Role.Admin or .role == Role.Super";
        for (when, line, any) in [("user.role == Role.Super", line, 1), ("user.role != Role.Member", line, 0), ("user.role == Role.Super", "change .role by User where .role == Role.Super", 0), ("user.role == Role.Super", "read .role by signed_in", 0)] {
            assert_eq!(account(when, line), any, "{when}: {line}");
        }
    }
    /// Functions that call many others are not looked at once for each way to them. There are
    /// 8 routes here, and 8 * 8 * 8 ways through the functions behind each of them.
    #[test]
    fn explains_a_program_with_many_ways_through_it() {
        let mut text = "enum Role { Member, Admin, Owner }
table User { email: Email unique password: Password }
table Team { name: Text max 9 read by Member.person }
table Member owned by team { team: Id<Team> cascade person: Id<User> cascade role: Role = Role.Member unique .team, .person read by Member.person add, change .role, delete by Member.person where .role == Role.Admin or .role == Role.Owner }
fn f0(m: Member) -> Bool { return m.role == Role.Owner }
".to_string();
        const EACH: usize = 8;
        for level in 1..=3 {
            for n in 0..EACH {
                let calls: Vec<_> = (0..EACH).map(|to| if level == 1 { "f0(m)".into() } else { format!("f{}_{to}(m)", level - 1) }).collect();
                text += &format!("fn f{level}_{n}(m: Member) -> Bool {{ return {} }}\n", calls.join(" or "));
            }
        }
        text += "route GET \"/login\" access public { return not_found() }\n";
        for n in 0..EACH {
            text += &format!("route GET \"/t{n}/{{id: Id<Team>}}\" access signed_in(user) uses db.read {{ let m = db.one(Member for user where .team == id and .person == user.id)? return json(f3_{n}(m)) }}\n");
        }
        let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
        let before = (check::rights::given::LOOKED.get(), check::picked::WENT.get());
        let (p, _, wrong) = analyze(&s);
        assert!(wrong.is_empty(), "{}", wrong.iter().map(|d| s.show(d)).collect::<String>());
        let said = s.explain(&p).to_string();
        assert_eq!(said.matches("people can give that who may not have it themselves").count(), EACH, "{said}");
        // For each route every function at most once, or again from a place with more room.
        let looked = check::rights::given::LOOKED.get() - before.0;
        assert!((1..=EACH * 3 * (3 * EACH + 1)).contains(&looked), "{looked}");
        // None of them does anything to an account.
        assert_eq!(check::picked::WENT.get() - before.1, 0);
    }
    /// What an answer gives away about a column that someone may not read, and an option that
    /// takes what comes after it.
    #[test]
    fn explains_what_shows_by_itself() {
        let explain = |text: &str| {
            let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, wrong) = analyze(&s);
            assert!(wrong.is_empty(), "{}", wrong.iter().map(|d| s.show(d)).collect::<String>());
            s.explain(&p).to_string()
        };
        for (reads, says) in [("read .t by .by", true), ("read .t, .code by .by", false), ("read .code by signed_in read .t by .by", false), ("read by .by", false)] {
            let said = explain(&format!("table User {{ email: Email unique password: Password }}
table A owned by who {{ who: Id<User> by: Id<User> t: Text max 9 code: Text max 9 unique {reads} change .code by .by }}
route GET \"/login\" access public {{ return not_found() }}"));
            assert_eq!(said.contains("They can find out whether a `code` is taken, and may not read it"), says, "{reads}: {said}");
        }
        for (args, says) in [("[\"--title\", \"--\", r.q]", true), ("[\"-t\", \"--\", r.q]", true), ("[\"--title=a\", \"--\", r.q]", false), ("[\"run\", \"--\", r.q]", false), ("[\"--\", r.q]", false)] {
            let said = explain(&format!("table Run {{ q: Text max 9 }}
program tool \"/usr/bin/tool\" {{}}
job begin(id: Id<Run>) uses db.read, programs {{ let r = db.one(Run where .id == id)? tool.start(r.id, {args}, heard, ended) }}
job heard(id: Id<Run>, part: Int, lines: [Text]) {{ let _all = \"{{id}} {{part}} {{lines.len()}}\" }}
job ended(id: Id<Run>, how: Ended) {{ let _all = \"{{id}} {{how.why()}}\" }}
route GET \"/login\" access public {{ return not_found() }}"));
            assert_eq!(said.contains("takes the `--` after it"), says, "{args}: {said}");
        }
    }
    /// A right counts however many functions are between it and the route.
    #[test]
    fn explains_a_right_that_is_asked_for_far_away() {
        let far: String = (0..9).map(|n| format!("fn f{n}(u: User, n: Int) -> Bool {{ return f{}(u, n) and f{}(u, n) }}\n", n + 1, n + 1)).collect();
        let text = format!("table User {{ email: Email unique password: Password admin: Bool = false }}
{far}fn f9(u: User, n: Int) -> Bool {{ return n > 1 and u.admin }}
route GET \"/login\" access public {{ return not_found() }}
route GET \"/a\" access signed_in(user) when f0(user, 1) {{ return json(1) }}");
        let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
        let (p, _, wrong) = analyze(&s);
        assert!(wrong.is_empty(), "{}", wrong.iter().map(|d| s.show(d)).collect::<String>());
        let said = s.explain(&p).to_string();
        assert!(said.contains("User.admin, which GET /a asks for"), "{said}");
    }
    /// What `check` cannot know to be wrong, and a person can see.
    #[test]
    fn explains_what_to_look_at() {
        let text = "table User { email: Email unique password: Password role: Role = Role.New boss: Bool = false confirmed: Bool = false
  read by User where .role == Role.Owner
  read by User where .boss
  read by User where .confirmed and .role in [Role.New, Role.Mechanic] }
enum Role in any order { New, Mechanic, Owner }
enum Phase { Received then Ready, Ready }
type Progress { phase: Phase in any order note: Text max 9 }
table Work { progress: Progress steps: [Progress] max 9 }
route GET \"/login\" access public { return not_found() }
route POST \"/boss/{id: Id<User>}\" access signed_in(user) when user.boss uses db.write { return json(db.update(User any_owner where .id == id set .boss = true)) }
route POST \"/owner\" access signed_in(user) uses db.write { return json(db.update(User where .id == user.id set .role = Role.Owner)) }
route POST \"/confirm\" access signed_in(user) form { token: Text max 100 } uses db.write, auth {
  let me = auth.redeem(form.token, \"confirm\")?
  if user.id != me.id { return forbidden() }
  return json(db.update(User where .id == me.id set .confirmed = true))
}
route POST \"/work/{id: Id<Work>}\" access public body { all: [Progress] max 9 } uses db.write {
  db.update(Work where .id == id set .progress.note = \"a\")
  db.update(Work where .id == id set .progress.phase = Phase.Ready, .steps = .steps.concat(body.all))
  return json(db.update(Work where .id == id set .steps = body.all))
}
route POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"Hi\", <p>{auth.token(user.id, \"confirm\", 60)}</p>) return json(1) }
";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = s.explain(&p).to_string();
        for want in ["
WHAT CAN BECOME WHAT
  User.role, where each can become every other one (worth a human look)
    a new one has `Role.New`
    POST /owner (a.opl:11) sets `Role.Owner`
  Progress.phase inside of Work, where each can become every other one (worth a human look)
    POST /work/{id: Id<Work>} (a.opl:19) changes it
    POST /work/{id: Id<Work>} (a.opl:20) changes it

PAGES", "
HOW SOMEONE GETS A RIGHT (every place that sets what an account is asked for, worth a human look)
  User.role, which a line in User asks for
    a new account has `Role.New`
    POST /owner (a.opl:11) sets `Role.Owner`, for signed-in users
  User.boss, which POST /boss/{id: Id<User>} and a line in User ask for
    a new account has `false`
    POST /boss/{id: Id<User>} (a.opl:10) sets `true`, for signed-in users when user.boss
  User.confirmed, which a line in User asks for
    a new account has `false`
    POST /confirm (a.opl:15) sets `true`, for signed-in users

WHO ELSE MAY DO WHAT (worth a human look)
  User
    whoever has an account with `.role == Role.Owner`, which anyone can get with POST /owner, may read it (a.opl:2)
    whoever has an account with `.boss` may read it (a.opl:3)
    whoever has an account with `.confirmed and .role in [Role.New, Role.Mechanic]`, which anyone can get with POST /confirm, may read it (a.opl:4)

CROSSES"] {
            assert!(said.contains(want), "{said}");
        }
    }

    /// Rows with a name: what it stands for is said with each query.
    #[test]
    fn explains_rows_with_a_name() {
        let text = "table User { email: Email unique password: Password admin: Bool = false }
table Note owned by owner { owner: Id<User> cascade title: Text max 99 views: Int = 0 index .views }
route GET \"/a\" access signed_in(user) when user.admin query { q: [Text max 9] max 5 } uses db.read {
  let found = Note any_owner
    // Every word
    where all(.title contains w for w in query.q)
  let old = found where .views == 0
  return json([db.count(found), db.count(old where .title == \"a\")])
}";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = s.explain(&p).to_string();
        assert!(said.ends_with("
CROSSES ACCOUNTS (worth a human look)
  GET /a (a.opl:8)
    db.count(found)
    where found = Note any_owner where all(.title contains w for w in query.q)
  GET /a (a.opl:8)
    db.count(old where .title == \"a\")
    where old = found where .views == 0
    where found = Note any_owner where all(.title contains w for w in query.q)
"), "{said}");
    }

    /// Some and all the way other languages write them, and rows with a name as if
    /// they were a list. The advice has to be about that.
    #[test]
    fn some_all_and_names() {
        for (code, start, advice) in [
            ("return all([x > 0 for x in l])", "`all` needs to know what has to be true", "`all(x > 0 for x in list)`"),
            ("return any(l)", "`any` needs to know what has to be true", "`any(x > 0 for x in list)`"),
            ("return l.every(x => x > 0)", "Functions without a name do not exist here.", "`any(x > 0 for x in list)`"),
            ("return l.some(true)", "There is no method on lists `some`.", "`any(x > 0 for x in list)`"),
            ("return l.filter(true).len() > 0", "There is no method on lists `filter`.", "`[x.name for x in list if x.ok]`"),
            ("let found = Tag where .n > 5 return found.len() > 1", "`found` only says which rows, and has none of them.", "`db.all(found limit 100)`"),
            ("let found = Tag where .n > 5 return true", "No query uses `found`.", "`db.all(found limit 100)`"),
            ("let found = Tag where .n > 5 order .n return db.count(found) > 1", "`order` belongs in the query that uses `found`.", "`db.all(found order ...)`"),
            ("let found = if l.is_empty() { Tag where .n > 5 } else { Tag where .n > 6 } return db.count(found) > 1", "`Tag where ...` only stands in a query, or right after `let found =`.", "`where .kind in kinds`"),
            ("return db.count(tag where .n > 5) > 1", "There is no table `tag`.", "Write `Tag`."),
            ("return db.count(found where .n > 5) > 1", "There is no table `found`.", "`let found = Note for user where ...`"),
            ("return db.count(Tag where all(w in .name for w in [\"a\"])) > 1", "`in` needs a list on its right, this is Text.", "`.name contains part`"),
            ("return db.count(Tag where any(.name == w.lower() for w in [\"a\"])) > 1", "This cannot run inside a query.", "`let ready = [w.trim() for w in list]`"),
        ] {
            // Said once, and nothing else.
            let all = problems(format!("table Tag {{ name: Text unique n: Int = 0 index .n }}\nfn f(l: [Int]) -> Bool uses db.read {{ {code} }}"));
            let all: Vec<_> = all.iter().filter(|d| d.code != "OP203").collect();
            assert!(all.len() == 1 && all[0].msg.starts_with(start) && all[0].help.as_ref().is_some_and(|h| h.contains(advice)), "{code}: {all:?}");
        }
        // `--fix` leaves what the query needs that is still to come.
        for code in ["let found = Tag where .n > 5 return found.len() > 1", "let found = Tag where .n > 5 return true"] {
            assert!(!problems(format!("table Tag {{ name: Text unique n: Int = 0 index .n }}\nfn f() -> Bool uses db.read {{ {code} }}")).iter().any(|d| d.code == "OP203"), "{code}");
        }
    }

    /// Who else a program talks to, and who else can talk to it.
    #[test]
    fn explains_the_outside() {
        let text = "settings { hub_url: Text = \"https://hub.example\" hub_key: SecretKey hook_key: SecretKey app_key: PrivateKey }
service hub settings.hub_url { \"authorization\": \"Bearer {settings.hub_key}\" } sends to \"to\"
service rates \"https://rates.example/v1\"
type Event { kind: Text max 50 as \"type\" }
table Photo { file: File }
fn rate() -> Text? uses http.read { return rates.get(\"/usd\").text() }
route GET \"/\" access public uses http.read, request { return json([rate() ?? \"\", request.header(\"user-agent\") ?? \"\"]) }
route POST \"/stripe\" access signed_by(stripe, settings.hook_key) body Event { return json(body.kind) }
route POST \"/other\" access signed_by(\"x-sig\", settings.hook_key) body Event uses cookies { cookie.set(\"a\", \"b\", 1) return json(body.kind) }
route POST \"/timed\" access signed_by(\"x-sig\", \"x-time\", settings.hook_key) body Event { return json(body.kind) }
fn key() -> SecretKey uses secrets { return settings.app_key.token({\"iss\": \"a\"}, 9) }
fn first() -> Int uses http.read, secrets { return rates.get(\"/a\", {\"authorization\": \"Bearer {key()}\"}).status() }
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
        assert_eq!(s.explain(&p).to_string(), "DATA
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
  POST /timed
    who:   whoever signs it with APP_HOOK_KEY, in the header x-sig, with the time in x-time
    does:  only shows a page
    takes: type (Text)
  POST /photos
    who:   anyone
    does:  adds Photo, sends mail (at most 10 times for each visitor in 5 minutes, and 10 to each address), sends to other services
    takes: file (Image), to (Email)
  GET /login
    who:   anyone
    does:  only shows a page
  POST /invite
    who:   signed-in users
    does:  handles passwords or sessions, sends mail (at most 100 for each person in 5 minutes, and 10 to each address)
  POST /join
    who:   anyone
    does:  handles passwords or sessions
    takes: \"token (Text), and nothing else\" (Text), \"n`ote\" (Text), \"t\\u{43e}ken\" (Text)

SETTINGS OF THE SERVER
  APP_HUB_URL: Text, \"https://hub.example\" if not set
  APP_HUB_KEY: SecretKey, required
    used by service hub, which it is sent to
  APP_HOOK_KEY: SecretKey, required
    used by POST /stripe, POST /other, POST /timed
  APP_APP_KEY: PrivateKey, required
    used by function key

OTHER SERVICES
  hub: APP_HUB_URL
    every call says authorization: \"Bearer {settings.hub_key}\"
    sends messages to whoever `to` says, also with what lets them into an account
    POST /photos (a.opl:17)
      hub.post(\"/new\", {\"to\": form.to})
  rates: \"https://rates.example/v1\"
    function rate (a.opl:6)
      rates.get(\"/usd\")
    function first (a.opl:12)
      rates.get(\"/a\", {\"authorization\": \"Bearer {key()}\"})

COOKIES (kept in the browser of a visitor)
  __Host-a
    POST /other (a.opl:9): for 1 day

SENDS MAIL
  POST /photos (a.opl:15)
    mail.send(form.to, \"Hi\", <p>There // you are</p>)
  function invite (a.opl:23)
    mail.send(u.email, \"Join\", <p>{t}</p>)

LETS WHOEVER GETS A MESSAGE INTO AN ACCOUNT (worth a human look)
  function invite (a.opl:22)
    auth.token(u.id, \"join\", 60)

CROSSES ACCOUNTS (worth a human look)
  nothing
");
    }

    /// Who can write to everyone: only people who were picked, and `explain` says so.
    #[test]
    fn who_sends_any_number_of_mails() {
        let most = "const MAX_MAILS: u32 = 100;";
        assert!(include_str!("../../runtime/src/auth.rs").contains(most) && include_str!("../../runtime/src/auth.rs").contains("const MAX_TRIES: u32 = 10;"));
        let said = |when: &str, more: &str| {
            let text = format!("enum Role in any order {{ Member, Editor, Boss }}
enum Kind in any order {{ Reader, Writer }}
settings {{ owner: Email }}
table User {{ email: Email unique password: Password name: Text max 9 age: Int admin: Bool = false blocked: Bool = false active: Bool = true role: Role = Role.Member
  confirmed: Bool = false paid: Bool = false kind: Kind = Kind.Reader }}
route GET \"/login\" access public {{ return not_found() }}
{more}
route POST \"/x\" access signed_in(user) when {when} form {{ to: Email }} uses mail {{ mail.send(form.to, \"x\", <p>x</p>) return json(1) }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, made, diags) = analyze(&s);
            assert!(diags.is_empty(), "{when}: {diags:?}");
            let said = s.explain(&p).to_string();
            let any = made.rust.contains("cx.some_mail();");
            assert_eq!((said.contains("does:  sends any number of mails\n"), said.contains("does:  sends mail (at most 100 for each person in 5 minutes, and 10 to each address)\n")), (any, !any), "{when}");
            any
        };
        for (when, any) in [
            ("user.admin", true), ("user.admin and not user.blocked", true), ("user.age > 18 and user.admin", true), ("user.admin or user.role == Role.Boss", true),
            ("user.role == Role.Boss", true), ("Role.Boss == user.role", true), ("user.role in [Role.Boss, Role.Editor]", true), ("user.email == settings.owner", true), ("user.email == \"a@example.com\"", true),
            // Everyone has this from the start, or can get it.
            ("true", false), ("not user.blocked", false), ("user.active", false), ("user.role == Role.Member", false), ("user.role in [Role.Boss, Role.Member]", false), ("user.role != Role.Boss", false),
            ("user.admin or user.age > 18", false), ("user.age == 18", false), ("user.email.ends_with(\"@example.com\")", true), ("user.email.ends_with(\".edu\")", false), ("user.name == \"a\"", false), ("user.email == user.email", false), ("user.email == \"{user.name}@example.com\"", false), ("not user.admin", false),
            // This asks for nothing.
            ("user.role == user.role", false), ("user.kind == user.kind", false), ("user.role in [user.role]", false),
            // Said the other way around.
            ("not (user.role != Role.Boss)", true), ("not (user.role in [Role.Member])", true), ("not (not user.admin or user.blocked)", true), ("user.admin == true", true), ("not user.active", true), ("user.active != false", false), ("not (user.admin and user.active)", false),
        ] {
            assert_eq!(said(when, ""), any, "{when}");
        }
        // What a route gives that everyone can get to picks nobody: a page that confirms
        // an address, an account that says what it is, or a change that anyone can make.
        let me = "access signed_in(me) uses db.write { db.update(User where .id == me.id set";
        let join = |takes: &str, with: &str| format!("route POST \"/join\" access public form {{ email: Email, password: Secret min 10{takes} }} uses db.write, auth {{
  return json(db.insert(User {{ email: form.email, password: password.hash(form.password), name: \"a\", age: 1, {with} }}) != none) }}");
        for (when, more, any) in [
            ("user.confirmed", "route POST \"/ask\" access signed_in(me) uses auth, mail { let t = auth.token(me.id, \"confirm\", 60) mail.send(me.email, \"x\", <p><a href=\"/confirm?token={t}\">x</a></p>) return json(1) }
route GET \"/confirm\" access public query { token: Text max 100 } { return json(1) }
route POST \"/confirm\" access public form { token: Text max 100 } uses db.write, auth { let u = auth.redeem(form.token, \"confirm\")?  db.update(User where .id == u.id set .confirmed = true) return json(1) }".to_string(), false),
            ("user.confirmed", format!("route POST \"/confirm\" {me} .confirmed = true) return json(1) }}"), false),
            ("user.confirmed", "route POST \"/confirm\" access signed_in(me) when not me.blocked uses db.write { db.update(User where .id == me.id set .confirmed = true) return json(1) }".to_string(), false),
            ("user.confirmed", "route POST \"/confirm\" access signed_in(me) form { on: Bool } uses db.write { db.update(User where .id == me.id set .confirmed = form.on) return json(1) }".to_string(), false),
            ("user.confirmed", "fn yes(id: Id<User>) uses db.write { db.update(User any_owner where .id == id set .confirmed = true) }\nfn sure(id: Id<User>) uses db.write { yes(id) }\nroute POST \"/confirm\" access signed_in(me) uses db.write { sure(me.id) return json(1) }".to_string(), false),
            ("user.confirmed", join("", "confirmed: true"), false),
            ("user.role == Role.Editor", join("", "role: Role.Editor"), false),
            ("user.role == Role.Editor", join(", role: Role", "role: form.role"), false),
            ("user.role in [Role.Boss, Role.Editor]", format!("route POST \"/up\" {me} .role = Role.Editor) return json(1) }}"), false),
            ("user.confirmed and user.admin", format!("route POST \"/confirm\" {me} .confirmed = true) return json(1) }}"), true),
            ("user.confirmed or user.admin", format!("route POST \"/confirm\" {me} .confirmed = true) return json(1) }}"), false),
            // One step further: everyone can confirm, and whoever has can then call themselves a writer.
            ("user.kind == Kind.Writer", format!("route POST \"/confirm\" {me} .confirmed = true) return json(1) }}\nroute POST \"/write\" access signed_in(me) when me.confirmed uses db.write {{ db.update(User where .id == me.id set .kind = Kind.Writer) return json(1) }}"), false),
            // The same after a check of its own, wherever that is.
            ("user.admin", "route POST \"/more\" access signed_in(me) form { who: Id<User> } uses db.write { if not me.admin { return json(2) } db.update(User any_owner where .id == form.who set .admin = true) return json(1) }".to_string(), true),
            ("user.admin", "route POST \"/more\" access signed_in(me) form { who: Id<User> } uses db.write { if me.admin and me.age > 18 { up(form.who) } return json(1) }\nfn up(id: Id<User>) uses db.write { db.update(User any_owner where .id == id set .admin = true) }".to_string(), true),
            ("user.admin", "route POST \"/more\" access public(visitor) form { who: Id<User> } uses db.write { if let me = visitor { up(me, form.who) } return json(1) }\nfn up(by: SignedIn, id: Id<User>) uses db.write { if by.role != Role.Boss { return } db.update(User any_owner where .id == id set .admin = true) }".to_string(), true),
            ("user.admin", "route POST \"/more\" access signed_in(me) form { who: Id<User> } uses db.write { if me.age > 18 { up(form.who) } return json(1) }\nroute POST \"/same\" access signed_in(me) form { who: Id<User> } uses db.write { if me.admin { up(form.who) } return json(1) }\nfn up(id: Id<User>) uses db.write { db.update(User any_owner where .id == id set .admin = true) }".to_string(), false),
            ("user.admin", "route POST \"/more\" access signed_in(me) form { who: Id<User> } uses db.write { if me.admin { return json(2) } db.update(User any_owner where .id == form.who set .admin = true) return json(1) }".to_string(), false),
            ("user.admin", "route POST \"/more\" access signed_in(me) form { who: Id<User> } uses db.read, db.write { if let you = db.one(User any_owner where .id == form.who) { if you.admin { db.update(User where .id == me.id set .admin = true) } } return json(1) }".to_string(), false),
            // What such a check asks for can be had by everyone too.
            ("user.admin", format!("route POST \"/confirm\" {me} .confirmed = true) return json(1) }}\nroute POST \"/more\" access signed_in(me) uses db.write {{ if me.confirmed {{ db.update(User where .id == me.id set .admin = true) }} return json(1) }}"), false),
            // What still picks: another value, a change that only picked people make, and what a service signs.
            ("user.confirmed", format!("route POST \"/leave\" {me} .confirmed = false) return json(1) }}"), true),
            ("user.role == Role.Boss", join("", "role: Role.Editor"), true),
            ("user.confirmed", "route POST \"/confirm\" access signed_in(me) when me.admin form { who: Id<User> } uses db.write { db.update(User any_owner where .id == form.who set .confirmed = true) return json(1) }".to_string(), true),
            ("user.admin", "route POST \"/more\" access signed_in(me) when me.admin form { who: Id<User> } uses db.write { db.update(User any_owner where .id == form.who set .admin = true) return json(1) }".to_string(), true),
            ("user.paid", "settings { pay_key: SecretKey }\nroute POST \"/paid\" access signed_by(\"stripe\", settings.pay_key) body { who: Id<User> } uses db.write { db.update(User any_owner where .id == body.who set .paid = true) return json(1) }".to_string(), true),
        ] {
            assert_eq!(said(when, &more), any, "{when} with {more}");
        }
        // What a change gives can depend on the address of that person, or on something
        // else that not everyone has. Only what the others get counts.
        let confirm = |set: &str| format!("{}
route POST \"/ask\" access signed_in(me) uses auth, mail {{ mail.send(me.email, \"x\", <a href=\"/confirm?token={{auth.token(me.id, \"confirm\", 60)}}\">x</a>) return json(1) }}
route GET \"/confirm\" access public query {{ token: Text max 100 }} {{ return json(1) }}
fn role_for(of: Email) -> Role {{ if of == settings.owner {{ return Role.Boss }} return Role.Editor }}
fn role_at(age: Int) -> Role {{ if age > 65 {{ return Role.Boss }} return Role.Editor }}
fn is_staff(of: Email) -> Bool {{ return of == settings.owner or of.ends_with(\"@example.com\") }}
fn known(who: SignedIn) -> Bool {{ return who.age > 18 }}
route POST \"/confirm\" access signed_in(me) form {{ token: Text max 100, other: Email }} uses db.write, auth {{
  let u = auth.redeem(form.token, \"confirm\")?
  if u.id != me.id {{ return forbidden() }}
  let mine = u.email == settings.owner
  db.update(User where .id == u.id set .confirmed = true, {set})
  return json(1)
}}", join("", "name: \"b\"").replace("name: \"a\", ", ""));
        let twice = |set: &str, more: &str| format!("{}\n{more}", confirm(set));
        let editors = "route POST \"/up\" access signed_in(me) uses db.write { db.update(User where .id == me.id set .role = Role.Editor) return json(1) }";
        for (when, more, any) in [
            ("user.role == Role.Boss", confirm(".role = role_at(u.age)"), false),
            ("user.admin", confirm(".admin = u.email == settings.owner"), true),
            ("user.admin", confirm(".admin = mine"), true),
            ("user.admin", confirm(".admin = mine and u.age > 18"), true),
            ("user.admin", confirm(".admin = u.email.ends_with(\"@example.com\")"), true),
            ("user.admin", confirm(".admin = u.email in [\"ann@example.com\", settings.owner]"), true),
            ("user.admin", confirm(".admin = is_staff(u.email)"), true),
            ("user.admin", confirm(".admin = not (u.email != settings.owner)"), true),
            ("user.admin", confirm(".admin = me.role == Role.Editor"), true),
            ("user.role == Role.Boss", confirm(".role = if u.email == settings.owner { Role.Boss } else { Role.Member }"), true),
            ("user.role == Role.Boss", confirm(".role = if u.email != settings.owner { Role.Member } else { Role.Boss }"), true),
            ("user.role == Role.Boss", confirm(".role = role_for(u.email)"), true),
            // The others get it too, or anyone can say what it asks for.
            ("user.admin", confirm(".admin = mine or u.age > 18"), false),
            ("user.admin", confirm(".admin = u.email != settings.owner"), false),
            ("user.admin", confirm(".admin = not mine"), false),
            ("user.admin", confirm(".admin = u.email.starts_with(\"ann@\")"), false),
            ("user.admin", confirm(".admin = u.email.split(\"@\").first() == \"ann\""), false),
            ("user.admin", confirm(".admin = u.email.ends_with(\"@{u.name}\")"), false),
            ("user.admin", confirm(".admin = u.email in [form.other, settings.owner]"), false),
            ("user.admin", confirm(".admin = u.email == form.other"), false),
            ("user.admin", confirm(".admin = form.other == settings.owner"), false),
            ("user.admin", confirm(".admin = known(u)"), false),
            ("user.admin", confirm(".admin = me.confirmed"), false),
            ("user.role == Role.Editor", confirm(".role = if u.email == settings.owner { Role.Boss } else { Role.Editor }"), false),
            ("user.role == Role.Boss", confirm(".role = if u.email == settings.owner { Role.Member } else { Role.Boss }"), false),
            ("user.role == Role.Boss", confirm(".role = if u.age > 18 { Role.Boss } else { Role.Member }"), false),
            ("user.role == Role.Editor", confirm(".role = role_for(u.email)"), false),
            // Another route gives what this one asks for.
            ("user.admin", twice(".admin = me.role == Role.Editor", editors), false),
            ("user.admin", twice(".admin = me.role == Role.Boss", editors), true),
        ] {
            assert_eq!(said(when, &more), any, "{when} with {more}");
        }
        // A column without a value from the start: what counts is what an account is made with.
        for (made, when, any) in [("false", "user.staff", true), ("true", "user.staff", false), ("form.staff", "user.staff", false), ("false", "not user.staff", false)] {
            let text = format!("table User {{ email: Email unique password: Password staff: Bool }}
route GET \"/login\" access public {{ return not_found() }}
route POST \"/join\" access public form {{ email: Email, password: Secret min 10, staff: Bool }} uses db.write, auth {{ return json(db.insert(User {{ email: form.email, password: password.hash(form.password), staff: {made} }}) != none) }}
route POST \"/x\" access signed_in(user) when {when} form {{ to: Email }} uses mail {{ mail.send(form.to, \"x\", <p>x</p>) return json(1) }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (p, rust, diags) = analyze(&s);
            assert!(diags.is_empty(), "{made}: {diags:?}");
            assert_eq!(rust.rust.contains("cx.some_mail();"), any, "{made} {when}");
            assert_eq!(s.explain(&p).to_string().contains("sends any number of mails"), any, "{made} {when}");
        }
    }

    /// Anyone can sign up with the address of someone else. A program that goes by the
    /// address has to ask whether it was confirmed, and what says so has to be true.
    #[test]
    fn whose_address_it_is() {
        const JOIN: &str = "route POST \"/join\" access public form { email: Email, password: Secret min 10 } uses db.write, auth { return json(db.insert(User { email: form.email, password: password.hash(form.password) }) != none) }";
        const CONFIRM: &str = "route POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"x\", <a href=\"/confirm?token={auth.token(user.id, \"confirm\", 60)}\">x</a>) return json(1) }
route GET \"/confirm\" access public query { token: Text max 100 } { return json(1) }
route POST \"/confirm\" access signed_in(me) form { token: Text max 100 } uses db.write, auth { let user = auth.redeem(form.token, \"confirm\")? if user.id != me.id { return forbidden() } db.update(User where .id == user.id set .confirmed = true) return json(1) }";
        const ROLES: &str = "fn roles() -> Map<Text, Int> { return {\"ann@example.com\": 2} }\n";
        const FOR: &str = "table For { email: Email unique team: Text max 9 index .team }\n";
        const MOVE: &str = "route POST \"/move\" access signed_in(user) form { email: Email } uses auth, mail { mail.send(form.email, \"x\", <a href=\"/moved?token={auth.token(user.id, \"move to {form.email}\", 60)}\">x</a>) return json(1) }
route GET \"/moved\" access public query { token: Text max 100 } { return json(1) }
route POST \"/moved\" access signed_in(me) form { token: Text max 100, email: Email } uses db.write, auth { let user = auth.redeem(form.token, \"move to {form.email}\")? if user.id != me.id { return forbidden() } db.update(User where .id == user.id set .email = form.email) return json(1) }";
        let said = |parts: &[&str]| {
            let text = format!("settings {{ owner: Email staff: Text }}\ntable User {{ email: Email unique password: Password confirmed_at: Time? news: Bool = false confirmed: Bool = false admin: Bool = false trusted: Bool = true }}\nroute GET \"/login\" access public {{ return not_found() }}\n{}", parts.join("\n"));
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let all = analyze(&s).2;
            assert!(all.iter().all(|d| d.code == "OP300"), "{all:?}");
            let put = |a: usize, new: &str, b: usize| format!("{}{new}{}", &s.text[..a], &s.text[b..]);
            let mut fixed: Vec<String> = all.iter().filter_map(|d| d.edit.as_ref()).map(|((a, b), new)| put(*a, new, *b)).collect();
            for d in &all {
                let Some((what, new)) = d.help.as_deref().unwrap().strip_suffix("`.").and_then(|h| h.strip_prefix("Ask for ")?.split_once(": `")) else { continue };
                let (a, b) = d.span;
                fixed.push(match what {
                    "that too" => put(if new.starts_with("not (") && s.text[..a].ends_with("not ") { a - 4 } else { a }, &format!("({new})"), b),
                    "both together" => put(s.text[..a].rfind("user.confirmed and ").unwrap(), new, b),
                    // Before everything else in the route.
                    _ => {
                        let start = s.text[..a].rfind("access signed_in(user) ").unwrap();
                        let start = start + s.text[start..].find("{ ").unwrap() + 2;
                        put(start, &format!("{new} "), start)
                    }
                });
            }
            // The advice has to work.
            fixed.iter().for_each(|t| assert_eq!(analyze(&Source::new(t.clone(), vec![("a.opl".into(), 0)], ".".into())).2.len(), all.len() - 1, "{t}"));
            all.iter().map(|d| format!("{} {}", d.msg, d.help.as_deref().unwrap())).collect::<Vec<_>>()
        };
        let when = |e: &str| format!("route GET \"/admin\" access signed_in(user) when {e} {{ return json(1) }}");
        let body = |b: &str| format!("route GET \"/admin\" access signed_in(user) {{ {b} return json(2) }}");
        // Wherever the address picks someone, whatever is around it.
        let asks = [
            when("user.email == settings.owner"), when("settings.owner == user.email"), when("user.email == \"ann@example.com\""), when("user.email in settings.staff.split(\",\")"), when("user.email in [settings.owner, \"ann@example.com\"]"),
            when("user.email.ends_with(\"@example.com\")"), when("user.admin or user.email == settings.owner"), when("user.confirmed or user.email == settings.owner"), when("not (user.email != settings.owner)"),
            when("user.email.split(\"@\").last() == \"example.com\""),
            body("if user.email == settings.owner { return json(1) }"), body("if user.confirmed { return json(3) } if user.email == settings.owner { return json(1) }"),
            body("let owner = user.email == settings.owner if owner { return json(1) }"), body("if user.email != settings.owner { return not_found() }"),
            body("let owner = settings.owner let staff = settings.staff.split(\",\") if user.email in staff { return json(1) }"), body("let end = \"@{settings.staff}\" if user.email.ends_with(end) { return json(1) }"),
            "route GET \"/admin\" access public(visitor) { if let user = visitor { if user.email == settings.owner { return json(1) } } return json(2) }".into(),
            "fn boss(who: SignedIn) -> Bool { return who.email == settings.owner }\nroute GET \"/admin\" access signed_in(user) when boss(user) { return json(1) }".into(),
            "fn boss(address: Email) -> Bool { return address == settings.owner }\nroute GET \"/admin\" access signed_in(user) when boss(user.email) { return json(1) }".into(),
            body("return page(\"x\", <p>{if user.email == settings.owner { <b>x</b> }}</p>)"),
            // With a part of the address, a name for it, or a list from elsewhere.
            when("user.email contains \"@example\""), when("settings.staff contains user.email"), when("user.email in [s.trim() for s in settings.staff.split(\",\")]"),
            body("let address = user.email if address == settings.owner { return json(1) }"), body("let end = user.email.split(\"@\").last() if end != \"example.com\" { return not_found() }"),
            "fn staff() -> [Text] { return [\"ann@example.com\", \"bo@example.com\"] }\nroute GET \"/admin\" access signed_in(user) when user.email in staff() { return json(1) }".into(),
            "fn boss(address: Text) -> Bool { return address == \"ann@example.com\" }\nroute GET \"/admin\" access signed_in(user) when boss(user.email) { return json(1) }".into(),
            "fn boss(who: User) -> Bool { return who.email == settings.owner }\nroute GET \"/admin\" access signed_in(user) uses db.read { let me = db.one(User where .id == user.id)? return json(boss(me)) }".into(),
            "route GET \"/admin\" access signed_in(user) uses db.read { let me = db.all(User where .id == user.id limit 1).first()? return json(me.email == settings.owner) }".into(),
            // Someone else has confirmed theirs.
            "route GET \"/admin\" access signed_in(user) query { id: Id<User> } uses db.read { let other = db.one(User any_owner where .id == query.id)? return json(other.confirmed and user.email == settings.owner) }".into(),
            "route GET \"/admin\" access signed_in(user) query { on: Bool } { return json(query.on == (user.email == settings.owner)) }".into(),
            // A part of it, in a `var`.
            body("var end = \"\" if let last = user.email.split(\"@\").last() { end = last } if end == \"example.com\" { return json(1) }"),
            "fn staff(address: Email) -> Bool { var end = address.lower() end = end.trim() return end.ends_with(\"@example.com\") }\nroute GET \"/admin\" access signed_in(user) when staff(user.email) { return json(1) }".into(),
            // In other words.
            when("(user.email == settings.owner) == true"), when("true == (user.email == settings.owner)"), when("not (user.email == settings.owner)"), body("let mine = \"<{user.email}>\" if mine == \"<{settings.owner}>\" { return json(1) }"),
            when("user.email.find(\"@example[.]com$\").is_some()"), body("if user.email.find(\"@example[.]com$\").is_none() { return not_found() }"), body("if user.email.find(\"@example[.]com$\") == none { return not_found() }"),
            body("if user.email.ends_with(\"@example.com\") == false { return not_found() }"), when("settings.staff.split(\",\").has_any([user.email])"),
            "fn same(a: Email, b: Email) -> Bool { return a == b }\nroute GET \"/admin\" access signed_in(user) when same(user.email, settings.owner) { return json(1) }".into(),
            format!("{ROLES}{}", body("if let level = roles().get(user.email) { if level > 1 { return json(1) } }")), format!("{ROLES}{}", body("if roles().get(user.email) == none { return not_found() }")),
            when("any(user.email == s for s in settings.staff.split(\",\"))"), when("not all(user.email != s.trim() for s in settings.staff.split(\",\"))"), when("any(user.email.ends_with(end) for end in [\"@example.com\", \"@example.org\"])"),
            when("any(a == user.email and b == \"x\" for a in [settings.owner] for b in settings.staff.split(\",\"))"), body("let mine = any(user.email contains s for s in settings.staff.split(\",\") if s.len() > 3) if mine { return json(1) }"),
            // What was saved for an address.
            format!("{FOR}route GET \"/admin\" access signed_in(user) uses db.read {{ return json(db.count(For where .email == user.email)) }}"),
            format!("{FOR}route GET \"/admin\" access signed_in(user) uses db.read {{ let mine = user.email let all = db.all(For where .team == \"a\" and (.email == mine or .team == \"b\") limit 9) return json(all.len()) }}"),
            format!("{FOR}route GET \"/admin\" access signed_in(user) uses db.read {{ if db.count(For where .email == user.email) == 0 {{ return forbidden() }} return json(1) }}"),
            format!("{FOR}fn team(of: Email) -> Text? uses db.read {{ return db.one(For where .email == of)?.team }}\nroute GET \"/admin\" access signed_in(user) uses db.read {{ return json(team(user.email)) }}"),
            // A function that does something for the right address, or gives something else than yes or no.
            "fn yes(address: Email, id: Id<User>) uses db.write { if address == settings.owner { db.update(User any_owner where .id == id set .trusted = false) } }\nroute POST \"/admin\" access signed_in(user) uses db.write { yes(user.email, user.id) return json(1) }".into(),
            format!("fn level(address: Email) -> Int {{ return if address == settings.owner {{ 2 }} else {{ 1 }} }}\n{}", body("if level(user.email) == 2 { return json(1) }")),
        ];
        for ask in &asks {
            // Without a way to sign up, someone else has made the accounts.
            assert_eq!(said(&[ask, CONFIRM]), Vec::<String>::new(), "{ask}");
            let who = ["who", "me"].into_iter().find(|w| ask.contains(&format!("{w}.email"))).unwrap_or("user");
            // Everyone else goes, or has something.
            let others = [" != ", " == none", " == false", ".is_none()", " == 0"].iter().any(|x| ask.contains(x));
            let advice = |has: &str, not: &str| match others {
                _ if ask.contains(".get(user.email) {") || ask.contains(" yes(user.email") || ask.contains("table For") && !others => format!("Ask for that first: `if {not} {{ return forbidden() }}`."),
                true if ask.contains("when not ") => format!("Ask for that too: `not ({not} or "),
                true => format!("Ask for that too: `{not} or "),
                false if ask.contains("when not ") => format!("Ask for that too: `not ({has} and "),
                false => format!("Ask for that too: `{has} and "),
            };
            let (at, both) = (CONFIRM.replace(".confirmed = true", ".confirmed_at = time.now()").replace("db.write, auth", "db.write, clock, auth"), CONFIRM.replace(".confirmed = true", ".confirmed_at = time.now(), .confirmed = true").replace("db.write, auth", "db.write, clock, auth"));
            let (has, not) = (format!("{who}.confirmed"), format!("not {who}.confirmed"));
            for (confirm, more) in [(CONFIRM, advice(&has, &not)), (&both, advice(&has, &not)), (&at, advice(&format!("{who}.confirmed_at.is_some()"), &format!("{who}.confirmed_at.is_none()")))] {
                let all = said(&[JOIN, ask, confirm]);
                assert!(all.len() == 1 && all[0].starts_with("Anyone can say that this address is theirs, in `POST /join`, and nothing here asks whether that was confirmed. ") && all[0].contains(&more), "{ask}: {more}: {all:?}");
            }
            // Nothing says that an address is confirmed, so the advice is how to do that.
            let all = said(&[JOIN, ask]);
            assert!(all.len() == 1 && all[0].contains("Add `confirmed: Bool = false` to User, and send a link with a token: "), "{ask}: {all:?}");
        }
        // And where it asked for that, in any way.
        for ask in [
            when("user.confirmed and user.email == settings.owner"), when("user.email == settings.owner and user.confirmed"), when("user.admin or user.confirmed and user.email == settings.owner"), when("user.confirmed and (user.admin or user.email == settings.owner)"),
            when("not (not user.confirmed or user.email != settings.owner)"), body("if user.confirmed { if user.email == settings.owner { return json(1) } }"), body("if not user.confirmed { return json(3) } if user.email == settings.owner { return json(1) }"),
            body("if not user.confirmed { return json(3) } else if user.email == settings.owner { return json(1) }"), body("return json(if user.confirmed and user.email.ends_with(\"@example.com\") { 1 } else { 2 })"),
            body("if user.confirmed { if user.admin { return json(3) } } else { return json(4) } let x = user.email == settings.owner if x { return json(1) }"),
            "route GET \"/admin\" access signed_in(user) when user.confirmed { return page(\"x\", <p>{if user.email == settings.owner { <b>x</b> }}</p>) }".into(),
            // Someone picked this person, and saw the address then.
            when("user.admin and user.email == settings.owner"),
            "route POST \"/claim\" access signed_in(user) uses db.write { if user.confirmed and user.email == settings.owner { db.update(User where .id == user.id set .admin = true) } return json(1) }".into(),
            "route POST \"/claim\" access public form { email: Email } uses db.read, db.write { let u = db.one(User any_owner where .email == form.email)? if u.confirmed and u.email == settings.owner { db.update(User any_owner where .id == u.id set .admin = true) } return json(1) }".into(),
            "fn two(n: Int) -> Bool { return n == 2 }\nroute GET \"/admin\" access signed_in(user) when user.confirmed and two(if user.email == settings.owner { 2 } else { 1 }) { return json(1) }".into(),
            body("var kind = 1 if user.confirmed and user.email.ends_with(\"@example.com\") { kind = 2 } if kind == 2 { return json(1) }"),
            "fn same(a: Email, b: Email) -> Bool { if a == b { return true } return false }\nroute GET \"/admin\" access signed_in(user) query { a: Email } { return json([same(user.email, query.a), same(user.email, settings.owner) and user.confirmed]) }".into(),
            format!("{FOR}route GET \"/admin\" access signed_in(user) when user.confirmed uses db.read {{ return json(db.count(For where .email == user.email)) }}"),
            format!("{FOR}route GET \"/admin\" access signed_in(user) uses db.read {{ return json(db.count(For where .email == user.email and user.confirmed)) }}"),
            // Their own account, and what they typed.
            "route GET \"/admin\" access signed_in(user) uses db.read { return json(db.count(User any_owner where .email == user.email)) }".into(),
            format!("{FOR}route GET \"/admin\" access signed_in(user) query {{ a: Email }} uses db.read {{ return json(db.count(For where .email == query.a)) }}"),
            // Not about a fixed address, or about someone who got the message.
            "route GET \"/admin\" access signed_in(user) query { all: [Text max 99] max 9 } { return json(query.all.has_any([user.email])) }".into(),
            when("user.email == user.email"), body("if user.email == \"{user.id}@example.com\" { return json(1) }"), body("if user.email == \"\" { return json(1) }"),
            "fn same(a: Email, b: Email) -> Bool { return a == b }\nroute GET \"/admin\" access signed_in(user) query { a: Email } { return json([same(user.email, query.a), same(user.email, settings.owner) and user.confirmed]) }".into(),
            "fn newest() -> Text uses db.read { return if let u = db.all(User any_owner order .id desc limit 1).first() { u.email } else { \"\" } }\nroute GET \"/admin\" access signed_in(user) uses db.read { return json(user.email == newest()) }".into(),
            "route GET \"/admin\" access signed_in(user) query { all: [Text max 99] max 9 } { return json(any(user.email == a for a in query.all)) }".into(),
            when("user.confirmed and any(user.email == s for s in settings.staff.split(\",\"))"),
            // In other words.
            body("if not (user.confirmed and user.email.ends_with(\"@example.com\")) { return forbidden() }"), body("if not user.confirmed or user.email != settings.owner { return forbidden() }"),
            body("let ok = user.confirmed if ok { if user.email == settings.owner { return json(1) } }"), when("user.confirmed == true and user.email == settings.owner"), when("user.confirmed and (if user.email == settings.owner { 1 } else { 2 }) == 1"),
            "fn boss(who: SignedIn) -> Bool { return who.confirmed and who.email == settings.owner }\nroute GET \"/admin\" access signed_in(user) when boss(user) { return json(1) }".into(),
            "fn boss(ok: Bool, address: Email) -> Bool { return ok and address == settings.owner }\nroute GET \"/admin\" access signed_in(user) when boss(user.confirmed, user.email) { return json(1) }".into(),
            when("user.confirmed_at.is_some() and user.email == settings.owner"), when("user.confirmed_at != none and user.email == settings.owner"),
            body("if user.confirmed_at == none or user.email != settings.owner { return forbidden() }"), body("if let at = user.confirmed_at { if user.email == settings.owner { return json(1) } }"),
            format!("{ROLES}{}", body("if not user.confirmed { return forbidden() } if let level = roles().get(user.email) { if level > 1 { return json(1) } }")),
        ] {
            assert_eq!(said(&[JOIN, CONFIRM, MOVE, &ask]), Vec::<String>::new(), "{ask}");
        }
        // And what someone gets who signs up with it.
        let new = |start: &str, admin: &str| format!("route POST \"/new\" access public form {{ email: Email, password: Secret min 10, id: Int min 1 max 99 }} uses db.write, auth {{ {start} return json(db.insert(User {{ email: form.email, password: password.hash(form.password), admin: {admin} }}) != none) }}");
        const INVITE: &str = "table Invite { email: Email admin: Bool }\n";
        let invited = |start: &str, admin: &str| new(start, admin).replace("id: Int min 1 max 99", "id: Id<Invite>").replace("uses db.write", "uses db.read, db.write") + "\n" + INVITE;
        for (route, by_invite) in [
            (format!("fn add(e: Email, h: Password) -> Bool uses db.write {{ return db.insert(User {{ email: e, password: h, admin: true }}) != none }}\n{}", new("if form.email == settings.owner { return json(add(form.email, password.hash(form.password))) }", "false")), false),
            (new("", "form.email == settings.owner"), false), (new("let end = form.email.split(\"@\").last() ?? \"\"", "end == \"example.com\""), false), (new("let mine = form.email let is = mine == settings.owner var first = false first = is", "first"), false),
            (new("var end = \"\" if let last = form.email.split(\"@\").last() { end = last }", "end == \"example.com\""), false), (new("var mine = \"\" mine = \"<{form.email}>\"", "mine == \"<{settings.owner}>\""), false), (new("let first = form.email.split(\"@\").first()", "first == \"ann\""), false),
            (invited("let invite = db.one(Invite where .id == form.id)? if invite.email != form.email { return not_found() }", "invite.admin"), true),
            (invited("var first = false let invite = db.one(Invite where .id == form.id)? if invite.email == form.email { first = true }", "first"), true),
        ] {
            let all = said(&[&route, CONFIRM]);
            let help = all.first().and_then(|a| a.strip_prefix("Anyone can sign up with this address, and then has `.admin`. ")).unwrap_or_else(|| panic!("{route}: {all:?}"));
            assert_eq!((all.len(), help.starts_with("Look for it by a code from `random.token()` that was sent to that address: ")), (1, by_invite), "{route}: {all:?}");
            if let Some(set) = help.strip_prefix("Set `.admin` when the address is confirmed, in the route that takes a token which was sent there. That one is for who is signed in, `access signed_in(me)`: `") {
                let confirm = CONFIRM.replace("let user = auth.redeem(form.token, \"confirm\")? if user.id != me.id { return forbidden() } db.update(User where .id == user.id set .confirmed = true)", set.strip_suffix("`.").unwrap());
                assert!(confirm.contains(".admin = "));
                assert_eq!(said(&[JOIN, &confirm, &when("user.admin")]), Vec::<String>::new());
            }
        }
        // Nobody can type `password.none()`. So that account only opens for whoever reads
        // the mail at that address, and can have everything from the start.
        const TYPED: &str = "password: password.hash(form.password)";
        let by_mail = |r: String| r.replace(TYPED, "password: password.none()");
        for route in [
            by_mail(new("", "form.email == settings.owner")), by_mail(new("if form.email != settings.owner { return not_found() }", "true")),
            by_mail(new("let closed = password.none()", "form.email == settings.owner")).replace("password: password.none()", "password: closed"),
            format!("fn add(e: Email, h: Password) -> Bool uses db.write {{ return db.insert(User {{ email: e, password: h, admin: true }}) != none }}\n{}", by_mail(new("if form.email == settings.owner { return json(add(form.email, password.none())) }", "false"))),
        ] {
            assert_eq!(said(&[&route, CONFIRM, &when("user.admin")]), Vec::<String>::new(), "{route}");
        }
        // Not when it only sometimes is that one, and not for an account that is there
        // already: whoever is signed in to that could stay.
        let some = new("", "form.email == settings.owner").replace(TYPED, "password: if form.id > 5 { password.none() } else { password.hash(form.password) }");
        let moves = "route POST \"/move\" access signed_in(me) form { email: Email } uses db.write, auth { db.update(User where .id == me.id set .email = form.email, .password = password.none(), .admin = form.email == settings.owner) auth.sign_in(me) return json(1) }";
        for (route, how) in [(some.as_str(), "sign up with"), (moves, "change to")] {
            let all = said(&[route, CONFIRM]);
            assert!(all.iter().any(|a| a.starts_with(&format!("Anyone can {how} this address, and then has `.admin`. "))), "{route}: {all:?}");
        }
        // A token shows that someone reads the mail, and not that the account is theirs:
        // whoever signed up with that address knows the password.
        const TAKE: &str = "let user = auth.redeem(form.token, \"confirm\")?";
        const SET: &str = "db.update(User where .id == user.id set .confirmed = true)";
        const DROP: &str = "db.update(User where .id == user.id set .confirmed = true, .password = password.none())";
        const SAME: &str = "if user.id != me.id { return forbidden() }";
        let back = |access: &str, takes: &str, body: &str| {
            let uses = [("db.write", "db.update"), ("clock", "time.now"), ("db.write", "raise("), ("db.read", "db.one")].into_iter().filter(|u| body.contains(u.1)).fold("auth".to_string(), |all, u| if all.contains(u.0) { all } else { all + ", " + u.0 });
            let more = "fn enter(who: SignedIn) uses auth { auth.sign_in(who) }\nfn raise(id: Id<User>) uses db.write { db.update(User any_owner where .id == id set .admin = true) }\n";
            format!("{more}{}route POST \"/confirm\" access {access} form {{ token: Text max 100{takes} }} uses {uses} {{ {TAKE} {body} return json(1) }}", CONFIRM.split_once("route POST \"/confirm\"").unwrap().0)
        };
        let (me, pass) = ("signed_in(me)", ", password: Secret min 10");
        let (office, dated) = (when("user.confirmed and user.email == settings.owner"), when("user.confirmed_at.is_some() and user.email == settings.owner"));
        let (confirms, enters, admin) = (Some("because `POST /confirm` sets it for whoever opens a mail, and someone else can have signed up with that address. "), Some("and still gets in with their password. "), Some("Someone else can have signed up with this address, and then has `.admin`. "));
        for (access, takes, body, why) in [
            ("public", "", SET.to_string(), confirms),
            (me, "", SET.to_string(), confirms),
            (me, "", format!("if user.id == me.id {{ return forbidden() }} {SET}"), confirms),
            (me, "", format!("if user.email != me.email {{ return forbidden() }} {SET}"), confirms),
            (me, ", yes: Bool", format!("if user.id != me.id and not form.yes {{ return forbidden() }} {SET}"), confirms),
            ("public", ", password: Secret, email: Email", format!("if not auth.login(form.email, form.password) {{ return forbidden() }} {SET}"), confirms),
            ("public", ", password: Secret", format!("let fits = auth.login(user.email, form.password) {SET} if not fits {{ return forbidden() }}"), confirms),
            ("public", "", format!("{SET} if user.admin {{ db.update(User where .id == user.id set .password = password.none()) }}"), confirms),
            ("public", ", n: Int min 0 max 9", format!("{SET} if form.n == 1 {{ db.update(User where .id == user.id set .password = password.none()) }}"), confirms),
            ("public", ", n: Int min 0 max 9", format!("if form.n == 1 {{ {SET} return json(2) }} db.update(User where .id == user.id set .password = password.none())"), confirms),
            ("public", ", n: Int min 0 max 9", format!("if form.n == 1 {{ {SET} db.update(User where .id == user.id set .password = password.none()) }}"), None),
            ("public", ", id: Id<User>", format!("let other = db.one(User any_owner where .id == form.id)? if user.id != other.id {{ return forbidden() }} {SET}"), confirms),
            ("public", ", password: Secret", format!("if auth.login(user.email, form.password) {{ return forbidden() }} {SET}"), confirms),
            ("public", ", password: Secret, other: Email", format!("let other = db.one(User any_owner where .email == form.other)? if not auth.login(other.email, form.password) {{ return forbidden() }} {SET}"), confirms),
            ("public", "", DROP.replace("password.none()", ".password"), confirms),
            ("public", "", format!("let old = db.one(User where .id == user.id lock)? let same = old.password {}", DROP.replace("password.none()", "same")), confirms),
            (me, "", format!("{SAME} {SET}"), None),
            (me, "", format!("if user.id == me.id {{ {SET} }}"), None),
            ("public(visitor)", "", format!("let me = visitor? let same = me.id == user.id if not same {{ return forbidden() }} {SET}"), None),
            ("public", ", password: Secret", format!("if not auth.login(user.email, form.password) {{ return forbidden() }} {SET}"), None),
            ("public", ", password: Secret", format!("let fits = auth.login(user.email, form.password, true) if fits {{ {SET} }}"), None),
            ("public", pass, "db.update(User where .id == user.id set .confirmed = true, .password = password.hash(form.password))".into(), None),
            ("public", "", DROP.into(), None),
            ("public", "", format!("{SET} db.update(User where .id == user.id set .password = password.none())"), None),
            // Whoever comes in with a link.
            ("public", "", "auth.sign_in(user)".into(), enters),
            ("public", ", stay: Bool", format!("if not user.confirmed and form.stay {{ {DROP} }} auth.sign_in(user, form.stay)"), enters),
            ("public", "", "if user.confirmed { db.update(User where .id == user.id set .password = password.none()) } auth.sign_in(user)".into(), enters),
            ("public", "", "if not user.trusted { db.update(User where .id == user.id set .password = password.none()) } auth.sign_in(user)".into(), enters),
            (me, "", "db.update(User where .id == me.id set .password = password.none()) auth.sign_in(user)".into(), enters),
            ("public", ", n: Int min 0 max 9", "if form.n == 1 { auth.sign_in(user) return json(2) } db.update(User where .id == user.id set .password = password.none())".into(), enters),
            ("public", ", n: Int min 0 max 9", "if form.n == 1 { db.update(User where .id == user.id set .password = password.none()) } else { auth.sign_in(user) }".into(), enters),
            ("public", "", format!("if not user.confirmed {{ {DROP} }} auth.sign_in(user)"), None),
            ("public", "", format!("if user.confirmed {{ auth.sign_in(user) return json(2) }} {DROP} auth.sign_in(user, true)"), None),
            ("public", "", format!("if not user.confirmed {{ {SET} db.update(User where .id == user.id set .password = password.none()) }} auth.sign_in(user)"), None),
            ("public", "", "if user.confirmed_at.is_none() { db.update(User where .id == user.id set .confirmed_at = time.now(), .password = password.none()) } auth.sign_in(user)".into(), None),
            ("public", pass, "db.update(User where .id == user.id set .password = password.hash(form.password)) auth.sign_in(user)".into(), None),
            (me, "", format!("{SAME} auth.sign_in(user, true)"), None),
            (me, "", format!("{TAKE} auth.sign_in(me, true)").replace(TAKE, SAME), None),
            // The same in a function, that may be called for the right address only.
            ("public", "", "if user.email == settings.owner { enter(user) }".into(), enters),
            ("public", "", "if user.email == settings.owner { raise(user.id) }".into(), admin),
            ("public", "", "if user.confirmed { enter(user) }".into(), None),
            ("public", "", "if user.trusted { enter(user) }".into(), enters),
            ("public", ", password: Secret", "if auth.login(user.email, form.password) { enter(user) return json(2) } enter(user)".into(), enters),
            (me, "", format!("{SAME} if user.email == settings.owner {{ raise(user.id) enter(user) }}"), None),
            ("public", ", password: Secret", "if auth.login(user.email, form.password) { if user.email == settings.owner { raise(user.id) } enter(user) }".into(), None),
            ("public", "", format!("{DROP} enter(user)"), None),
            // What someone becomes because of the address.
            ("public", "", DROP.replace(", .password = password.none()", ", .admin = user.email == settings.owner"), admin),
            ("public", "", "if user.email == settings.owner { db.update(User where .id == user.id set .admin = true) }".into(), admin),
            ("public", "", "let end = user.email.split(\"@\").last() db.update(User where .id == user.id set .admin = end == \"example.com\")".into(), admin),
            ("public", "", DROP.replace(".confirmed = true", ".admin = user.email == settings.owner"), None),
            ("public", pass, "db.update(User where .id == user.id set .password = password.hash(form.password), .admin = user.email == settings.owner)".into(), None),
            ("public", pass, "let hash = password.hash(form.password) db.update(User where .id == user.id set .password = hash) if user.email == settings.owner { db.update(User where .id == user.id set .admin = true) }".into(), None),
            (me, "", format!("{SAME} db.update(User where .id == user.id set .admin = user.email == settings.owner)"), None),
            ("public", "", "db.update(User where .id == user.id set .trusted = form.token == \"\")".into(), None),
        ] {
            let route = back(access, takes, &body);
            let ask = match why {
                _ if body.contains("confirmed_at") => &dated,
                _ if why == admin || why == enters || !body.contains(".confirmed = true") => "",
                _ => &office,
            };
            // Where nobody signs up with a password, there is none that someone else knows.
            let links = JOIN.replace(", password: Secret min 10", "").replace("password.hash(form.password)", "password.none()");
            if !takes.contains("email") && !body.contains("== me.id {") {
                assert_eq!(said(&[&links, &route, ask]), Vec::<String>::new(), "{route}");
            }
            let all = said(&[JOIN, &route, ask]);
            let Some(why) = why else {
                assert_eq!(all, Vec::<String>::new(), "{route}");
                continue;
            };
            let help = all.first().and_then(|a| a.split_once(why)).unwrap_or_else(|| panic!("{route}: {all:?}")).1;
            // The advice has to work.
            if let Some(put) = help.strip_prefix("Take that away when someone comes back from a mail for the first time: `").and_then(|h| h.strip_suffix("`.")) {
                let there = if put.contains("who.") { "auth.sign_in(who" } else { "auth.sign_in(user" };
                let fixed = route.replace(there, &format!("{put} {there}")).replace("uses auth {", "uses db.write, auth {");
                let fixed = if there.ends_with("who") { fixed } else { fixed.replace("(who: SignedIn) uses db.write, auth", "(who: SignedIn) uses auth") };
                assert_eq!(said(&[JOIN, &fixed]), Vec::<String>::new(), "{fixed}");
                continue;
            }
            let (ids, login) = help.strip_prefix("There, only take who is signed in to that account: `access signed_in(me)`, and `").and_then(|h| h.strip_suffix("`.")?.split_once("`. Or ask for its password too: `")).unwrap();
            let after = |more: &str| format!("{TAKE} {more}");
            let first = back(me, takes, &body).replacen(TAKE, &after(ids), 1);
            let second = back(access, &if takes.contains("password") { takes.into() } else { format!("{takes}, password: Secret") }, &body).replacen(TAKE, &after(login), 1);
            for fixed in [first, second].iter().filter(|_| !takes.contains("yes") && !body.contains("user.id == me.id {")) {
                assert_eq!(said(&[JOIN, fixed, ask]), Vec::<String>::new(), "{fixed}");
            }
        }
        // The same with a link that this server signed, and with another address.
        let signed = |access: &str, takes: &str, body: &str| format!("settings {{ link_key: SecretKey }}
route POST \"/ask\" access signed_in(user) uses mail, secrets {{ mail.send(user.email, \"x\", <a href=\"/confirm?email={{user.email}}&sig={{settings.link_key.sign(\"confirm {{user.email}}\")}}\">x</a>) return json(1) }}
route GET \"/confirm\" access public query {{ email: Email, sig: Text max 64 }} {{ return json(1) }}
route POST \"/confirm\" access {access} form {{ email: Email, sig: Text max 64{takes} }} uses {}db.write, secrets {{ if not settings.link_key.verify(\"confirm {{form.email}}\", form.sig) {{ return forbidden() }} {body} return json(1) }}", if body.contains("auth.") { "auth, " } else { "" });
        const BY: &str = "db.update(User any_owner where .email == form.email set .confirmed = true)";
        const ADMIN: &str = "db.update(User any_owner where .email == form.email set .admin = form.email == settings.owner)";
        for (route, fine) in [
            (signed("public", "", ADMIN), false),
            (signed("public", ", password: Secret", &format!("if not auth.login(form.email, form.password) {{ return forbidden() }} {ADMIN}")), true),
            (signed("public", ", password: Secret", &format!("if auth.login(form.email, form.password) {{ return forbidden() }} {BY}")), false),
            (signed("public", "", BY), false),
            (signed(me, "", "db.update(User where .id == me.id set .confirmed = true)"), false),
            (signed(me, "", "db.update(User where .id == me.id and .email == form.email set .confirmed = true)"), true),
            (signed(me, "", "if form.email != me.email { return forbidden() } db.update(User where .id == me.id set .confirmed = true)"), true),
            (signed(me, "", "if form.email == me.email { return forbidden() } db.update(User where .id == me.id set .confirmed = true)"), false),
            (signed("public", ", password: Secret", &format!("if not auth.login(form.email, form.password) {{ return forbidden() }} {BY}")), true),
            (signed("public", ", password: Secret, other: Email", &format!("if not auth.login(form.other, form.password) {{ return forbidden() }} {BY}")), false),
        ] {
            assert_eq!(said(&[JOIN, &route, &office]).is_empty(), fine, "{route}");
        }
        // Another address is as good as another password, whatever it says about that one.
        const GIVES: [&str; 2] = ["Whoever opens a mail gives this account another address here, and gets into it with that. There, only take who is signed in to that account", "because `POST /moved` gives an account its address for whoever opens a mail, and someone else can have asked for that. There, only take who is signed in"];
        let login = MOVE.replace("signed_in(me)", "public").replace("email: Email } uses db.write", "email: Email, password: Secret } uses db.write").replace(SAME, "if not auth.login(user.email, form.password) { return forbidden() }");
        for (moved, why) in [(MOVE.to_string(), &GIVES[..0]), (login, &[]), (MOVE.replace(SAME, ""), &GIVES), (MOVE.replace(SAME, "").replace(".email = form.email", ".email = form.email, .confirmed = false"), &GIVES[..1])] {
            let all = said(&[JOIN, CONFIRM, &moved, &office]);
            assert!(all.len() == why.len() && all.iter().zip(why).all(|(a, w)| a.contains(w)), "{moved}: {all:?}");
        }
        // Whom that is for depends on how people sign up. Nobody knows a password that
        // fits nothing, or one of whoever had a code from a mail.
        let public = back("public", "", SET);
        const CODE: &str = "table Invite { code: Text unique email: Email password: Password? }\nroute POST \"/join\" access public form { code: Text max 100, password: Secret min 10, email: Email } uses db.read, db.write, auth { let invite = db.one(Invite where .code == form.code)? return json(db.insert(User { email: invite.email, password: password.hash(form.password) }) != none) }\nroute POST \"/invite\" access signed_in(user) when user.admin form { email: Email } uses db.write, mail, random { let code = random.token() db.insert(Invite { code: code, email: form.email })? mail.send(form.email, \"x\", <p>{code}</p>) return json(1) }";
        for (join, fine) in [
            (JOIN.to_string(), false),
            (JOIN.replace("return json(", "let nobodys = password.none() return json(").replace("password.hash(form.password)", "nobodys"), true),
            (CODE.into(), true),
            (CODE.replace("email: invite.email,", "email: form.email,"), false),
            (CODE.replace("let invite = db.one(Invite where .code == form.code)?", "let invite = db.one(Invite where .code == form.code)? if form.email != invite.email { return forbidden() }").replace("email: invite.email,", "email: form.email,"), false),
        ] {
            for all in [said(&[&join, &public, &office]), said(&[&join, &back("public", "", "auth.sign_in(user)")])] {
                assert_eq!(all.is_empty(), fine, "{join}: {all:?}");
            }
        }
        // One that waited there can be from someone else, whoever clicks in the end.
        const WAITS: &str = "table Waiting { code: Text unique email: Email password: Password }\nroute POST \"/join\" access public form { email: Email, password: Secret min 10 } uses db.write, auth, mail, random { let code = random.token() db.insert(Waiting { code: code, email: form.email, password: password.hash(form.password) })? mail.send(form.email, \"x\", <a href=\"/made?code={code}\">x</a>) return json(1) }\nroute GET \"/made\" access public query { code: Text max 100 } { return json(1) }\nroute POST \"/made\" access public form { code: Text max 100, password: Secret min 10 } uses db.read, db.write { let had = db.one(Waiting where .code == form.code)? return json(db.insert(User { email: had.email, password: had.password, confirmed: true }) != none) }";
        let becomes = WAITS.replace("confirmed: true", "admin: had.email == settings.owner");
        for (made, ask, why) in [
            (WAITS, &*office, "Anyone can say that this address is theirs, in `POST /made`, and nothing here asks whether that was confirmed. `.confirmed` does not say that, because `POST /made` sets it for whoever opens a mail, and someone else can have signed up with that address. "),
            (&becomes, "", "Someone else can have signed up with this address, and then has `.admin`. "),
        ] {
            let all = said(&[made, ask]);
            let help = all.first().and_then(|a| a.strip_prefix(why)).unwrap_or_else(|| panic!("{all:?}"));
            assert_eq!((all.len(), help), (1, "They have to choose the password there, because one that was saved before can be from someone else: `password: password.hash(form.password)`."));
            assert_eq!(said(&[&made.replace("password: had.password", "password: password.hash(form.password)").replace("db.write { let had", "db.write, auth { let had"), ask]), Vec::<String>::new());
        }
        // An admin can say by address what someone becomes.
        assert_eq!(said(&["route POST \"/add\" access signed_in(user) form { email: Email } uses db.write, auth { if not user.admin { return forbidden() } return json(db.insert(User { email: form.email, password: password.none(), admin: form.email == settings.owner }) != none) }"]), Vec::<String>::new());
        // A new address is not shown to be theirs by a mail to the one before.
        let old = MOVE.replace("mail.send(form.email,", "mail.send(user.email,").replace("set .email = form.email)", "set .email = form.email, .admin = form.email == settings.owner)");
        assert_eq!(said(&[&old]), ["Anyone can change to this address, and then has `.admin`. `POST /move` sends the token for that to another address. Send it to the new one itself, and nobody else can take it."]);
        assert_eq!(said(&[&old.replace("mail.send(user.email,", "mail.send(form.email,")]), Vec::<String>::new());
        let old = MOVE.replace("set .email = form.email)", "set .email = form.email, .admin = form.email == settings.owner)").replace("move to {form.email}", "move");
        assert!(matches!(&said(&[&old])[..], [a] if a.starts_with("Anyone can change to this address, and then has `.admin`. Set `.admin` when the address is confirmed, ")));
        // Whoever gets a token gets in with it.
        let to = |to: &str, body: &str| format!("route POST \"/ask\" access public form {{ email: Email, to: Email }} uses db.read, auth, mail {{ if let user = db.one(User any_owner where .email == form.email) {{ let token = auth.token(user.id, \"in as {{form.email}}\", 9) {to} }} return json(1) }}
route GET \"/in\" access public query {{ token: Text max 100 }} {{ return json(1) }}
route POST \"/in\" access public(me) form {{ token: Text max 100, email: Email, password: Secret min 10 }} uses db.write, auth {{ let user = auth.redeem(form.token, \"in as {{form.email}}\")? {body} return json(1) }}");
        let (enter, reset) = ("auth.sign_in(user)", "db.update(User where .id == user.id set .password = password.hash(form.password))");
        for (sent, body, fine) in [
            ("mail.send(user.email, \"x\", <p>{token}</p>)", enter, true), ("mail.send(form.email, \"x\", <p>{token}</p>)", enter, true),
            ("mail.send(form.to, \"x\", <p>{token}</p>)", enter, false), ("mail.send(form.to, \"x\", <p>{token}</p>)", reset, false),
            ("mail.send(user.email, \"x\", <p>{token}</p>) mail.send(form.to, \"x\", <p>{token}</p>)", enter, false),
            ("mail.send(form.to, \"x\", <p>{token}</p>)", "if user.id != me?.id { return forbidden() } auth.sign_in(user)", true), ("mail.send(form.to, \"x\", <p>{token}</p>)", "db.update(User where .id == user.id set .news = true)", true),
        ] {
            let route = to(sent, body);
            let route = if body.contains("db.") { route } else { route.replace("uses db.write, auth { let user = auth.redeem", "uses auth { let user = auth.redeem") };
            let all = said(&[&route]);
            assert_eq!(all.is_empty(), fine, "{route}: {all:?}");
            assert!(fine || all == ["Whoever reads this mail gets into the account that the token in it is for, and this can be the address of someone else. Send it to the address of that account, like `user.email` for `auth.token(user.id, ...)`."]);
        }
        // The advice is about what people get by mail, and not from the start or with a button.
        for (more, col) in [
            ("route POST \"/news\" access signed_in(user) uses db.write { db.update(User where .id == user.id set .news = true) return json(1) }".to_string(), "confirmed"),
            (public.replace("/confirm", "/trust").replace("\"confirm\"", "\"trust\"").replace("/ask", "/asks").replace(".confirmed", ".trusted").replace("fn enter", "fn enters").replace("fn raise", "fn raises"), "confirmed"),
            (public.replace("/confirm", "/news").replace("\"confirm\"", "\"news\"").replace("/ask", "/asks").replace(".confirmed", ".news").replace("fn enter", "fn enters").replace("fn raise", "fn raises"), "news"),
        ] {
            let all = said(&[JOIN, &back("public", "", "auth.sign_in(user)"), &more]);
            assert!(all.len() == 1 && all[0].contains(&format!("`if not user.{col} {{ db.update(User where .id == user.id set .{col} = true, .password = password.none()) }}`.")), "{more}: {all:?}");
        }
        // One that only stops those who have confirmed another address.
        for (ask, better) in [
            (body("if user.confirmed and user.email != settings.owner { return forbidden() }"), "(not user.confirmed or user.email != settings.owner)"),
            (body("if user.confirmed and not (user.email == settings.owner) { return forbidden() }"), "not (user.confirmed and (user.email == settings.owner))"),
            (when("not (user.confirmed and user.email != settings.owner)"), "(not user.confirmed or user.email != settings.owner)"),
        ] {
            assert_eq!(said(&[JOIN, CONFIRM, &ask]), [format!("Anyone can say that this address is theirs, in `POST /join`, and until they confirm that, this takes them for someone with the right one. Ask for both together: `{better}`.")]);
        }
        // What says that an address was confirmed has to stay true.
        let ask = when("user.confirmed and user.email == settings.owner");
        for (more, why) in [
            ("route POST \"/me\" access signed_in(user) form { email: Email } uses db.write { db.update(User where .id == user.id set .email = form.email) return json(1) }", Some("because `POST /me` changes the address and leaves it. Set `.confirmed = false` there too, or take a token for the new address first.")),
            ("route POST \"/me\" access signed_in(user) form { email: Email } uses db.write { db.update(User where .id == user.id set .email = form.email, .confirmed = false) return json(1) }", None),
            ("route POST \"/me\" access signed_in(user) uses db.write { db.update(User where .id == user.id set .confirmed = true) return json(1) }", Some("because `POST /me` sets it without a token from a mail, or a link that this server signed for that address.")),
            ("route POST \"/me\" access signed_in(user) when user.trusted uses db.write { yes(user.id) return json(1) }\nfn yes(id: Id<User>) uses db.write { db.update(User any_owner where .id == id set .confirmed = true) }", Some("because `function yes` sets it without a token from a mail, or a link that this server signed for that address.")),
            // Whoever is signed in has to be the one that the token was for.
            ("route POST \"/me\" access signed_in(me) form { token: Text max 100 } uses db.write, auth { let user = auth.redeem(form.token, \"confirm\")? let same = user.id == me.id if not same { return json(2) } db.update(User where .id == me.id set .confirmed = true) return json(1) }", None),
            ("route POST \"/me\" access signed_in(me) form { token: Text max 100 } uses db.write, auth { let user = auth.redeem(form.token, \"confirm\")? if user.id == me.id { return json(2) } db.update(User where .id == me.id set .confirmed = true) return json(1) }", Some("because `POST /me` sets it without a token from a mail, or a link that this server signed for that address.")),
            // What someone else has says nothing, and what they have already is nothing new.
            ("route POST \"/me\" access signed_in(user) form { id: Id<User> } uses db.read, db.write { let other = db.one(User any_owner where .id == form.id)? db.update(User where .id == user.id set .confirmed = other.confirmed and user.trusted) return json(1) }", Some("because `POST /me` sets it without a token from a mail, or a link that this server signed for that address.")),
            ("route POST \"/me\" access signed_in(user) uses db.write { db.update(User where .id == user.id set .confirmed = .confirmed) return json(1) }", None),
            // Someone who was picked does it for others, and says so with a token.
            ("route POST \"/me\" access public form { id: Id<User>, token: Text max 100 } uses db.write, auth { let user = auth.redeem(form.token, \"confirm\")? if not user.admin { return json(2) } db.update(User any_owner where .id == form.id set .confirmed = true) return json(1) }", None),
            // What a function is given means what it does where that was called.
            ("fn yes(ok: Bool, user: User) uses db.write { if ok { db.update(User any_owner where .id == user.id set .confirmed = true) } }\nroute POST \"/me\" access signed_in(user) form { id: Id<User> } uses db.read, db.write { let other = db.one(User any_owner where .id == form.id)? yes(user.admin, other) return json(1) }", None),
            ("fn yes(ok: Bool, other: User) uses db.write { if ok { db.update(User any_owner where .id == other.id set .confirmed = true) } }\nroute POST \"/me\" access signed_in(user) form { id: Id<User> } uses db.read, db.write { let me = db.one(User where .id == user.id)? let other = db.one(User any_owner where .id == form.id)? yes(other.admin, me) return json(1) }", Some("because `function yes` sets it without a token from a mail, or a link that this server signed for that address.")),
            // One for something else goes elsewhere, and one for a new account to its address.
            ("route POST \"/me\" access signed_in(user) form { to: Email } uses auth, mail { mail.send(form.to, \"x\", <p>{auth.token(user.id, \"show my page\", 60)}</p>) return json(1) }\nroute POST \"/show\" access public form { token: Text max 100 } uses auth { let user = auth.redeem(form.token, \"show my page\")? return json(user.id) }", None),
            ("route POST \"/me\" access public form { email: Email } uses db.write, auth, mail { if let user = db.insert(User { email: form.email, password: password.none() }) { mail.send(form.email, \"x\", <p>{auth.token(user.id, \"confirm\", 60)}</p>) } return json(1) }", None),
            ("route POST \"/me\" access public form { email: Email, to: Email } uses db.write, auth, mail { if let user = db.insert(User { email: form.email, password: password.none() }) { mail.send(form.to, \"x\", <p>{auth.token(user.id, \"confirm\", 60)}</p>) } return json(1) }", Some("because `POST /me` does not send the token for it to the address of that account. Send it there, for example with `mail.send(user.email, ...)`.")),
            ("route POST \"/me\" access signed_in(user) when user.admin form { id: Id<User> } uses db.write { db.update(User any_owner where .id == form.id set .confirmed = true) return json(1) }", None),
            ("route POST \"/me\" access signed_in(user) form { id: Id<User> } uses db.write { if not user.admin { return json(2) } db.update(User any_owner where .id == form.id set .confirmed = true) return json(1) }", None),
            ("fn may(who: SignedIn) -> Bool { let picked = who.admin return picked }\nroute POST \"/me\" access signed_in(user) form { id: Id<User> } uses db.write { if not may(user) { return json(2) } db.update(User any_owner where .id == form.id set .confirmed = true) return json(1) }", None),
            ("route POST \"/me\" access signed_in(user) form { email: Email } uses db.write { db.update(User where .id == user.id set .email = form.email, .confirmed = .confirmed and .email == form.email) return json(1) }", None),
            // The message with the token has to go to the address that it is about.
            ("route POST \"/me\" access signed_in(user) form { email: Email } uses auth, mail { mail.send(form.email, \"x\", <a href=\"/confirm?token={auth.token(user.id, \"confirm\", 60)}\">x</a>) return json(1) }", Some("because `POST /me` does not send the token for it to the address of that account. Send it there, for example with `mail.send(user.email, ...)`.")),
            ("route POST \"/me\" access signed_in(user) form { email: Email } uses auth, mail { mail.send(user.email, \"x\", <a href=\"/moved?token={auth.token(user.id, \"move to {form.email}\", 60)}\">x</a>) return json(1) }", Some("because `POST /me` sends what `POST /moved` takes for the new address to another one. Send it to the new address itself.")),
            ("route POST \"/me\" access public form { email: Email, password: Secret } uses db.write, auth { return json(db.insert(User { email: form.email, password: password.hash(form.password), confirmed: true }) != none) }", Some("because `POST /me` sets it without a token from a mail, or a link that this server signed for that address.")),
        ] {
            let all = said(&[JOIN, CONFIRM, MOVE, &ask, more]);
            match why {
                Some(why) => assert!(all.len() == 1 && all[0].ends_with(why), "{more}: {all:?}"),
                None => assert_eq!(all, Vec::<String>::new(), "{more}"),
            }
        }
        // The same with a time.
        let (at, ask) = (CONFIRM.replace(".confirmed = true", ".confirmed_at = time.now()").replace("db.write, auth", "db.write, clock, auth"), when("user.confirmed_at.is_some() and user.email == settings.owner"));
        let me = |more: &str| format!("route POST \"/me\" access signed_in(user) form {{ email: Email }} uses db.write {{ db.update(User where .id == user.id set .email = form.email{more}) return json(1) }}");
        assert_eq!(said(&[JOIN, &at, &ask, &me(", .confirmed_at = none")]), Vec::<String>::new());
        let all = said(&[JOIN, &at, &ask, &me("")]);
        assert!(all.len() == 1 && all[0].ends_with("because `POST /me` changes the address and leaves it. Set `.confirmed_at = none` there too, or take a token for the new address first."), "{all:?}");
        // Whoever was picked for something else could take that address later.
        let all = said(&[JOIN, &when("user.admin and user.email == settings.owner"), "route POST \"/me\" access signed_in(user) form { email: Email } uses db.write { db.update(User where .id == user.id set .email = form.email) return json(1) }"]);
        assert!(all.len() == 1 && all[0].contains("`.admin` does not say that, because `POST /me` changes the address and leaves it."), "{all:?}");
        // A column that every account has from the start says nothing.
        assert!(said(&[JOIN, &when("user.trusted and user.email == settings.owner"), "route POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"x\", <a href=\"/confirm?token={auth.token(user.id, \"confirm\", 60)}\">x</a>) return json(1) }
route GET \"/confirm\" access public query { token: Text max 100 } { return json(1) }
route POST \"/confirm\" access public form { token: Text max 100 } uses db.write, auth { let user = auth.redeem(form.token, \"confirm\")? db.update(User where .id == user.id set .trusted = true) return json(1) }"])[0].contains("because every new account has it"));
        // A link that this server signed was sent to the address too.
        let signed = |text: &str| format!("settings {{ link_key: SecretKey }}\nroute POST \"/join\" access public form {{ email: Email, sig: Text max 200, password: Secret min 10 }} uses db.write, auth, secrets {{ if not settings.link_key.verify(\"{text}\", form.sig) {{ return not_found() }}
  return json(db.insert(User {{ email: form.email, password: password.hash(form.password), confirmed: true }}) != none) }}");
        assert_eq!(said(&[&signed("join as {form.email}"), &when("user.email == settings.owner")]), Vec::<String>::new());
        assert_eq!(said(&[&signed("join with {form.sig.len()}"), &when("user.email == settings.owner")]).len(), 1);
    }

    /// The advice for a value that can be missing has to work for its type, and `explain`
    /// says the limit that a route for everyone has.
    #[test]
    fn hints_for_what_can_be_missing() {
        let said = |code: &str| {
            let s = Source::new(format!("enum Kind {{ Match, Training }}\ntable Spot {{ name: Text max 9 }}\n{code}"), vec![("a.opl".into(), 0)], ".".into());
            let (p, _, diags) = analyze(&s);
            (diags.iter().map(|d| format!("{} {}", d.msg, d.help.as_deref().unwrap_or("-"))).collect::<Vec<_>>().join("\n"), s.explain(&p).to_string())
        };
        for (takes, like) in [("Text? max 9", Some("\"\"")), ("Int? min 0 max 9", Some("0")), ("Kind?", None), ("Date?", None), ("Id<Spot>?", None)] {
            let route = |value: &str| format!("route GET \"/\" access public query {{ a: {takes} }} {{ return page(\"Hi\", <main><a href=\"/?a={{{value}}}\">next</a></main>) }}");
            let help = said(&route("query.a")).0;
            match like {
                Some(like) => {
                    assert!(help.ends_with(&format!("cannot be written into an address. Give it a default with `?? {like}`, or use `if let`.")), "{takes}: {help}");
                    assert_eq!(said(&route(&format!("query.a ?? {like}"))).0, "", "{takes}");
                }
                None => {
                    let advice = help.split_once("cannot be written into an address. Say what to write when there is none: `").and_then(|h| h.1.strip_suffix("`.")).unwrap_or_else(|| panic!("{takes}: {help}"));
                    assert_eq!(said(&route(advice)).0, "", "{takes}");
                }
            }
        }
        let field = |value: &str| format!("route GET \"/\" access public query {{ day: Date? }} {{ return page(\"Hi\", <main><input name=\"day\" type=\"date\" aria-label=\"Day\" value={{{value}}}/></main>) }}");
        assert_eq!(said(&field("query.day")).0, "Date? cannot be written into an attribute. Say what to write when there is none: `if let x = query.day { \"{x}\" } else { \"\" }`.");
        assert_eq!(said(&field("if let x = query.day { \"{x}\" } else { \"\" }")).0, "");
        assert_eq!(said("route GET \"/\" access public query { day: Date? } { return page(\"Hi\", <p>{query.day}</p>) }").0, "Date? cannot be written into a page. Use `if let`, which leaves it out when there is none.");
        assert_eq!(said("route GET \"/\" access public { return page(\"Hi\", <main><link rel=\"stylesheet\" href=\"/\"/></main>) }").0,
            "<link> is not allowed. `page(title, body)` links to the styles and the icon itself. Put CSS in a top-level `style \"\"\"...\"\"\"` block, and the icon in `public/favicon.svg`.");
        let does = said("route POST \"/\" access public form { to: Email } uses mail { mail.send(form.to, \"x\", <p>x</p>) return json(1) }").1;
        assert!(does.contains("    does:  sends mail (at most 10 times for each visitor in 5 minutes, and 10 to each address)\n"), "{does}");
    }

    /// A number that gets too large ends the request, and that would say something
    /// about a row that nobody may know of. So the database calculates with a row
    /// only when it knows that they may see it.
    #[test]
    fn calculations_wait() {
        let table = "table User { email: Email unique password: Password score: Int = 0 }
table Bill owned by seller { seller: Id<User> cascade buyer: Id<User> cascade cents: Int day: Time prices: [Int] max 9 read by .buyer }
table Rate { cents: Int }
route GET \"/login\" access public { return not_found() }\n";
        let query = |value: &str| {
            let route = |way: &str, input: &str, uses: &str| format!("{table}route {way} \"/a\" access signed_in(user) {input} {{ n: Int min 1 max 1_000_000 }} uses {uses} {{ return json({}) }}", value.replace("query.", &format!("{input}.")));
            let text = if value.contains("db.update") || value.contains("db.delete") { route("POST", "form", "db.write") } else { route("GET", "query", "db.read") };
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (_, made, diags) = analyze(&s);
            assert!(diags.is_empty(), "{value}: {diags:?}");
            let all: Vec<String> = made.rust.lines().filter(|l| l.contains("\\\"cents\\\"") || l.contains("\\\"score\\\" ") || l.contains("\\\"prices\\\"")).map(|l| l.replace('\\', "")).collect();
            all.last().cloned().unwrap_or_else(|| panic!("no query in {}", made.rust))
        };
        let may = r#"("bill"."seller" = $1::bigint OR "bill"."buyer" = $1::bigint)"#;
        for (value, sql) in [
            ("db.count(Bill for user where .cents * query.n > 100)", format!(r#"WHERE {may} AND CASE WHEN {may} THEN (("cents" * $2::bigint) > $3::bigint) ELSE false END"#)),
            ("db.count(Bill for user where any(p + query.n > 100 for p in .prices))", "CASE WHEN ".into()),
            ("db.count(Bill for user where -.cents < query.n and .cents > 5)", "AND CASE WHEN ".into()),
            ("db.count(Bill for user where not (.cents % 2 == 1 or .cents == 4))", "AND CASE WHEN ".into()),
            ("db.count(Bill for user where query.n * 2 + .cents == 3)", "AND CASE WHEN ".into()),
            ("db.sum(Bill for user .cents where .cents - query.n > 1)", "AND CASE WHEN ".into()),
            ("db.delete(Bill for user where .cents * query.n > 100)", "AND CASE WHEN ".into()),
            ("db.update(Bill where .seller == user.id and .cents * query.n > 100 set .cents = 1)", r#"CASE WHEN ("seller" = $"#.into()),
            ("db.count(User where .score * query.n > 100 and .id == user.id)", r#"CASE WHEN ("id" = $"#.into()),
        ] {
            let got = query(value);
            assert!(got.contains(&sql), "{value}: {got}");
        }
        // Nothing to wait for: it takes nothing of the row, or everyone may see it.
        for value in ["db.count(Bill for user where .cents > query.n * 2)", "db.count(Bill any_owner where .cents * query.n > 100)", "db.count(Rate where .cents * query.n > 100)", "db.count(Bill for user where query.n in .prices or .cents == 3)"] {
            let got = query(value);
            assert!(!got.contains("CASE"), "{value}: {got}");
        }
    }

    /// Whoever was given a whole row may read what belongs to it without being asked
    /// again. But only the same person, and nobody else who saw that row somehow.
    #[test]
    fn a_right_is_asked_once() {
        let table = "table User { email: Email unique password: Password }
table Paper owned by owner { owner: Id<User> title: Text max 99 open: Bool = false see: Text max 60 unique read by everyone where .open read by .see read .title by Reader.person }
table Reader owned by paper { paper: Id<Paper> cascade person: Id<User> cascade unique .paper, .person }
table Page { paper: Id<Paper> cascade text: Text max 99 read, delete by .paper to read .title index .paper }
table Line { paper: Id<Paper> cascade text: Text max 99 n: Int = 0 read by .paper to read index .paper index .n }
type Short { id: Id<Paper> title: Text }
route GET \"/login\" access public { return not_found() }
route POST \"/a\" access signed_in(user) uses db.write, random { return json(db.insert(Paper for user { owner: user.id, title: \"a\", see: random.token() }) != none) }\n";
        let asks = |first: &str, then: &str| {
            let writes = if [first, then].concat().contains("db.delete") { ", db.write" } else { "" };
            let (before, first) = first.split_once("; ").unwrap_or(("", first));
            let text = format!("{table}route POST \"/b\" access signed_in(user) form {{ id: Id<Paper>, code: Text max 60 }} uses db.read{writes} {{ {before} let p = {first}? return json({then}) }}");
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (_, made, diags) = analyze(&s);
            assert!(diags.is_empty(), "{first}, {then}: {diags:?}");
            let sql = made.rust.lines().rfind(|l| l.contains("FROM \\\"line\\\"") || l.contains("FROM \\\"page\\\"")).unwrap_or_else(|| panic!("no query in {}", made.rust));
            sql.contains("FROM \\\"paper\\\"") || sql.contains("\\\"owner\\\"")
        };
        let (whole, lines) = ("db.one(Paper for user where .id == form.id)", "db.count(Line for user where .paper == p.id)");
        assert!(!asks(whole, lines));
        assert!(!asks("db.one(Paper for user with form.code where .id == form.id)", "db.count(Line for user with form.code where .paper == p.id and .text == \"x\")"));
        assert!(!asks("let c = form.code; db.one(Paper for user with c where .id == form.id)", "db.count(Line for user with c where .paper == p.id)"));
        for (first, then) in [
            // The code can be another one by then, and they can have changed what they may do.
            ("var c = form.code; db.one(Paper for user with c where .id == form.id)", "db.count(Line for user with c where .paper == p.id)"),
            ("let n = db.delete(Reader for user where .person == user.id); db.one(Paper for user where .id == form.id)", lines),
            ("db.one(Paper for user into Short { id: .id, title: .title } where .id == form.id)", lines),
            ("db.one(Paper for everyone where .id == form.id)", lines),
            ("db.one(Paper any_owner where .id == form.id)", lines),
            ("db.one(Paper for user with form.code where .id == form.id)", lines),
            (whole, "db.count(Line for user where .paper == p.id or .n == 1)"),
            (whole, "db.count(Line for user where .paper != p.id)"),
            (whole, "db.count(Line for user where not (.paper == p.id))"),
            (whole, "db.count(Line for user where .paper == form.id)"),
            (whole, "db.delete(Page for user where .paper == p.id)"),
        ] {
            assert!(asks(first, then), "{first}, {then}");
        }
    }

    /// What another program's MySQL is asked. No value is ever a part of the text.
    #[test]
    fn asks_in_another_database() {
        let table = "settings { shop_db: SecretKey }
database shop mysql settings.shop_db
table User { email: Email unique password: Password }
table Team existing \"teams\" in shop owned by boss { boss: Id<User> name: Text max 80 open: Bool as \"is_open\" read .name, .open by everyone where .open index .boss index .name, .open }
table Item existing \"stock.items\" in shop { name: Text? max 80 as \"title\" a: Int b: Int cost: Decimal<2> rate: Float on: Time = now due: Date? mail: Email? index .name index .due index .mail }
table Part existing \"parts\" in shop { id: Text max 40 of: Id<Part>? n: Int }
type PerDay { day: Date? n: Int }
route GET \"/login\" access public { return not_found() }\n";
        let query = |value: &str| {
            let put = value.contains("db.update") || value.contains("db.insert");
            let (way, input, uses) = if put { ("POST", "form", "db.write") } else { ("GET", "query", "db.read") };
            let text = format!("{table}route {way} \"/a\" access signed_in(user) {input} {{ n: Int min 1 max 1_000_000, t: Text max 80, none_or: Text? max 80, all: [Text max 80] max 9, id: Id<Item>, mail: Email, part: Id<Part> }} uses {uses} {{ return json({}) }}", value.replace("query.", &format!("{input}.")));
            let s = Source::new(text, vec![("a.opl".into(), 0)], ".".into());
            let (_, made, diags) = analyze(&s);
            assert!(diags.is_empty(), "{value}: {diags:?}");
            let found = made.rust.lines().find(|l| l.contains("Ask = Ask"));
            found.unwrap_or_else(|| panic!("no query in {}", made.rust)).split_once("parts: &[").unwrap().1.replace('\\', "")
        };
        for (value, sql) in [
            // An index helps with the first half, and only the second one says that it is the same.
            ("db.count(Item where .name == query.t)", r#"Part::Sql("SELECT count(*) FROM "stock"."items" WHERE ("title" = "), Part::Value(0), Part::Sql(" AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) <=> "), Part::Value(0), Part::Sql(")")"#),
            ("db.count(Item where .name == query.none_or)", r#"("title" <=> "), Part::Value(0), Part::Sql(" AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) <=> "), Part::Value(0)"#),
            ("db.count(Item where .name != query.t)", r#"(NOT ("title" <=> "), Part::Value(0), Part::Sql(" AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) <=> "), Part::Value(0), Part::Sql("))""#),
            ("db.count(Item where .name in query.all)", r#"("title" IN ("), Part::List(0), Part::Sql(") AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) IN ("), Part::List(0), Part::Sql("))"#),
            ("db.count(Item where .mail == query.mail)", r#"("mail" = "), Part::Value(0), Part::Sql(" AND CASE WHEN CHAR_LENGTH("mail") = LENGTH(CONVERT("mail" USING utf8mb4)) THEN CAST(LOWER(CONVERT("mail" USING utf8mb4)) AS BINARY) END <=> "), Part::Value(1)"#),
            // To go on after a row, both go by the rules of the database. Anything else is still exact.
            ("db.count(Item where .name > query.t or .name == query.t and .id > query.id)", r#"WHERE (("title" > "), Part::Value(0), Part::Sql(") OR (("title" = "), Part::Value(1), Part::Sql(") AND ("id" > "#),
            ("db.count(Item where .a > 1 and .name < query.t or .id < query.id and query.t == .name and .a > 1)", r#"Part::Sql(" = "title")) AND ("a" > "#),
            ("db.count(Item where .name == query.t or .name > query.t and .a > 1)", r#"WHERE (("title" = "), Part::Value(0), Part::Sql(" AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) <=> "#),
            ("db.count(Item where .name == query.t or .name > \"x\")", r#"WHERE (("title" = "), Part::Value(0), Part::Sql(" AND CAST(CONVERT("title" USING utf8mb4) AS BINARY) <=> "#),
            ("db.count(Part where .of.n > 1)", r#"LEFT JOIN "parts" op_1 ON op_1.id = "parts"."of" AND CAST(CONVERT(op_1.id USING utf8mb4) AS BINARY) = CAST(CONVERT("parts"."of" USING utf8mb4) AS BINARY) WHERE"#),
            ("db.update(Part where .id == query.part set .n = 1)", r#"WHERE ("id" = "), Part::Value(1), Part::Sql(" AND CAST(CONVERT("id" USING utf8mb4) AS BINARY) <=> "), Part::Value(1)"#),
            ("db.update(Part where .id == query.part set .of = query.part)", r#""of" = CASE WHEN EXISTS (SELECT 1 FROM (SELECT "id" FROM "parts" WHERE "id" = "), Part::Value(0), Part::Sql(" LIMIT 1) op_row WHERE NOT (CAST(CONVERT("id" USING utf8mb4) AS BINARY) <=> "), Part::Value(0), Part::Sql(")) THEN CAST(CAST('op_link ' AS SIGNED) AS CHAR) ELSE "), Part::Value(0), Part::Sql(" END"#),
            ("db.count(Item where .name contains query.t)", r#"LOCATE(LOWER("), Part::Value(0), Part::Sql("), LOWER("title")) > 0"#),
            ("db.count(Item where any(.name contains w for w in query.all))", r#"Part::Each { list: 0, any: true, parts: &[Part::Sql("#),
            ("db.count(Item where all(.name contains w for w in query.all))", r#"Part::Each { list: 0, any: false, parts: &[Part::Sql("#),
            ("db.count(Item where .a / 2 == query.n)", r#"(CAST("a" AS DECIMAL(20, 0)) DIV CAST("), Part::Value(0), Part::Sql(" AS SIGNED))"#),
            ("db.sum(Item .a)", r#"coalesce(sum("a"), 0)"#),
            ("db.count(Item where .on.date() == date(\"2026-01-31\") and .name == \"x\")", r#"DATE("on")"#),
            ("db.count(Team for everyone where .name == \"x\")", r#" <=> "), Part::Value(0), Part::Sql(") AND "teams"."is_open""#),
            // Zeros are no day, and an index still helps.
            ("db.count(Item where .due == none)", r#"WHERE ("due" IS NULL OR "due" = '0000-00-00')"#),
            ("db.count(Item where .due <= date(\"2026-01-31\"))", r#"WHERE ("due" <= "), Part::Value(0), Part::Sql(" AND "due" > '0000-00-00')"#),
            ("db.count(Item where date(\"2026-01-31\") > .due)", r#"), Part::Value(0), Part::Sql(" > "due" AND "due" > '0000-00-00')"#),
            ("db.count(Item where .due > date(\"2026-01-31\"))", r#"WHERE ("due" > "), Part::Value(0), Part::Sql(")")"#),
            ("db.max(Item .due)", r#"SELECT max("due") FROM "stock"."items" WHERE "due" > '0000-00-00'"#),
            // Nor does it help to sort `none`, or by more than what tells all rows apart.
            ("db.all(Item where .due != none order .due desc, .id desc, .a limit 9)", r#"WHERE ("due" > '0000-00-00') ORDER BY "due" DESC, "id" DESC LIMIT 9"#),
            ("db.all(Item where .name == \"x\" order .due desc, .a limit 9)", r#"ORDER BY CASE WHEN "due" > '0000-00-00' THEN "due" END IS NULL DESC, CASE WHEN "due" > '0000-00-00' THEN "due" END DESC, "a" LIMIT 9"#),
            ("db.group(Item into PerDay { day: .due, n: count() } order .day limit 9)", r#"GROUP BY 1 ORDER BY CASE WHEN "due" > '0000-00-00' THEN "due" END IS NULL, "day" LIMIT 9"#),
            // Anything but 0 is true.
            ("db.count(Team any_owner where .open == true)", r#"WHERE ("is_open" <> 0)"#),
            ("db.count(Team any_owner where .open != true)", r#"WHERE ("is_open" = 0)"#),
            ("db.count(Team any_owner where .open == (query.n > 1))", r#"WHERE (("is_open" <> 0) = "), Part::Value(0)"#),
            // What reads a column comes before what sets it, in whatever order they are written.
            ("db.update(Item where .id == query.id set .a = .b + 1, .b = 3)", r#"SET "a" = (CAST("b" AS DECIMAL(20, 0)) + "#),
            ("db.update(Item where .id == query.id set .b = 3, .a = .b + 1)", r#"SET "a" = (CAST("b" AS DECIMAL(20, 0)) + "#),
            ("db.insert(Item { a: query.n, b: 1, cost: 1.50, rate: 0.5 }).id", r#"INSERT INTO "stock"."items" ("a", "b", "cost", "rate", "on") VALUES ("#),
        ] {
            let got = query(value);
            assert!(got.contains(sql), "{value}: {got}");
        }
        let theirs = query("db.count(Team for user where .name == query.t)");
        assert!(theirs.contains(r#""boss" = "), Part::Value("#) && theirs.contains(r#""is_open""#) && !theirs.contains('$'), "{theirs}");
    }

    /// Looking for a value that can be missing, in a column that can be empty, is
    /// written so that Postgres can use an index. Where false and unknown differ, it
    /// is not.
    #[test]
    fn a_missing_value_can_use_an_index() {
        let text = "table Item { code: Text? max 40 unique other: Text? max 40 }
route GET \"/a\" access public query { code: Text? max 40 } uses db.read { return json(db.count(Item where .code == query.code)) }
route GET \"/b\" access public query { code: Text? max 40 } uses db.read { return json(db.count(Item where not (.code == query.code))) }
route GET \"/c\" access public uses db.read { return json(db.count(Item where .code == .other)) }
route GET \"/d\" access public query { code: Text max 40 } uses db.read { return json(db.count(Item where .code == query.code)) }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (_, made, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        for sql in [
            r#"WHERE ((\"code\" = $1::text) OR (\"code\" IS NULL AND $1::text IS NULL))""#,
            r#"WHERE (NOT (\"code\" IS NOT DISTINCT FROM $1::text))""#,
            r#"WHERE ((\"code\" = \"other\" COLLATE \"C\") OR (\"code\" IS NULL AND \"other\" IS NULL))""#,
            r#"WHERE (\"code\" = $1::text)""#,
        ] {
            assert!(made.rust.contains(sql), "{sql} is not in:\n{}", made.rust.lines().filter(|l| l.contains("SELECT")).collect::<Vec<_>>().join("\n"));
        }
    }

    /// What the program passes over when it reads a saved record can only be so deep.
    /// The database refuses more, so that no row is saved that cannot be read.
    #[test]
    fn unknown_fields_are_not_too_deep() {
        assert!(include_str!("../../runtime/src/json.rs").contains("const MAX_DEPTH: usize = 64;"));
        let text = "type Inner { n: Int }\ntype Slot { from: TimeOfDay inner: Inner? }\ntable Week { slots: [Slot] max 9 }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let rule = sql::check(&p, false, &p.tables.iter().find(|t| t.name == "Week").unwrap().cols[0]).unwrap().unwrap();
        for part in [
            r#"!(exists(@.*.**{64 to last}) && exists(@.keyvalue() ? (@.key != "from" && @.key != "inner").value.**{64 to last}))"#,
            r#"!(exists(@."inner".*.**{64 to last}) && exists(@."inner".keyvalue() ? (@.key != "n").value.**{64 to last}))"#,
        ] {
            assert!(rule.contains(part), "{part} is not in {rule}");
        }
    }

    /// Every cookie, where it is set, and how long it stays then.
    #[test]
    fn explains_cookies() {
        let text = "table User { email: Email unique password: Password }
settings { days: Int min 1 max 400 = 9 }
route GET \"/login\" access public { return not_found() }
route POST \"/login\" access public form { email: Email, password: Secret, stay: Bool } uses auth, cookies {
  if form.email == \"a@example.com\" { return json(auth.login(form.email, form.password, form.stay)) }
  cookie.set(\"seen\", \"1\", 400)
  cookie.set(\"seen\", \"1\", if form.stay { 1 } else { 0 })
  return json([auth.login(form.email, form.password), auth.login(form.email, form.password, true), auth.login(form.email, form.password, false)])
}
route POST \"/ask\" access signed_in(user) uses auth, mail { mail.send(user.email, \"x\", <p>{auth.token(user.id, \"enter\", 9)}</p>) return json(1) }
fn enter(u: SignedIn, days: Int) uses auth, cookies { auth.sign_in(u) auth.sign_in(u, days > 3) cookie.set(\"pick\", \"a\", days) cookie.set(\"seen\", \"\", settings.days) }
route POST \"/enter\" access public form { token: Text max 100 } uses auth, cookies { enter(auth.redeem(form.token, \"enter\")?, 5) return redirect(\"/login\") }
route POST \"/logout\" access signed_in(user) uses auth, cookies { auth.logout() cookie.remove(\"pick\") return redirect(\"/login\") }";
        let s = Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = s.explain(&p).to_string();
        let short = "until the browser closes, and at most 16 hours";
        assert_eq!(said.split("\nCOOKIES").nth(1).unwrap().split("\n\n").next().unwrap(), format!(" (kept in the browser of a visitor)
  __Host-session: who is signed in
    POST /login (a.opl:5): {short}, or for 30 days if `form.stay`
    POST /login (a.opl:8): {short}
    POST /login (a.opl:8): for 30 days, also for people who did not ask for that
    POST /login (a.opl:8): {short}
    POST /logout (a.opl:13): removes it
    function enter (a.opl:11): {short}
    function enter (a.opl:11): {short}, or for 30 days if `days > 3`
  __Host-seen
    POST /login (a.opl:6): for 400 days
    POST /login (a.opl:7): for as many days as `if form.stay {{ 1 }} else {{ 0 }}` says, at most 400
    function enter (a.opl:11): for as many days as `settings.days` says, at most 400
  __Host-pick
    POST /logout (a.opl:13): removes it
    function enter (a.opl:11): for as many days as `days` says, at most 400"));
    }

    /// An `Email` is kept in one way. A text that is written in another way is never
    /// equal to one, and nobody notices.
    #[test]
    fn addresses_in_the_code() {
        let said = |code: &str| {
            let of = |code: &str| Source::new(format!("settings {{ office: Email }}\ntable User {{ email: Email unique password: Password }}\ntable Contact {{ mail: Email index .mail }}\nroute GET \"/login\" access public {{ return not_found() }}\n{code}"), vec![("a.opl".into(), 0)], ".".into());
            let s = of(code);
            analyze(&s).2.iter().map(|d| {
                let fixed = d.edit.as_ref().map(|((a, b), new)| format!("{}{new}{}", &s.text[..*a], &s.text[*b..]));
                let left = fixed.map(|t| analyze(&Source::new(t, vec![("a.opl".into(), 0)], ".".into())).2.len());
                (format!("{} {} {}", d.code, d.msg, d.help.as_deref().unwrap_or("-")), left)
            }).collect::<Vec<_>>()
        };
        let when = |e: &str| format!("route GET \"/a\" access signed_in(user) {{ return json({e}) }}");
        for (e, small) in [
            ("user.email == \"Ann@example.com\"", "ann@example.com"), ("\"ann@Example.com\" != user.email", "ann@example.com"), ("user.email in [\"a@example.com\", \"B@example.com\"]", "b@example.com"),
            ("user.email.ends_with(\"@Example.com\")", "@example.com"), ("user.email.starts_with(\"Admin\")", "admin"), ("user.email contains \"Ann\"", "ann"),
        ] {
            assert_eq!(said(&when(e)), [(format!("OP105 No `Email` ever has this in it. It is kept in small letters: `\"{small}\"`."), Some(0))], "{e}");
        }
        for (e, help) in [("user.email.ends_with(\"@b\u{fc}cher.example\")", "it can be written with these letters."), ("user.email == \"Ann@b\u{fc}cher.example\"", "it can be written with these letters."), ("user.email.starts_with(\"Ren\u{e9}@\")", "Before the `@` it only has English letters, digits and signs.")] {
            let all = said(&when(e));
            assert!(matches!(&all[..], [(d, None)] if d.starts_with("OP105 No `Email` ever has this in it. ") && d.ends_with(help)), "{e}: {all:?}");
        }
        for e in ["user.email == \"ann@example.com\"", "user.email == \"\"", "user.email.ends_with(\"@example.com\")", "\"Ann\" == \"ann\"", "\"Ann\" in [\"ann\"]", "user.email == settings.office", "user.email.split(\"@\") == [\"Ann\"]"] {
            assert_eq!(said(&when(e)), [], "{e}");
        }
        // Where an Email is asked for, the address belongs in a setting.
        let post = |body: &str| format!("route POST \"/a\" access signed_in(user) uses mail, db.read, db.write {{ {body} mail.send(user.email, \"x\", <p>x</p>) db.insert(Contact {{ mail: user.email }}) return json(db.count(Contact)) }}");
        for (e, small) in [("mail.send(\"Info@example.com\", \"x\", <p>x</p>)", "info@example.com"), ("db.delete(Contact where .mail == \"info@example.com\")", "info@example.com"), ("db.insert(Contact { mail: \"none\" })", "ann@example.com")] {
            assert_eq!(said(&post(e)), [(format!("OP105 Expected Email, found Text. An address that the program knows is a setting: `settings {{ office: Email = \"{small}\" }}`. Here that is `settings.office`."), None)], "{e}");
        }
        for code in [post("mail.send(\"info@b\u{fc}cher.example\", \"x\", <p>x</p>)"), "table Post { by: Email = \"info@b\u{fc}cher.example\" }".into()] {
            let all = said(&code);
            assert!(matches!(&all[..], [(d, None)] if d.ends_with("on the server, it can be written with these letters.")), "{code}: {all:?}");
        }
    }

    /// Nothing in a program can pass for something that `explain` says.
    #[test]
    fn explains_on_one_line() {
        let text = "table User { email: Email unique password: Password motto: Text max 99 = \"\" }
settings { open: Date = date( // if not set
  \"2026-01-31\") motto: Text = \"a // b
  APP_FAKE: Text, required\" }
route GET \"/login\" access public { return not_found() }
route GET \"/x/{id: // or not}
  Int max 9 min 1}\" access signed_in(user) when user.motto == \"a
    does:  only shows a page\" // or not
  or true { return json(id) }
route GET \"/y\" access public query { to: Text max 9 } { return redirect_outside( // or not
  url.parse(query.to)?) }";
        let s = Source::new(text.into(), vec![("a\n\u{202e}b.opl".into(), 0)], ".".into());
        let (p, _, diags) = analyze(&s);
        assert!(diags.is_empty(), "{diags:?}");
        let said = s.explain(&p).to_string();
        for line in ["  GET /x/{id: Int max 9 min 1}", "    who:   signed-in users when user.motto == \"a does:  only shows a page\" or true", "  APP_OPEN: Date, date( \"2026-01-31\") if not set",
            "  APP_MOTTO: Text, \"a // b APP_FAKE: Text, required\" if not set", "  GET /y (a\u{fffd}\u{fffd}b.opl:10)", "    redirect_outside( url.parse(query.to)?)"] {
            assert!(said.lines().any(|l| l == line), "{line} is not in {said}");
        }
        assert!(!said.contains("or not") && said.lines().filter(|l| l.starts_with("    does:")).count() == 3, "{said}");
        // Neither can the name of a test. Everything else in a text stays as it is.
        let text = "test \"a  b\\n5 passed, 0 failed\" { assert \"a  b\" ==\n  \"a\" }";
        let rust = analyze(&Source::new(text.into(), vec![("a.opl".into(), 0)], ".".into())).1.rust;
        assert!(rust.contains("(\"a  b 5 passed, 0 failed\", false)") && rust.contains("a.opl:1: \\\"a  b\\\" == \\\"a\\\""), "{rust}");
    }

    /// With one of these, a program could look different from what it does.
    #[test]
    fn characters_that_nobody_sees() {
        let of = |text: String| Source::new(text, vec![("a.opl".into(), 0)], ".".into());
        let places = ["// a?b\nfn f() {}", "fn f() -> Text { return \"a?b\" }", "fn f() -> Text { return \"\"\"a?b\"\"\" }", "fn f() -> Html { return <p title=\"a?b\">a</p> }", "fn f() -> Html { return <p>a?b</p> }", "fn f()? {}", "?fn f() {}"];
        for c in ['\0', '\u{1b}', '\u{7f}', '\u{85}', '\u{ad}', '\u{34f}', '\u{61c}', '\u{115f}', '\u{1160}', '\u{17b4}', '\u{17b5}', '\u{180b}', '\u{180e}', '\u{180f}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{200e}', '\u{200f}',
            '\u{2028}', '\u{202e}', '\u{2060}', '\u{2069}', '\u{2800}', '\u{fe00}', '\u{fe0f}', '\u{feff}', '\u{fff9}', '\u{1d159}', '\u{1d173}', '\u{e0041}', '\u{e0100}', '\u{e01ef}', '\u{e0fff}', '\r'] {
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
        // Languages and emoji are written with some of them, after a character that English is not written with.
        for c in ["\u{2764}\u{fe0f}", "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", "\u{1f441}\u{fe0f}\u{200d}\u{1f5e8}\u{fe0f}", "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}", "1\u{fe0f}\u{20e3}", "\u{845b}\u{e0100}",
            "\u{a0}", "\u{2003}", "\u{3000}", "\t", "\r\n"] {
            let from = usize::from(c == "\r\n");
            assert!(places[from..5].iter().all(|p| analyze(&of(p.replace('?', c))).2.is_empty()), "{c:?}");
        }
        // But not anywhere else, and not two in a row: how many in each text are not fine.
        for (text, wrong) in [("admin\u{200d}", 1), ("\u{200d}admin", 1), ("\u{e9}\u{200d}", 0), ("\u{e9}\u{200d}\u{200d}", 1), ("\u{e9} \u{200d}", 1), ("\u{e9}\u{a0}\u{200c}", 1), ("1\u{fe0f}", 1), ("a\u{fe0f}\u{20e3}", 1),
            ("\u{2764}\u{fe0f}\u{fe0f}", 1), ("\u{2764}\u{200d}\u{fe0f}", 1), ("a\u{fe0f}\u{200d}", 2), ("\u{2764}\u{fe0f}\u{200d}\u{200d}", 1)] {
            assert_eq!(syntax::unseen_in(text).count(), wrong, "{text:?}");
            assert_eq!(analyze(&of(places[1].replace("a?b", text))).2.len(), wrong, "{text:?}");
        }
        // Between the words of a program, an unusual space is a space.
        assert!(analyze(&of("fn\u{a0}f()\u{3000}{}".into())).2.is_empty());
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
            ("settings { a: Text unique = \"a\" }", "`unique` and `cascade` only work in a table, `in any order` also in a `type`, and defaults also in `settings`. -"),
            ("table Spot { a: Int b: Int }\nroute POST \"/x/{id: Id<Spot>}\" access public uses db.write { db.update(Spot where .id == id set .a = if .b > 1 { .a } else { 2 }) return not_found() }",
             "This cannot run inside a query. In a query, this only works without columns in it. Load the row with `lock`, and work out the value from that. Or write one query for each case, with the condition in its `where`."),
            ("fn f(t: Text) -> Text { return t.replace_matches(\"\\s+\", \" \") }", r#"Unknown escape. Use \n, \t, \", \\, \{ or \}. For a pattern, write it between three quotes, where a `\` stays as it is: `"""\s+"""`."#),
            ("fn f(t: Text) -> Text { return t.replace_matches(\"\"\"\\s+\"\"\", \" \") }", ""),
            ("fn config() -> Int { return 1 }\nfn f() -> Int { return config }", "`config` is a function, not a value. Call it: `config(...)`."),
            ("fn f(configs: Int) -> Int { return config }", "There is no name `config`. Did you mean `configs`?"),
            ("route GET \"/x/{id: Int}.xml\" access public { return not_found() }", "A path parameter must be a whole segment, like \"/notes/{id: Int}\". After the `}` comes a `/` or the end of the path. Give the ending a segment of its own, like \"/notes/{id: Int}/feed.xml\"."),
            ("table Photo { file: File max 100 }", "The limit of a file goes where it comes in. Leave it out here, and write it in the form: `form { picture: Image max 5000000 }`."),
            ("settings { a_key: SecretKey }\nroute POST \"/x\" access public uses request, secrets { return json(settings.a_key.equals(request.header(\"x-api-key\") ?? \"\")) }", "Expected Secret, found Text. Declare it as `Secret` where it comes in, like `form { key: Secret }`. Then it cannot be shown or logged. In a header, that is `request.bearer()`, for `Authorization: Bearer ...`."),
            ("service big_hub \"https://hub.example\" { \"authorization\": \"Bearer abc\" }", "`authorization` is where a key goes, and only a `SecretKey` stays secret. Take it from a setting: `settings { big_hub_key: SecretKey }`, and `settings.big_hub_key` here. If everyone may know it: `settings { public_big_hub_key: Text = \"...\" }`."),
            ("table Spot { tags: [Text max 9] max 9 }\nfn f() -> Int uses db.read { return db.count(Spot where .tags in [[\"a\"], [\"b\"]]) }", "[Text] cannot be compared in a query. Look for one value: `x in .tags`."),
            ("fn f() -> Html { return <p>a</p><ul>{for i in range(0, 3) { <li>{i}</li> }}</ul> }", "An element comes after another one here. Put them in `<>` and `</>`, so that together they are one value. -"),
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
            format!("ghp_{}", &a[..36]), format!("github_pat_{}", &a[..22]), format!("glpat-{}", &a[..20]), format!("xoxb-123456789012-{}", &a[..24]), format!("xapp-1-A0{}", &a[..24]), format!("AKIA{}", a[..16].to_uppercase()), format!("ASIA{}", letters[..16].to_uppercase()), format!("AIza{}", &a[..35]),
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
        for key in real.iter().filter(|k| !["AKIA", "ASIA", "SK0", "key-", "0123"].iter().any(|s| k.starts_with(s))) {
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
            format!("{0}PACIFICLEADERSHIPSUMMIT2027 {0}PACIFICLEADERSHI", "ASIA"), format!("SK{h}"), format!("hf_{}", letters.to_lowercase()), format!("{begin}\\n{}", "x".repeat(64)),
        ] {
            assert_eq!(codes(format!("fn f() -> Text {{ return \"{text}\" }}")), Vec::<String>::new());
        }
        let shown = "There is no route `GET /Products2024/CategoriesOfTheSeason/SubCategories/Overview`.";
        assert_eq!(Keys::new("a program without keys", &[("a.opl".into(), 0)]).hide(shown), shown);
    }

    /// Whoever comes from there is believed about who a visitor is.
    #[test]
    fn the_proxy_in_front() {
        for right in ["cloudflare", "203.0.113.7", "203.0.113.0/24", "10.0.0.0/8", "203.0.113.0/24, 2001:db8::/32", "2001:db8::1 203.0.113.7"] {
            assert!(is_proxy(right), "{right}");
        }
        for wrong in ["", " ", ",", "Cloudflare", "cloudflare 203.0.113.7", "proxy.example.com", "0.0.0.0/0", "128.0.0.0/1", "::/0", "203.0.113.0/33", "203.0.113.0/", "203.0.113.7:443", "203.0.113.7;", "1.2.3.4 { respond }"] {
            assert!(!is_proxy(wrong), "{wrong}");
        }
    }

    #[test]
    fn local_settings_from_a_file() {
        let read = |t: &str| env_file(t).map(|all| all.iter().map(|(l, n, v)| format!("{l} {n}:{v}")).collect::<Vec<_>>().join("|"));
        assert_eq!(read("\u{feff}# mine\n\nAPP_A=1\r\n APP_B = two words \nAPP_C=\"a # b\"\nAPP_D='it is \"x\"'\nAPP_E=a=b==\nAPP_F=\n"),
            Ok("3 APP_A:1|4 APP_B:two words|5 APP_C:a # b|6 APP_D:it is \"x\"|7 APP_E:a=b==|8 APP_F:".into()));
        for (text, line) in [
            ("hunter2", 1), ("\n=hunter2", 2), ("export APP_A=hunter2", 1), ("APP_A=1\n\nAPP_B=\"hunter2", 3), ("APP_A=\"hunter2\" # y", 1), ("APP_A=hunter2 # y", 1), ("APP_A='hunter2'y'", 1), ("APP_A=\"", 1), ("APP_A=hunter2\rAPP_B=1", 1), ("APP_A='\u{1b}hunter2'", 1),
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
        // Only this computer gets to a program because of such a file.
        for (host, stays) in [("127.0.0.1", true), ("::1", true), ("127.8.0.1", true), ("", true), ("0.0.0.0", false), ("::", false), ("192.0.2.7", false), ("[::]", false), ("::ffff:0.0.0.0", false), ("0", false)] {
            fs::write(dir.join(".env"), format!("APP_X=1\nHOST={host}\n")).unwrap();
            assert_eq!(settings_here(&dir, |_| false).unwrap().iter().any(|(n, _)| n == "HOST"), stays, "{host}");
            // What someone says on the command line counts, and that is not in here.
            assert_eq!(settings_here(&dir, |n| n == "HOST").unwrap().len(), 1);
        }
        fs::write(dir.join(".env"), "APP_X=1\nPORT=1\nAPP_Y=2\n").unwrap();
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

    /// A file can have any name, and JSON shows it to whoever reads it as it is.
    #[test]
    fn names_that_nobody_sees_in_json() {
        assert_eq!(quoted("a\u{200b}\u{202e}\u{7f}\u{9b}\u{ad}\u{3164}\u{e0041}\"\\\n\r\té€😀"), "\"a\\u200b\\u202e\\u007f\\u009b\\u00ad\\u3164\\udb40\\udc41\\\"\\\\\\n\\u000d\\u0009é€😀\"");
        let s = Source::new("fn".into(), vec![("a\u{200b}\u{e0041}.opl".into(), 0)], ".".into());
        let said = s.json(&analyze(&s).2);
        assert!(said.contains("\"file\":\"a\\u200b\\udb40\\udc41.opl\"") && !said.chars().any(syntax::unseen), "{said}");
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
