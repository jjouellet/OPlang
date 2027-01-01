//! What only an `oplang` does that someone installed. What needs no Rust, it does by itself. For
//! the rest it has the scripts inside, which bring in Docker, git and ssh.
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

pub const HELP: &str = "
To begin:
  oplang new folder                      make a folder with a first page, and with what an AI
                                         has to know to go on from there

To have the newest:
  oplang update [version]                put the newest version in the place of this one,
                                         or another one, like 0.2.1. With --preview, the
                                         newest that is not a release yet

check, explain, changes, guide, practices, migrating and new do without Docker.
";
/// tool/alone.sh begins, and reads the others.
const SCRIPTS: [(&str, &str); 9] = [
    ("install.sh", include_str!("../../install.sh")),
    ("tool/alone.sh", include_str!("../../tool/alone.sh")),
    ("tool/run.sh", include_str!("../../tool/run.sh")),
    ("deploy/send.sh", include_str!("../../deploy/send.sh")),
    ("deploy/server.sh", include_str!("../../deploy/server.sh")),
    ("deploy/backup.sh", include_str!("../../deploy/backup.sh")),
    ("deploy/caddy.sources", include_str!("../../deploy/caddy.sources")),
    ("deploy/caddy.repo", include_str!("../../deploy/caddy.repo")),
    ("deploy/cloudflare", include_str!("../../deploy/cloudflare")),
];
/// What a new site begins with.
const FIRST: [(&str, &str); 4] = [
    ("AGENTS.md", include_str!("../new/AGENTS.md")),
    ("CLAUDE.md", "@AGENTS.md\n"),
    ("site.opl", include_str!("../new/site.opl")),
    (".gitignore", include_str!("../new/gitignore")),
];

/// Does what this kind of `oplang` does in its own way. `None`: the compiler can do it.
pub fn run(command: &str) -> Result<Option<bool>, String> {
    let given: Vec<_> = std::env::args_os().skip(2).collect();
    match command {
        "new" => match given.as_slice() {
            [to] if !to.as_encoded_bytes().starts_with(b"-") => new(Path::new(to)).map(|()| Some(true)),
            _ => Err("Usage: oplang new folder".into()),
        },
        // The script has put both versions in folders.
        "changes" if std::env::var_os("OPLANG_COMPARE").is_some() => Ok(None),
        "test" | "build" | "run" | "tables" | "stop" | "demo" | "notices" | "changes" | "deploy" | "backup" | "restore" | "move" | "remove" | "update" => Err(start(command)),
        _ => Ok(None),
    }
}

/// Makes the folder for a new site. Nothing that is there already changes.
fn new(to: &Path) -> Result<(), String> {
    let wrong = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    match fs::read_dir(to) {
        // git can have been there first.
        Ok(all) => {
            if all.flatten().any(|e| e.file_name() != ".git") {
                return Err(format!("{} is there already, and not empty. Give a new name.", to.display()));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => fs::create_dir_all(to).map_err(|e| wrong(to, e))?,
        Err(e) => return Err(wrong(to, e)),
    }
    for (name, text) in FIRST {
        let at = to.join(name);
        fs::File::create_new(&at).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())).map_err(|e| wrong(&at, e))?;
    }
    let at = to.display();
    println!("{at} has a first page now.\n\n  cd {at}\n  git init          so that `oplang changes` can compare versions later\n  oplang demo       to look at it, which needs Docker\n\nThen start an AI in that folder and tell it what the site should be. AGENTS.md there says how it learns OPlang.");
    Ok(())
}

