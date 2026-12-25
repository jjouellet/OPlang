//! Files that visitors send. The database keeps them, in the same transaction as
//! the row that they belong to, so a backup has them too.
use crate::auth::{Place, Places};
use crate::file::{self, Part};
use crate::input::bad;
use crate::limits::{outgoing_bytes, share, Held};
use crate::server::{receive, BODY_TIME, REQUEST_TIME, SLOW};
use crate::value::percent;
use crate::{Bad, Bump, Col, Column, Ctx, Fields, Given, Kind, Query, Reply, Stop, Table};
use bytes::Bytes;
use hyper::body::Body;
use hyper::Method;
use memchr::memmem;
use std::fmt::Write;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::time::{timeout, Instant};
use tokio_postgres::Client;

/// What a form may have besides its files.
const MORE: usize = 1 << 20;
const MAX_PARTS: usize = 1000;
/// Largest head of a part.
const MAX_HEAD: usize = 8 << 10;
/// The slowest that a file may come in, in bytes a second.
const SLOWEST: usize = 64 << 10;
/// Megabytes that are on their way. All files together get an eighth of the
/// memory, and one visitor a part of that, because slow ones can take minutes.
static COMING: Places = LazyLock::new(Default::default);

const TEXT: Column = Column { name: "name", sql: "text", null: false, unique: false, default: None, check: None, refs: None };
/// Where the files are.
pub const FILES_TABLE: Table = Table {
    name: "op_file",
    columns: &[
        TEXT,
        Column { name: "kind", ..TEXT },
        Column { name: "created", sql: "timestamp with time zone", default: Some("now()"), ..TEXT },
        Column { name: "data", sql: "bytea", ..TEXT },
    ],
    indexes: &[],
    uniques: &[],
    inserts: true,
};

/// A file in a request.
#[derive(Clone, Copy)]
pub struct Upload<'a> {
    name: &'a str,
    kind: &'static str,
    data: &'a [u8],
}
pub type Files<'a> = &'a [(&'a str, Upload<'a>)];
impl Given for Upload<'_> {
    fn filled(&self) -> bool {
        true
    }
}

/// A file that the database has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileId(i64);
impl<'a> Col<'a> for FileId {
    type Raw<'r> = i64;
    type Out = i64;
    fn read(_: &'a Bump, raw: i64) -> Self {
        FileId(raw)
    }
    fn write(self, _: &'a Bump) -> i64 {
        self.0
    }
}

/// What a file is, by how it starts. What its name or the browser says about
/// that can be anything.
fn kind(d: &[u8]) -> &'static str {
    let at = |n: usize, s: &[u8]| d.get(n..).is_some_and(|d| d.starts_with(s));
    let brand = |all: &[&[u8; 4]]| at(4, b"ftyp") && all.iter().any(|b| at(8, &b[..]));
    let all = [
        ("image/png", at(0, b"\x89PNG\r\n\x1a\n")),
        ("image/jpeg", at(0, b"\xff\xd8\xff")),
        ("image/gif", at(0, b"GIF87a") || at(0, b"GIF89a")),
        ("image/webp", at(0, b"RIFF") && at(8, b"WEBP")),
        ("image/avif", brand(&[b"avif", b"avis"])),
        ("audio/mp4", brand(&[b"M4A ", b"M4B "])),
        ("video/mp4", brand(&[b"isom", b"iso2", b"iso4", b"iso5", b"iso6", b"mp41", b"mp42", b"avc1", b"M4V ", b"dash"])),
        ("video/webm", at(0, b"\x1a\x45\xdf\xa3")),
        ("audio/mpeg", at(0, b"ID3") || [b"\xff\xfb", b"\xff\xf3", b"\xff\xf2"].iter().any(|s| at(0, &s[..]))),
        ("audio/ogg", at(0, b"OggS")),
        ("audio/wav", at(0, b"RIFF") && at(8, b"WAVE")),
        ("application/pdf", at(0, b"%PDF-")),
        ("application/zip", at(0, b"PK\x03\x04")),
    ];
    all.iter().find(|k| k.1).map_or(ANY, |k| k.0)
}
const ANY: &str = "application/octet-stream";
/// Kinds that a browser may show as a part of a page. No script can be in them.
const SHOWN: [&str; 11] = [
    "image/png", "image/jpeg", "image/gif", "image/webp", "image/avif", "audio/mp4", "video/mp4", "video/webm", "audio/mpeg", "audio/ogg", "audio/wav",
];

