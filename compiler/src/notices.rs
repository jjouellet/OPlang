//! What has to go along when someone gives a program to others: the licenses of all that is
//! built into it, which are OPlang's runtime, the packages it uses, and Rust's own library.
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const OURS: &str = include_str!("../../LICENSE");
const UNICODE: &str = include_str!("../../LICENSE-UNICODE");
/// A part of Rust's own library on some systems, whose page does not have it. From Debian.
const MUSL: &str = include_str!("../musl.txt");
/// Programs are built for servers of both kinds.
const SERVERS: [&str; 2] = ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"];
/// The licenses of what is in Rust's own library itself. Its packages bring theirs along.
const RUST: [&str; 5] = ["Apache-2.0", "MIT", "LLVM-exception", "Unicode-3.0", "BSD-2-Clause"];

/// Many bring along the same text, which is there once then, with all of their names.
#[derive(Default)]
struct Texts {
    all: Vec<(String, Vec<String>)>,
    known: BTreeMap<String, usize>,
}
impl Texts {
    fn add(&mut self, who: &str, text: &str) {
        // Where the lines end is not what makes it another one.
        let same = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if same.is_empty() {
            return;
        }
        let at = *self.known.entry(same).or_insert_with(|| {
            self.all.push((text.trim_matches(['\n', '\r']).trim_end().replace("\r\n", "\n"), vec![]));
            self.all.len() - 1
        });
        if self.all[at].1.last().is_none_or(|w| w != who) {
            self.all[at].1.push(who.into());
        }
    }
}