/// Where the scripts are. Each version has a folder of its own, so that an update does not
/// change them under one that still runs.
fn folder() -> Result<PathBuf, String> {
    let set = |n: &str| std::env::var_os(n).map(PathBuf::from).filter(|p| p.is_absolute());
    let data = set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share"))).ok_or("HOME is not set, so there is no place for the scripts that this needs")?;
    let all: String = SCRIPTS.iter().map(|s| s.1).collect();
    Ok(data.join("oplang").join(crate::check::version(all.as_bytes())))
}
/// Writes what is not there, or not as it should be.
fn put(dir: &Path) -> std::io::Result<()> {
    for (name, text) in SCRIPTS {
        let at = dir.join(name);
        if fs::read(&at).is_ok_and(|t| t == text.as_bytes()) {
            continue;
        }
        // Nobody else may change what runs here as you.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(at.parent().unwrap_or(dir))?;
        // In one step, because another one can be reading it at this moment.
        let new = at.with_extension(format!("{}.new", std::process::id()));
        fs::write(&new, text).and_then(|()| fs::rename(&new, &at)).inspect_err(|_| _ = fs::remove_file(&new))?;
    }
    Ok(())
}
/// Takes away the scripts of versions that nobody has used for a month. If one of them is
/// used again after all, it writes them again.
fn tidy(dir: &Path) {
    const MONTH: Duration = Duration::from_secs(30 * 24 * 3600);
    // Whoever looks for old ones sees by this that these are not.
    _ = fs::File::open(dir).and_then(|d| d.set_modified(SystemTime::now()));
    let Some(all) = dir.parent().and_then(|to| fs::read_dir(to).ok()) else { return };
    for e in all.flatten().filter(|e| e.path() != dir && e.file_type().is_ok_and(|t| t.is_dir())) {
        let name = e.file_name();
        let ours = name.to_str().and_then(|n| n.rsplit('-').next()).is_some_and(|n| (12..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_hexdigit()));
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t > MONTH));
        if ours && old && e.path().join("tool/alone.sh").is_file() {
            _ = fs::remove_dir_all(e.path());
        }
    }
}
/// Goes on as the script. It only comes back with what went wrong.
fn start(command: &str) -> String {
    let go = || {
        let dir = folder()?;
        put(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        tidy(&dir);
        let me = std::env::current_exe().map_err(|e| format!("cannot find out where oplang is: {e}"))?;
        let mut c = Command::new("bash");
        c.arg(dir.join("tool/alone.sh")).args(std::env::args_os().skip(1)).env("OPLANG_ALONE", me).env("OPLANG_VERSION", crate::VERSION.unwrap_or(""));
        c.env("OPLANG_IMAGE", option_env!("OPLANG_IMAGE").unwrap_or("")).env("OPLANG_IMAGE_BOTH", option_env!("OPLANG_IMAGE_BOTH").unwrap_or(""));
        Err::<(), _>(match c.exec() {
            e if e.kind() == ErrorKind::NotFound => format!("`{command}` needs bash, and there is none on this computer"),
            e => format!("bash does not start: {e}"),
        })
    };
    go().err().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_site() {
        let dir = std::env::temp_dir().join(format!("oplang-new-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        let at = dir.join("some/shop");
        new(&at).unwrap();
        let s = crate::load(&at).unwrap();
        let (p, _, wrong) = crate::analyze(&s);
        assert!(wrong.is_empty() && p.tests.len() == 1, "{}", wrong.iter().map(|d| s.show(d)).collect::<String>());
        // Only an empty folder, and what is there stays.
        fs::write(at.join("site.opl"), "mine").unwrap();
        assert!(new(&at).unwrap_err().contains("not empty"));
        assert_eq!(fs::read_to_string(at.join("site.opl")).unwrap(), "mine");
        fs::create_dir_all(dir.join("cloned/.git")).unwrap();
        new(&dir.join("cloned")).unwrap();
        assert!(new(&dir.join("cloned/.gitignore")).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn the_scripts() {
        let dir = std::env::temp_dir().join(format!("oplang-scripts-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        put(&dir).unwrap();
        // All that `deploy` sends has to be in here.
        for e in fs::read_dir("../deploy").unwrap().chain(fs::read_dir("../tool").unwrap()).flatten() {
            let from = e.path();
            let at = dir.join(from.strip_prefix("..").unwrap());
            assert_eq!(fs::read(&from).unwrap(), fs::read(&at).unwrap_or_default(), "{}", from.display());
        }
        fs::write(dir.join("tool/run.sh"), "something else").unwrap();
        put(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join("install.sh")).unwrap(), fs::read_to_string("../install.sh").unwrap());
        assert_eq!(fs::read_to_string(dir.join("tool/run.sh")).unwrap(), include_str!("../../tool/run.sh"));
        assert_eq!(fs::read_dir(dir.join("tool")).unwrap().count(), 2);
        // Of the versions next to it, only what is ours goes, and only when it is old.
        let all = dir.join("all");
        let (now, old) = (SystemTime::now(), SystemTime::now() - Duration::from_secs(40 * 24 * 3600));
        for (name, at) in [("0.3.0-0123456789abcdef", old), ("0.1.0-0123456789abcdef", old), ("fedcba9876543210", old), ("0.2.0-0123456789abcdef", now), ("something else", old)] {
            put(&all.join(name)).unwrap();
            fs::File::open(all.join(name)).unwrap().set_modified(at).unwrap();
        }
        fs::create_dir(all.join("0000000000000000")).unwrap();
        fs::File::open(all.join("0000000000000000")).unwrap().set_modified(old).unwrap();
        tidy(&all.join("0.3.0-0123456789abcdef"));
        let mut left: Vec<_> = fs::read_dir(&all).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["0.2.0-0123456789abcdef", "0.3.0-0123456789abcdef", "0000000000000000", "something else"]);
        assert!(fs::metadata(all.join("0.3.0-0123456789abcdef")).unwrap().modified().unwrap() >= now - Duration::from_secs(5));
        fs::remove_dir_all(&dir).unwrap();
    }
}
