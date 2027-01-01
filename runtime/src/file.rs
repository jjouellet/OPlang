//! The files from the folder `public`. They are part of the program, so
//! nothing is read from a disk while it runs, and no path can lead elsewhere.
use hyper::header::{self, HeaderMap, HeaderValue};
use std::ops::Range;

pub struct File {
    /// `/logo.png`. The list is in the order of these.
    pub path: &'static str,
    /// What browsers call this kind of file.
    pub kind: &'static str,
    /// Changes with the content. Pages put it behind the address.
    pub version: &'static str,
    pub data: &'static [u8],
}

pub(crate) fn find(files: &'static [File], path: &str) -> Option<&'static File> {
    files.binary_search_by(|f| f.path.cmp(path)).ok().map(|n| &files[n])
}

/// What to do in this file. A drawing can hold styles and pictures of its own,
/// and nothing else. The rest is no place for scripts at all.
pub(crate) fn policy(kind: &str, page: &'static str) -> &'static str {
    match kind.split(';').next().unwrap_or("") {
        "text/html" => page,
        "image/svg+xml" | "application/xml" => "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; sandbox",
        _ => "frame-ancestors 'none'",
    }
}

/// Which answer a request for a file gets.
#[derive(Debug, PartialEq)]
pub(crate) enum Part {
    All,
    /// The browser has it already.
    Same,
    Some(Range<usize>),
    /// The file ends before the part that was asked for.
    Beyond,
}
/// Whether whoever asks has what this `tag` stands for.
pub(crate) fn has(tag: &str, asked: &HeaderMap) -> bool {
    let all = asked.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    all.is_some_and(|all| all.split(',').any(|t| t.trim().trim_start_matches("W/") == tag || t.trim() == "*"))
}
/// `tag` changes with the content, and `len` is how long that is.
pub(crate) fn part(tag: &str, len: usize, get: bool, asked: &HeaderMap) -> Part {
    let text = |h: header::HeaderName| asked.get(h).and_then(|v| v.to_str().ok());
    if has(tag, asked) {
        return Part::Same;
    }
    // Videos are loaded in parts. Only the old parts of a new file must not mix.
    match text(header::RANGE).filter(|_| get && text(header::IF_RANGE).is_none_or(|t| t.trim() == tag)) {
        Some(r) => range(r, len),
        None => Part::All,
    }
}
pub(crate) fn tag(f: &File) -> String {
    format!("\"{}\"", f.version)
}
/// Reads `bytes=0-499`, `bytes=500-` or `bytes=-500`. Anything else is ignored,
/// which is always allowed.
fn range(asked: &str, len: usize) -> Part {
    let Some((from, to)) = asked.trim().strip_prefix("bytes=").and_then(|r| r.split_once('-')) else { return Part::All };
    let number = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().unwrap_or(usize::MAX));
    let r = match (number(from), number(to)) {
        (Some(a), Some(b)) if a <= b => a..b.saturating_add(1).min(len),
        (Some(a), None) if to.is_empty() => a..len,
        (None, Some(n)) if from.is_empty() => len.saturating_sub(n)..len,
        _ => return Part::All,
    };
    if r.start < r.end { Part::Some(r) } else { Part::Beyond }
}
/// How long browsers may keep it. With the version in its address, that
/// address always means this very file. Otherwise they ask every time, which
/// costs little if nothing changed.
pub(crate) fn keep(f: &File, query: Option<&str>) -> HeaderValue {
    let same = query.and_then(|q| q.strip_prefix("v=")) == Some(f.version);
    HeaderValue::from_static(if same { "public, max-age=31536000, immutable" } else { "public, no-cache" })
}

#[cfg(test)]
mod tests {
    use super::*;

    static FILES: [File; 3] = [
        File { path: "/a.txt", kind: "text/plain; charset=utf-8", version: "1f", data: b"0123456789" },
        File { path: "/b/c.png", kind: "image/png", version: "2f", data: b"" },
        File { path: "/z", kind: "application/octet-stream", version: "3f", data: b"z" },
    ];

    #[test]
    fn finds_files() {
        for f in &FILES {
            assert_eq!(find(&FILES, f.path).map(|f| f.version), Some(f.version));
        }
        for p in ["", "/", "/a", "/a.txt/", "/A.txt", "/b", "/b/", "/b/../a.txt", "//a.txt", "/zz"] {
            assert!(find(&FILES, p).is_none(), "{p}");
        }
        assert!(find(&[], "/a.txt").is_none());
    }

    #[test]
    fn parts_of_files() {
        let ask = |all: &[(header::HeaderName, &'static str)]| {
            let h: HeaderMap = all.iter().map(|(n, v)| (n.clone(), HeaderValue::from_static(v))).collect();
            part("\"1f\"", 10, true, &h)
        };
        for (asked, want) in [
            ("bytes=0-3", Part::Some(0..4)), ("bytes=4-", Part::Some(4..10)), ("bytes=-3", Part::Some(7..10)), ("bytes=0-0", Part::Some(0..1)),
            ("bytes=9-9", Part::Some(9..10)), ("bytes=5-99999999999999999999999", Part::Some(5..10)), ("bytes=-99", Part::Some(0..10)),
            ("bytes=10-", Part::Beyond), ("bytes=99999999999999999999999-", Part::Beyond), ("bytes=-0", Part::Beyond),
            ("bytes=3-2", Part::All), ("bytes=-", Part::All), ("bytes=a-b", Part::All), ("bytes=0-1,3-4", Part::All), ("items=0-1", Part::All), ("bytes=+1-2", Part::All), ("", Part::All),
        ] {
            assert_eq!(ask(&[(header::RANGE, asked)]), want, "{asked}");
        }
        assert_eq!(ask(&[]), Part::All);
        for same in ["\"1f\"", "W/\"1f\"", "\"0\", \"1f\"", "*"] {
            assert_eq!(ask(&[(header::IF_NONE_MATCH, same), (header::RANGE, "bytes=0-1")]), Part::Same, "{same}");
        }
        assert_eq!(ask(&[(header::IF_NONE_MATCH, "\"2f\", 1f")]), Part::All);
        assert_eq!(ask(&[(header::IF_RANGE, "\"1f\""), (header::RANGE, "bytes=0-1")]), Part::Some(0..2));
        assert_eq!(ask(&[(header::IF_RANGE, "\"0\""), (header::RANGE, "bytes=0-1")]), Part::All);
        assert_eq!(part("\"2f\"", 0, true, &[(header::RANGE, HeaderValue::from_static("bytes=0-"))].into_iter().collect()), Part::Beyond);
        assert_eq!(part("\"1f\"", 10, false, &[(header::RANGE, HeaderValue::from_static("bytes=0-1"))].into_iter().collect()), Part::All);
    }
}