pub fn in_upload(u: Upload<'_>) -> Result<Upload<'_>, Bad> {
    Ok(u)
}
pub fn in_image(u: Upload<'_>) -> Result<Upload<'_>, Bad> {
    if u.kind.starts_with("image/") { Ok(u) } else { Err(bad("must be a picture: PNG, JPEG, GIF, WebP or AVIF")) }
}
pub fn check_size(u: Upload, min: i64, max: i64) -> Result<(), Bad> {
    let size = |n: i64| match n {
        1_000_000.. => format!("{} MB", (n as f64 / 100_000.0).round() / 10.0),
        1_000.. => format!("{} kB", (n as f64 / 100.0).round() / 10.0),
        _ => format!("{n} bytes"),
    };
    match u.size() {
        n if n < min => Err(bad(format!("must be at least {}", size(min)))),
        n if n > max => Err(bad(format!("must be at most {}", size(max)))),
        _ => Ok(()),
    }
}

impl<'a> Upload<'a> {
    /// What the visitor called it.
    pub fn name(self) -> &'a str {
        self.name
    }
    pub fn kind(self) -> &'static str {
        self.kind
    }
    pub fn size(self) -> i64 {
        self.data.len() as i64
    }
    /// What it says, if it is text.
    pub fn text(self) -> Option<&'a str> {
        let text = std::str::from_utf8(self.data).ok().filter(|t| !t.contains('\0'))?;
        Some(text.trim_start_matches('\u{feff}'))
    }
}

/// What separates the parts, from `multipart/form-data; boundary=x`.
fn boundary(kind: &str) -> Option<&str> {
    let (kind, more) = kind.split_once(';')?;
    let of = more.split(';').find_map(|p| p.trim().strip_prefix("boundary="))?;
    let of = of.trim_matches('"');
    (kind.trim().eq_ignore_ascii_case("multipart/form-data") && (1..=70).contains(&of.len())).then_some(of)
}
/// Takes the body apart: the head of each part, and what is in it.
fn parts<'b>(body: &'b [u8], boundary: &str) -> Option<Vec<(&'b str, &'b [u8])>> {
    let mark = format!("\r\n--{boundary}");
    let next = memmem::Finder::new(&mark);
    // There is no line break before the first one.
    let (mut rest, mut out) = (body.strip_prefix(&mark.as_bytes()[2..])?, vec![]);
    while !rest.starts_with(b"--") {
        rest = rest.strip_prefix(b"\r\n")?;
        let end = next.find(rest)?;
        let part = &rest[..end];
        let head = memmem::find(&part[..part.len().min(MAX_HEAD)], b"\r\n\r\n")?;
        out.push((std::str::from_utf8(&part[..head]).ok()?, &part[head + 4..]));
        if out.len() > MAX_PARTS {
            return None;
        }
        rest = &rest[end + mark.len()..];
    }
    Some(out)
}
/// The name of the field, and of the file if it is one.
fn names(head: &str) -> Option<(&str, Option<&str>)> {
    let mut lines = head.split("\r\n").filter_map(|l| l.split_once(':'));
    let line = lines.find(|l| l.0.trim().eq_ignore_ascii_case("content-disposition"))?.1;
    let (mut rest, mut name, mut file) = (line.trim().strip_prefix("form-data")?, None, None);
    while let Some((key, after)) = rest.split_once("=\"") {
        let (value, next) = after.split_once('"')?;
        match key.trim_matches([';', ' ']) {
            "name" => name = Some(value),
            "filename" => file = Some(value),
            _ => {}
        }
        rest = next;
    }
    Some((name?, file))
}
/// The name of a file without folders, and without what nobody can see.
fn plain_name<'a>(cx: &Ctx<'a>, name: &str) -> &'a str {
    let name = name.replace("%22", "\"");
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut o = cx.buf();
    let seen = |c: &char| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    name.trim().chars().filter(seen).take(200).for_each(|c| o.push(c));
    if o.is_empty() {
        o.push_str("file");
    }
    crate::done(o)
}

/// A file on its way to a visitor.
pub(crate) struct Sending {
    pub status: u16,
    pub kind: &'static str,
    pub tag: String,
    /// `Content-Disposition`.
    pub place: String,
    pub range: Option<String>,
    pub data: Bytes,
}

