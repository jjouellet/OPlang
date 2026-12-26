//! Finds secret keys that someone wrote in a program, or in a file that everyone
//! can open, and keeps them out of everything that is said about it.
use crate::syntax::{unseen, Diag, Span};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::LazyLock;

/// What the keys of well-known services look like, and a private key.
static KEYS: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    let services = [
        "[rs]k_(?:live|test)_[0-9A-Za-z]{16,}", "whsec_[0-9A-Za-z+/]{24,}", "sk-ant-[a-z]+[0-9]{2}-[0-9A-Za-z_-]{20,}", "sk-(?:proj|svcacct|admin)-[0-9A-Za-z_-]{40,}",
        "sk-[0-9A-Za-z]{40,}", "gh[oprsu]_[0-9A-Za-z]{36,}", "github_pat_[0-9A-Za-z_]{22,}", "gl(?:pat|dt|rt|soat)-[0-9A-Za-z_-]{20,}", "xox[abeprs]-[0-9A-Za-z-]{10,}",
        "xapp-[0-9A-Za-z-]{20,}", r"A[KS]IA[0-9A-Z]{16}\b", "AIza[0-9A-Za-z_-]{35,}", "GOCSPX-[0-9A-Za-z_-]{20,}", r"SG\.[0-9A-Za-z_-]{22}\.[0-9A-Za-z_-]{43,}",
        "hf_[0-9A-Za-z]{30,}", "npm_[0-9A-Za-z]{36,}", "pypi-[0-9A-Za-z_-]{50,}", "shp(?:at|ca|pa|ss)_[0-9A-Fa-f]{32,}", "do[opr]_v1_[0-9a-f]{64,}",
        r"SK[0-9a-f]{32}\b", r"key-[0-9a-f]{32}\b", r"[0-9a-f]{32}-us[0-9]{1,2}\b",
    ];
    // A key can come after `\n` in a text, where no word begins.
    let known = format!(r"(?-u)(?:\b|_|\\[nrt])(?:{})", services.join("|"));
    regex::bytes::Regex::new(&(known + r"|-----BEGIN [A-Z ]*PRIVATE KEY[A-Z ]*-----[\x00-\x7F]{0,200}?[0-9A-Za-z+/]{40,}")).expect("this pattern never changes")
});

/// Where keys are in a text, from the first to the last.
pub fn find(text: &[u8]) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    for k in KEYS.find_iter(text) {
        // Names of styles and words in capitals can look like a key. But at their
        // end they have no digits, and do not mix large and small letters.
        let (found, tail) = (k.as_bytes(), &k.as_bytes()[k.len().saturating_sub(20)..]);
        let has = |f: fn(&u8) -> bool| tail.iter().any(f);
        // One key id of AWS in thirty is capitals without a digit. Unlike words, it
        // is letters in no order, so it has few vowels: under 6 in 16 for 13 of 14.
        let aws = found.len() <= 22 && (tail.starts_with(b"AKIA") || tail.starts_with(b"ASIA")) && tail[4..].iter().filter(|b| b"AEIOU".contains(b)).count() < 6;
        let real = has(u8::is_ascii_digit) || has(u8::is_ascii_uppercase) && has(u8::is_ascii_lowercase) || aws;
        if !real {
            continue;
        }
        let (start, end) = match found[0] {
            b'\\' => (k.start() + 2, k.end()),
            b'_' => (k.start() + 1, k.end()),
            b'-' => (k.start(), private_end(text, k.end())),
            _ => (k.start(), k.end()),
        };
        match out.last_mut().filter(|last| start < last.1) {
            // Inside a private key, or against the end of one.
            Some(last) => last.1 = last.1.max(end),
            None => out.push((start, end)),
        }
    }
    out
}
/// A private key goes on over many lines, up to one that says so. Without that
/// line, it ends at the first character that cannot be a part of a key.
fn private_end(text: &[u8], from: usize) -> usize {
    let rest = &text[from..];
    let last = rest.windows(5).position(|w| w == b"-----").filter(|n| rest[n + 5..].starts_with(b"END"));
    let (at, part): (usize, fn(&u8) -> bool) = match last {
        Some(n) => (n, |b| b.is_ascii_uppercase() || b" -".contains(b)),
        None => (0, |b| b.is_ascii_alphanumeric() || b"+/=\\ \t\r\n".contains(b)),
    };
    from + at + rest[at..].iter().take_while(|b| part(b)).count()
}

/// What to do about a key that was found.
pub fn advice(key: &[u8]) -> &'static str {
    match key.starts_with(b"AIza") {
        true => "Take it out, and get a new one, because this one may have been copied. The server keeps it. For a map in a page, everyone may see it: `settings { public_map_key: Text }`. For anything else: `settings { shop_key: SecretKey }`.",
        false => "Take it out, and get a new one, because this one may have been copied. The server keeps it: `settings { shop_key: SecretKey }`.",
    }
}

/// The keys in the source of a program.
pub struct Keys {
    all: Vec<Span>,
    /// Their words. The short ones give nothing away, and can be ours too.
    words: HashSet<String>,
}
impl Keys {
    /// `files` says where each file starts in the text.
    pub fn new(text: &str, files: &[(PathBuf, usize)]) -> Keys {
        let ends = files.iter().skip(1).map(|f| f.1).chain([text.len()]);
        let found = files.iter().zip(ends).flat_map(|(f, end)| find(&text.as_bytes()[f.1..end]).into_iter().map(|k| (f.1 + k.0, f.1 + k.1)));
        let all: Vec<Span> = found.collect();
        let words = all.iter().flat_map(|k| text[k.0..k.1].split(|c| !in_key(c))).filter(|w| w.len() > 7);
        Keys { words: words.map(Into::into).collect(), all }
    }
    /// The key that goes over this place.
    pub fn at(&self, place: usize) -> Option<Span> {
        self.all[..self.all.partition_point(|k| k.0 <= place)].last().filter(|k| place < k.1).copied()
    }
    pub fn problems<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Diag> + 'a {
        self.all.iter().map(|k| Diag {
            code: "OP302",
            msg: "This looks like a real key, and everyone who can read the code can use it.".into(),
            span: *k,
            help: Some(advice(&text.as_bytes()[k.0..k.1]).into()),
            edit: None,
        })
    }
    /// What is said about a program, without any part of a key, and without what
    /// nobody can see. It can end up in a log that more people read.
    pub fn hide(&self, said: &str) -> String {
        let mut out = String::new();
        for piece in said.split_inclusive(|c| !in_key(c)) {
            let word = piece.trim_end_matches(|c| !in_key(c));
            let after = &piece[word.len()..];
            if self.words.contains(word) { out += &"*".repeat(word.len()) } else { out += word }
            out.extend(after.chars().map(shown));
        }
        out
    }
}
fn in_key(c: char) -> bool {
    c.is_ascii_alphanumeric()
}
/// A character on one line of what we say.
pub fn shown(c: char) -> char {
    if unseen(c) || c == '\r' { '\u{fffd}' } else { c }
}