/// Whether a file is about the license of the package that it is in.
fn is_license(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["license", "licence", "copying", "copyright", "notice", "unlicense"].iter().any(|s| n.starts_with(s)) && !n.ends_with(".rs")
}
fn read(path: &Path) -> Result<String, String> {
    fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{}: {e}", path.display()))
}
/// The answer of a program that is a part of Rust.
fn ask(c: &mut Command) -> Result<String, String> {
    let out = c.current_dir("/").output().map_err(|e| format!("cannot run cargo and rustc: {e}"))?;
    if !out.status.success() {
        return Err(format!("the packages of this program cannot be listed.\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
/// The text in a piece of HTML.
fn plain(html: &str) -> String {
    let mut out = String::new();
    for (n, part) in html.split('<').enumerate() {
        out.push_str(if n == 0 { part } else { part.split_once('>').map_or("", |p| p.1) });
    }
    let mut text = String::new();
    let mut rest = out.as_str();
    while let Some((before, after)) = rest.split_once('&') {
        text.push_str(before);
        let known = after.split_once(';').and_then(|(name, more)| {
            let c = match name {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                _ => char::from_u32(name.strip_prefix('#')?.parse().ok()?)?,
            };
            Some((c, more))
        });
        text.push(known.map_or('&', |k| k.0));
        rest = known.map_or(after, |k| k.1);
    }
    text + rest
}
/// A package, and the texts that it brings along.
type Package = (String, Vec<String>);
/// What the page says that comes with Rust: about its library itself, and then each package
/// in there with its texts.
fn of_rust(html: &str) -> Option<(String, Vec<Package>)> {
    let (own, others) = html.split_once("id=\"in-tree-files\">")?.1.split_once("<h2 id=\"out-of-tree-dependencies\">")?;
    let own = plain(own.split_once("</h2>").map_or(own, |o| o.1));
    let own: Vec<&str> = own.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let packages: Vec<Package> = others.split("<h3>").skip(1).filter_map(|p| {
        let (name, rest) = p.split_once("</h3>")?;
        let name = plain(name);
        let (name, version) = name.trim_start_matches(|c: char| !c.is_ascii_alphanumeric()).trim().rsplit_once('-')?;
        Some((format!("{name} {version}"), rest.split("<pre>").skip(1).filter_map(|t| Some(plain(t.split_once("</pre>")?.0))).collect()))
    }).collect();
    // If it ever looks different, nobody may take the rest for all of it.
    (!own.is_empty() && packages.iter().any(|p| p.0.starts_with("hashbrown ") && !p.1.is_empty())).then(|| (own.join("\n"), packages))
}

/// All of it, for the program whose Rust project is in `dir`.
pub fn all(dir: &Path) -> Result<String, String> {
    of(dir, 20, "This program was made with OPlang, and these are the notices of the open-source software in it.\nWhat is in the folder of the program itself, like pictures and scripts, is not in this list.", &[])
}
/// The same for an `oplang` that people install, whose sources are in `dir`.
pub fn own(dir: &Path) -> Result<String, String> {
    of(dir, 3, "These are the notices of the open-source software in the program `oplang`.\nWhat it builds has more in it: `oplang notices` says what.", &[("musl, in the ones for Linux", MUSL)])
}
fn of(dir: &Path, least: usize, about: &str, more: &[(&str, &str)]) -> Result<String, String> {
    let manifest = dir.join("Cargo.toml");
    ask(Command::new("cargo").args(["fetch", "--quiet", "--locked", "--manifest-path"]).arg(&manifest))?;
    let mut tree = Command::new("cargo");
    tree.args(["tree", "--locked", "--offline", "-e", "normal,no-proc-macro", "--prefix", "none", "--no-dedupe", "--format", "{p}|{l}|{r}", "--manifest-path"]).arg(&manifest);
    for s in SERVERS {
        tree.args(["--target", s]);
    }
    let listed = ask(&mut tree)?;
    let mut packages: Vec<(&str, &str, &str, &str)> = listed.lines().filter_map(|l| {
        let mut parts = l.splitn(3, '|');
        let (what, license, from) = (parts.next()?, parts.next()?, parts.next()?);
        let (name, version) = what.split_once(' ')?;
        let version = version.split(' ').next()?.strip_prefix('v')?;
        // These are what we made, and stand at the top.
        (!["app", "oplang-rt", "oplang"].contains(&name)).then_some((name, version, license, from))
    }).collect();
    packages.sort();
    packages.dedup();
    if packages.len() < least {
        return Err(format!("only {} packages were found, so something is wrong with this list", packages.len()));
    }
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cargo"))).ok_or("nobody says where cargo keeps its packages")?;
    let kept: Vec<_> = fs::read_dir(home.join("registry/src")).map_err(|e| format!("{}: {e}", home.display()))?.flatten().map(|e| e.path()).collect();

    let mut texts = Texts::default();
    texts.add("OPlang", OURS);
    texts.add("OPlang, for how dates and amounts look (Unicode CLDR)", UNICODE);
    more.iter().for_each(|(who, text)| texts.add(who, text));
    let mut list = String::new();
    for (name, version, license, from) in &packages {
        let who = format!("{name} {version}");
        let at = kept.iter().map(|k| k.join(format!("{name}-{version}"))).find(|p| p.is_dir()).ok_or_else(|| format!("{who} is not on this computer"))?;
        let mut files: Vec<_> = fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?.flatten().filter(|e| is_license(&e.file_name().to_string_lossy()) && e.path().is_file()).map(|e| e.path()).collect();
        files.sort();
        if files.is_empty() {
            return Err(format!("{who} brings no license along, so someone has to look for it: {from}"));
        }
        for f in files {
            texts.add(&who, &read(&f)?);
        }
        list += &format!("  {who}: {license}\n    {from}\n");
    }
    let rust = PathBuf::from(ask(Command::new("rustc").args(["--print", "sysroot"]))?.trim()).join("share/doc/rust");
    let version = ask(Command::new("rustc").arg("--version"))?;
    let page = read(&rust.join("COPYRIGHT-library.html"));
    let (own, others) = of_rust(&page.map_err(|e| format!("Rust's own notices are not there, which come with its documentation. ./oplang has them. {e}"))?).ok_or("Rust's own notices look different than expected")?;
    for name in RUST {
        texts.add("Rust's own library", &read(&rust.join(format!("licenses/{name}.txt")))?);
    }
    for (who, all) in &others {
        for t in all {
            texts.add(&format!("{who} (in Rust's own library)"), t);
        }
    }
    let line = "=".repeat(80);
    let mut out = format!("{about}\n\nOPlang\n  Copyright 2026 the OPlang authors: Apache-2.0\n    https://github.com/labboy0276/OPlang\n\nPackages\n{list}\nThe library of Rust ({})\n", version.trim());
    own.lines().for_each(|l| out += &format!("  {l}\n"));
    out += "  Packages in there, some of them only for other systems:\n";
    others.iter().for_each(|o| out += &format!("    {}\n", o.0));
    for (text, who) in &texts.all {
        out += &format!("\n{line}\n{}\n{line}\n\n{text}\n", who.join(", "));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_text_once() {
        let mut t = Texts::default();
        for (who, text) in [("a 1", "One\n two\n"), ("b 1", "One two"), ("b 1", "One  two"), ("c 1", "Three"), ("d 1", " \n")] {
            t.add(who, text);
        }
        let all: Vec<_> = t.all.iter().map(|a| (a.0.as_str(), a.1.join(", "))).collect();
        assert_eq!(all, [("One\n two", "a 1, b 1".to_string()), ("Three", "c 1".to_string())]);
    }
    #[test]
    fn files_and_pages() {
        assert!(["LICENSE", "LICENSE-MIT", "license.txt", "COPYING", "UNLICENSE", "NOTICE", "LICENSE_BOOST", "Copyright.md"].iter().all(|n| is_license(n)));
        assert!(["license.rs", "README.md", "src"].iter().all(|n| !is_license(n)));
        assert_eq!(plain("<p>a &#60;b&#62; &amp; &lt; R&D &x; <b>c</b>"), "a <b> & < R&D &x; c");
        let page = |out: &str| format!("<h2 id=\"in-tree-files\">In</h2><p>\n One</p><h2 id=\"out-of-tree-dependencies\">Out</h2>{out}");
        let got = of_rust(&page("<h3>\u{1f4e6} hashbrown-0.17.1</h3><pre>\nX &#34;y&#34;</pre><pre>Z</pre><h3>\u{1f4e6} some-thing-2.0</h3>")).unwrap();
        assert_eq!(got, ("One".into(), vec![("hashbrown 0.17.1".into(), vec!["\nX \"y\"".into(), "Z".into()]), ("some-thing 2.0".into(), vec![])]));
        assert!(of_rust(&page("")).is_none() && of_rust("<html>").is_none());
    }
}