impl<'a> Ctx<'a> {
    /// Reads a form with files in it. Only now, because until the access rule is
    /// checked, nobody gets to send this much.
    pub async fn upload(&'a self, max: usize) -> Result<(Fields<'a>, Files<'a>), Stop> {
        let of = boundary(self.req.header("content-type").unwrap_or(""));
        let (Some(of), Some(mut body)) = (of, self.incoming.take()) else {
            return Err(Stop::Invalid("Expected multipart/form-data.".into()));
        };
        let most = max + MORE;
        let size = body.size_hint().exact().map_or(most, |n| n as usize);
        let time = BODY_TIME + Duration::from_secs((size.min(most) / SLOWEST) as u64);
        let (mut held, places) = (Held::default(), (share(8) >> 20).max(1));
        let place = Place::take(&COMING, self.req.visitor(), (size >> 20).clamp(1, places), places);
        self.until.set(Instant::now() + time + REQUEST_TIME);
        let all = match (size > most, &place) {
            (true, _) => Err((413, "")),
            (_, None) => Err((503, "")),
            _ => timeout(time, receive(&mut body, most, &mut held)).await.unwrap_or(Err(SLOW)),
        };
        self.until.set(Instant::now() + REQUEST_TIME);
        let all = all.map_err(|(status, why)| {
            // The rest is still coming.
            *self.incoming.borrow_mut() = matches!(status, 413 | 503).then_some(body);
            match status {
                413 => Stop::Refused(413, "These files are too large."),
                503 => Stop::Busy,
                _ => Stop::Refused(status, why),
            }
        })?;
        *self.held.borrow_mut() = (held, place);
        self.form_of(self.late.get_or_init(|| all), of)
    }
    fn form_of(&self, body: &'a [u8], boundary: &str) -> Result<(Fields<'a>, Files<'a>), Stop> {
        let wrong = || Stop::Invalid("The input is not a valid form.".into());
        let (mut fields, mut files) = (self.list(), self.list());
        for (head, data) in parts(body, boundary).ok_or_else(wrong)? {
            match names(head).ok_or_else(wrong)? {
                (name, None) => fields.push((name, std::str::from_utf8(data).map_err(|_| Stop::Invalid("The input is not valid text.".into()))?)),
                // Without a choice, browsers send a file without a name.
                (_, Some("")) if data.is_empty() => {}
                (name, Some(file)) => files.push((name, Upload { name: plain_name(self, file), kind: kind(data), data })),
            }
        }
        Ok((fields.into_bump_slice(), files.into_bump_slice()))
    }

    /// Saves a file with everything else that this request changes.
    pub async fn keep(&self, add: &Query, u: Upload<'_>) -> Result<FileId, Stop> {
        // The driver makes a copy.
        let mut held = Held::default();
        if !held.set(u.data.len()) {
            return Err(Stop::Busy);
        }
        let rows = self.rows(add, &[&u.name, &u.kind, &u.data]).await?;
        rows.first().map(|r| FileId(r.get(0))).ok_or_else(|| Stop::Internal("a file was not saved".into()))
    }

    /// Answers with a file. What is in it never changes, so its number says
    /// whether a browser has it already.
    pub async fn file(&self, about: &Query, piece: &Query, f: FileId) -> Result<Reply<'a>, Stop> {
        let rows = self.rows(about, &[&f.0]).await?;
        let r = rows.first().ok_or(Stop::NotFound)?;
        let (name, given, size): (&str, &str, i32) = (r.get(0), r.get(1), r.get(2));
        // Others may have written to this table too.
        let kind = SHOWN.iter().find(|k| **k == given).copied();
        let (tag, size) = (format!("\"f{}\"", f.0), size as usize);
        let mut ascii = self.buf();
        ascii.extend(name.chars().map(|c| if c.is_ascii_graphic() && !"\"\\%".contains(c) || c == ' ' { c } else { '_' }));
        let mut all = self.buf();
        percent(&mut all, name);
        let place = format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{all}", if kind.is_some() { "inline" } else { "attachment" });
        let mut out = Sending { status: 200, kind: kind.unwrap_or(ANY), tag, place, range: None, data: Bytes::new() };
        let wanted = match file::part(&out.tag, size, self.req.parts.method == Method::GET, &self.req.parts.headers) {
            Part::All => 0..size,
            Part::Same => {
                out.status = 304;
                0..0
            }
            Part::Some(r) => {
                out.status = 206;
                out.range = Some(format!("bytes {}-{}/{size}", r.start, r.end - 1));
                r
            }
            Part::Beyond => {
                out.status = 416;
                out.range = Some(format!("bytes */{size}"));
                0..0
            }
        };
        if !wanted.is_empty() {
            let rows = self.rows(piece, &[&f.0, &(wanted.start as i32 + 1), &(wanted.len() as i32)]).await?;
            let r = rows.first().ok_or(Stop::NotFound)?;
            out.data = outgoing_bytes(r.get(0)).ok_or(Stop::Busy)?;
        }
        let status = out.status;
        *self.sending.borrow_mut() = Some(out);
        Ok(Reply { status, kind: Kind::File, text: "" })
    }
}

/// Removes the files that no row refers to any more. Other programs can use the
/// same files, so it asks the database who does.
pub(crate) async fn tidy(client: &Client) -> Result<(), tokio_postgres::Error> {
    let who = "SELECT format('SELECT FROM %s WHERE %I = f.id', c.conrelid::regclass, a.attname) FROM pg_constraint c \
               JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1] WHERE c.contype = 'f' AND c.confrelid = 'op_file'::regclass";
    let mut sql = String::from("DELETE FROM op_file f WHERE f.created < now() - interval '1 hour'");
    let rows = client.query(who, &[]).await?;
    for r in &rows {
        let _ = write!(sql, " AND NOT EXISTS ({})", r.get::<_, &str>(0));
    }
    // Without any rule about it, nobody can tell which ones are in use.
    if !rows.is_empty() {
        client.batch_execute(&sql).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    #[test]
    fn takes_forms_apart() {
        let body = "--b\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\na\r\n--bb\r\n--b\r\ncontent-disposition: form-data; name=\"f\"; filename=\"C:\\x\\a%22;=\u{202e}b.png\"\r\nContent-Type: text/html\r\n\r\n\u{89}PNG\r\n\r\n--b\r\nContent-Disposition: form-data; name=\"g\"; filename=\"\"\r\n\r\n\r\n--b--\r\n";
        // The mark is a whole line in real forms. This one is short on purpose.
        assert!(parts(body.as_bytes(), "b").is_none());
        let body = body.replace("--bb", "-bb");
        testing(|cx| {
            let body = cx.arena.alloc_str(&body);
            let (fields, files) = cx.form_of(body.as_bytes(), "b").unwrap();
            assert_eq!(fields, [("title", "a\r\n-bb")]);
            assert_eq!((files.len(), files[0].0, files[0].1.name(), files[0].1.kind(), files[0].1.size()), (1, "f", "a\";=b.png", ANY, 7));
            for wrong in ["", "--b", "--b\r\n", "--b\r\n\r\n", "--b\r\nx\r\n\r\n\r\n--b--", "--b\r\nContent-Disposition: form-data\r\n\r\n\r\n--b--", "--b\r\nContent-Disposition: form-data; name=\"a\r\n\r\n\r\n--b--", "--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nx"] {
                assert!(cx.form_of(cx.arena.alloc_str(wrong).as_bytes(), "b").is_err(), "{wrong:?}");
            }
            assert_eq!(cx.form_of(b"--b--", "b").unwrap().0.len(), 0);
            assert_eq!([plain_name(cx, "../../etc/passwd"), plain_name(cx, "\r\n"), plain_name(cx, " a b\u{7}.txt ")], ["passwd", "file", "a b.txt"]);
        });
        assert_eq!([boundary("multipart/form-data; boundary=x-1"), boundary("Multipart/Form-Data; charset=utf-8; boundary=\"x 2\"")], [Some("x-1"), Some("x 2")]);
        assert_eq!([boundary("multipart/form-data"), boundary("multipart/form-data; boundary="), boundary("text/plain; boundary=x")], [None; 3]);
    }

    #[test]
    fn kinds() {
        for (start, want) in [
            (&b"\x89PNG\r\n\x1a\n...."[..], "image/png"),
            (b"\xff\xd8\xff\xe0", "image/jpeg"),
            (b"GIF89a", "image/gif"),
            (b"RIFF....WEBPVP8 ", "image/webp"),
            (b"RIFF....WAVEfmt ", "audio/wav"),
            (b"....ftypavif", "image/avif"),
            (b"....ftypisom", "video/mp4"),
            (b"....ftypheic", ANY),
            (b"%PDF-1.7", "application/pdf"),
            (b"<svg xmlns=", ANY),
            (b"<html>", ANY),
            (b"", ANY),
        ] {
            assert_eq!(kind(start), want);
        }
        let of = |data: &'static [u8]| Upload { name: "a", kind: kind(data), data };
        assert!(in_image(of(b"GIF89a<script>")).is_ok() && in_image(of(b"%PDF-1.7")).is_err() && in_image(of(b"<svg")).is_err());
        assert_eq!([of(b"\xef\xbb\xbfa,b").text(), of(b"a\0b").text(), of(b"\xff").text()], [Some("a,b"), None, None]);
        let why = |max| check_size(of(b"GIF89a"), 0, max).err().map(|b| b.to_string());
        assert_eq!([why(6), why(5)], [None, Some("The input must be at most 5 bytes.".into())]);
        assert!(check_size(of(b""), 2_500_000, 9).unwrap_err().to_string().contains("2.5 MB"));
    }
}
