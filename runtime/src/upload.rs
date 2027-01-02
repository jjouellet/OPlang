//! Files that visitors send. The database keeps them, in the same transaction as
//! the row that they belong to, so a backup has them too.
use crate::file::{self, Part};
use crate::input::{bad, decode};
use crate::limits::{share, Places, Room};
use crate::server::{receive, REQUEST_TIME};
use crate::value::percent;
use crate::schema::{OURS, PLAIN};
use crate::{Bad, Bump, Col, Column, Ctx, Fields, Given, Kind, Pool, Query, Reply, Stop, Table, Time};
use bytes::{BufMut, Bytes, BytesMut};
use hyper::Method;
use memchr::memmem;
use std::fmt::Write;
use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::LazyLock;
use std::task::{ready, Context, Poll};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{timeout, Instant};
use tokio_postgres::{Client, Row};

/// What a form may have besides its files.
const MORE: usize = 1 << 20;
const MAX_PARTS: usize = 1000;
/// Largest head of a part.
const MAX_HEAD: usize = 8 << 10;
/// Files that are on their way. All together get an eighth of the memory, and
/// one visitor a part of that, because slow ones can take minutes.
static COMING: Places = LazyLock::new(Default::default);
/// Files go in and out in pieces of this size. Anything larger than `SMALL` is
/// counted, and could be refused halfway.
const PIECE: usize = 60 << 10;

/// Where the files are.
pub const FILES_TABLE: Table = Table {
    name: "op_file",
    columns: &[
        Column { name: "name", ..PLAIN },
        Column { name: "kind", ..PLAIN },
        Column { name: "created", sql: "timestamp with time zone", default: Some("now()"), ..PLAIN },
        Column { name: "data", sql: "bytea", ..PLAIN },
    ],
    ..OURS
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
pub struct FileId(pub(crate) i64);
impl FileId {
    pub(crate) const NONE: FileId = FileId(0);
}
impl<'a> Col<'a> for FileId {
    type Raw<'r> = i64;
    type Out = i64;
    fn read(_: &'a Bump, raw: i64) -> Option<Self> {
        Some(FileId(raw))
    }
    fn write(self, _: &'a Bump) -> i64 {
        self.0
    }
}

/// What a file is, by how it starts. What its name or the browser says about
/// that can be anything.
pub(crate) fn kind(d: &[u8]) -> &'static str {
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

/// A picture of one white dot, for tests.
const DOT: &[u8] = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00:~\x9bU\x00\x00\x00\x0aIDATx\x9cc\xf8\x0f\x00\x01\x01\x01\x00\xb18\xf6\x14\x00\x00\x00\x00IEND\xaeB`\x82";
/// A file that a visitor has in a test.
pub fn sample_file<'a>(name: &'a str, text: &'a str) -> Upload<'a> {
    Upload { name, kind: kind(text.as_bytes()), data: text.as_bytes() }
}
/// The same for a picture.
pub fn sample_image(name: &str) -> Upload<'_> {
    Upload { name, kind: kind(DOT), data: DOT }
}
/// A form with files in it, as a browser sends it, and what its `Content-Type` is.
pub(crate) fn form_with(fields: &[(&str, &str)], files: Files<'_>) -> (Vec<u8>, String) {
    // What is in such a form can be anything, and this never is.
    let mark = format!("op-{}", crate::auth::hex(&crate::auth::random::<16>()));
    let quoted = |name: &str| name.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
    let mut out = vec![];
    for (name, value) in fields {
        out.extend_from_slice(format!("--{mark}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n", quoted(name)).as_bytes());
    }
    for (name, u) in files {
        out.extend_from_slice(format!("--{mark}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", quoted(name), quoted(u.name), u.kind).as_bytes());
        out.extend_from_slice(u.data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{mark}--\r\n").as_bytes());
    (out, format!("multipart/form-data; boundary={mark}"))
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
/// The name of the field, and of the file if it is one. Not only browsers send
/// forms, and some programs write names without quotes, or in the way that other
/// headers have for letters like é: `filename*=utf-8''caf%C3%A9.txt`.
fn names<'b>(arena: &'b Bump, head: &'b str) -> Option<(&'b str, Option<&'b str>)> {
    let mut lines = head.split("\r\n").filter_map(|l| l.split_once(':'));
    let line = lines.find(|l| l.0.trim().eq_ignore_ascii_case("content-disposition"))?.1;
    let (mut rest, mut name, mut file, mut better) = (line.trim().strip_prefix("form-data")?, None, None, None);
    while let Some((key, after)) = rest.split_once('=') {
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => {
                let (value, next) = after.split_once(';').unwrap_or((after, ""));
                (value.trim(), next)
            }
        };
        match key.trim_matches([';', ' ']) {
            "name" => name = Some(value),
            "filename" => file = Some(value),
            "filename*" => better = value.rsplit('\'').next().and_then(|v| decode(arena, v, false)).or(Some(value)),
            _ => {}
        }
        rest = next;
    }
    Some((name?, better.or(file)))
}
/// The name of a file without folders, and without what nobody can see.
fn plain_name<'a>(cx: &Ctx<'a>, name: &str) -> &'a str {
    let name = name.replace("%22", "\"");
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut o = cx.buf();
    let seen = |c: &char| !c.is_control() && !crate::parse::unseen(*c);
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
    /// The first piece of it.
    pub data: Bytes,
    pub rest: Option<Box<Rest>>,
}
/// What still has to come from the database. Each piece is read when the visitor
/// has taken the one before, so that a large file needs as little memory as a
/// small one, however slow they are.
pub(crate) struct Rest {
    pool: Rc<Pool>,
    piece: &'static Query,
    id: i64,
    pub left: Range<usize>,
    next: Option<Reading>,
}
type Reading = Pin<Box<dyn Future<Output = Result<Vec<Row>, Stop>>>>;
impl Rest {
    /// Where the next piece starts, counted from 1, and how long it is.
    fn want(&self) -> (i32, i32) {
        (self.left.start as i32 + 1, self.left.len().min(PIECE) as i32)
    }
    fn take(&mut self, rows: &[Row]) -> Result<Bytes, Stop> {
        let data: &[u8] = rows.first().ok_or(Stop::NotFound)?.get(0);
        if data.len() != self.want().1 as usize {
            return Err(Stop::Internal("another program has changed a file".into()));
        }
        self.left.start += data.len();
        Ok(Bytes::copy_from_slice(data))
    }
    pub fn poll(&mut self, c: &mut Context<'_>) -> Poll<Result<Bytes, Stop>> {
        let (from, n) = self.want();
        let next = self.next.get_or_insert_with(|| {
            let (pool, piece, id) = (self.pool.clone(), self.piece, self.id);
            Box::pin(async move { timeout(REQUEST_TIME, pool.read(piece, &[&id, &from, &n])).await.unwrap_or(Err(Stop::Busy)) })
        });
        let rows = ready!(next.as_mut().poll(c));
        self.next = None;
        Poll::Ready(rows.and_then(|r| self.take(&r)))
    }
}

impl<'a> Ctx<'a> {
    /// Reads a form with files in it. Only now, because until the access rule is
    /// checked, nobody gets to send this much.
    pub async fn upload(&'a self, max: usize) -> Result<(Fields<'a>, Files<'a>), Stop> {
        let of = boundary(self.req.header("content-type").unwrap_or(""));
        let (Some(of), Some(mut body)) = (of, self.incoming.take()) else {
            return Err(Stop::Invalid("Expected multipart/form-data.".into()));
        };
        let mut room = Room::new(&COMING, self.req.visitor(), share(8));
        // `receive` has limits of its own, which depend on how fast it comes in.
        // This is longer than it lets anyone take, with time to wait for room.
        self.until.set(Instant::now() + crate::server::longest(max + MORE) + Duration::from_secs(3600));
        let all = receive(&mut body, max + MORE, &mut room).await;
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
        *self.room.borrow_mut() = Some(room);
        self.form_of(self.late.get_or_init(|| all), of)
    }
    fn form_of(&self, body: &'a [u8], boundary: &str) -> Result<(Fields<'a>, Files<'a>), Stop> {
        let wrong = || Stop::Invalid("The input is not a valid form.".into());
        let (mut fields, mut files) = (self.list(), self.list());
        for (head, data) in parts(body, boundary).ok_or_else(wrong)? {
            match names(self.arena, head).ok_or_else(wrong)? {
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
        let whole = self.late.get().filter(|_| u.data.len() > PIECE);
        let Some(whole) = whole else {
            let rows = self.rows(add, &[&u.name, &u.kind, &u.data]).await?;
            return rows.first().map(|r| FileId(r.get(0))).ok_or_else(|| Stop::Internal("a file was not saved".into()));
        };
        let (start, end) = row_of(&u);
        let pieces = u.data.chunks(PIECE).map(|d| whole.slice_ref(d));
        self.pour(COPY, [start].into_iter().chain(pieces).chain([end]), NUMBER).await.map(FileId)
    }

    /// Answers with a file. What is in it never changes, so its number says
    /// whether a browser has it already.
    pub async fn file(&self, about: &Query, piece: &'static Query, f: FileId) -> Result<Reply<'a>, Stop> {
        let rows = self.rows(about, &[&f.0]).await?;
        let r = rows.first().ok_or(Stop::NotFound)?;
        let (name, given, size, created): (&str, &str, i32, Time) = (r.get(0), r.get(1), r.get(2), r.get(3));
        // Others may have written to this table too.
        let kind = SHOWN.iter().find(|k| **k == given).copied();
        // After an older backup, another file can get the same number.
        let (tag, size) = (format!("\"f{}-{:x}\"", f.0, created.0), size as usize);
        let mut ascii = self.buf();
        ascii.extend(name.chars().map(|c| if c.is_ascii_graphic() && !"\"\\%".contains(c) || c == ' ' { c } else { '_' }));
        let mut all = self.buf();
        percent(&mut all, name);
        let place = format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{all}", if kind.is_some() { "inline" } else { "attachment" });
        let mut out = Sending { status: 200, kind: kind.unwrap_or(ANY), tag, place, range: None, data: Bytes::new(), rest: None };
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
            out.rest = Some(Box::new(Rest { pool: self.pool.clone(), piece, id: f.0, left: wanted, next: None }));
        }
        let (status, mut all) = (out.status, self.sending.borrow_mut());
        all.push(out);
        Ok(Reply { status, kind: Kind::File(all.len() - 1), text: "" })
    }
    /// The file that a reply is about, with its first piece. Nothing is read for
    /// a request that only asks about it.
    pub(crate) async fn start_file(&self, n: usize) -> Result<Sending, Stop> {
        let mut out = self.sending.take().into_iter().nth(n).ok_or_else(|| Stop::Internal("a file is not there".into()))?;
        if let Some(rest) = out.rest.as_mut().filter(|_| self.req.parts.method != Method::HEAD) {
            let (from, n) = rest.want();
            // This request may have only just saved it.
            out.data = rest.take(&self.rows(rest.piece, &[&rest.id, &from, &n]).await?)?;
            out.rest.take_if(|r| r.left.is_empty());
        }
        Ok(out)
    }
}

/// How a large file gets into the database: one row, in the format that Postgres
/// calls binary. Each value comes after its length.
const COPY: &str = "COPY op_file (name, kind, data) FROM STDIN (FORMAT binary)";
/// The number that it got there.
const NUMBER: &str = "SELECT currval(pg_get_serial_sequence('op_file', 'id'))";
/// What comes before the file itself, and what comes after it.
fn row_of(u: &Upload) -> (Bytes, Bytes) {
    let mut b = BytesMut::new();
    b.put_slice(b"PGCOPY\n\xff\r\n\0");
    // Nothing special, and nothing more about that. Then a row of three values.
    b.put_slice(&[0; 8]);
    b.put_i16(3);
    for v in [u.name, u.kind] {
        b.put_i32(v.len() as i32);
        b.put_slice(v.as_bytes());
    }
    b.put_i32(u.data.len() as i32);
    (b.freeze(), Bytes::from_static(&[0xff, 0xff]))
}

/// Removes the files that no row refers to any more. Other programs can use the
/// same files, so it asks the database who does.
pub(crate) async fn tidy(db: &Client, stop: &watch::Receiver<bool>) -> Result<(), tokio_postgres::Error> {
    let who = "SELECT format('SELECT FROM %s WHERE %I = f.id', c.conrelid::regclass, a.attname) FROM pg_constraint c \
               JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1] WHERE c.contype = 'f' AND c.confrelid = 'op_file'::regclass";
    let mut unused = String::from("f.created < now() - interval '1 hour'");
    let rows = db.query(who, &[]).await?;
    // Without any rule about it, nobody can tell which ones are in use.
    if rows.is_empty() {
        return Ok(());
    }
    for r in &rows {
        let _ = write!(unused, " AND NOT EXISTS ({})", r.get::<_, &str>(0));
    }
    // There can be many, and large ones, but no query may take long. So it looks
    // at some at a time, and removes one at a time.
    let look = db.prepare(&format!(
        "WITH f AS MATERIALIZED (SELECT id, created FROM op_file WHERE id > $1 ORDER BY id LIMIT 1000) \
         SELECT (SELECT max(id) FROM f), ARRAY(SELECT f.id FROM f WHERE {unused} ORDER BY f.id)"
    )).await?;
    let remove = db.prepare(&format!("DELETE FROM op_file f WHERE f.id = $1 AND {unused}")).await?;
    let mut last = Some(i64::MIN);
    while let Some(from) = last {
        let r = db.query_one(&look, &[&from]).await?;
        for id in r.get::<_, Vec<i64>>(1) {
            if *stop.borrow() {
                return Ok(());
            }
            match db.execute(&remove, &[&id]).await {
                // Someone began to use it just now.
                Err(e) if e.code().is_some_and(|c| c.code() == "23503") => {}
                r => _ = r?,
            }
        }
        last = r.get(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    /// A test sends its files as a browser does.
    #[test]
    fn sends_files() {
        testing(|cx| {
            let files = [("a\"b", sample_file("x\"y.csv", "1\r\n--op-\r\n2")), ("pic", sample_image("cat.png"))];
            let (body, kind) = form_with(&[("title", "é\r\n")], &files);
            let (fields, back) = cx.form_of(cx.arena.alloc_slice_copy(&body), boundary(&kind).unwrap()).unwrap();
            assert_eq!(fields, [("title", "é\r\n")]);
            let of: Vec<_> = back.iter().map(|(n, u)| (*n, u.name(), u.kind(), u.data)).collect();
            assert_eq!(of, [("a%22b", "x\"y.csv", ANY, files[0].1.data), ("pic", "cat.png", "image/png", DOT)]);
            assert!(in_image(files[1].1).is_ok() && in_image(files[0].1).is_err());
        });
    }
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
            // Other programs write names in other ways.
            for (names, want) in [("name=f; filename=a.txt", "a.txt"), ("name=\"f\"; filename*=utf-8''caf%C3%A9.txt", "caf\u{e9}.txt"), ("name=f; filename=\"caf_.txt\"; filename*=UTF-8'en'caf%C3%A9.txt", "caf\u{e9}.txt"), ("filename=a.txt;name=f", "a.txt"), ("name=\"f\"; filename*=x%zz", "x%zz")] {
                let body = cx.arena.alloc_str(&format!("--b\r\nContent-Disposition: form-data; {names}\r\n\r\nabc\r\n--b--"));
                let (fields, files) = cx.form_of(body.as_bytes(), "b").unwrap();
                assert_eq!((fields.len(), files[0].0, files[0].1.name(), files[0].1.data), (0, "f", want, &b"abc"[..]), "{names}");
            }
            assert_eq!(cx.form_of(b"--b\r\nContent-Disposition: form-data; name=a\r\n\r\nx=1; y\r\n--b--", "b").unwrap().0, [("a", "x=1; y")]);
            assert_eq!([plain_name(cx, "../../etc/passwd"), plain_name(cx, "\r\n"), plain_name(cx, " a b\u{7}.txt "), plain_name(cx, "a\u{3164}\u{202e}b\u{e0041}.txt")], ["passwd", "file", "a b.txt", "ab.txt"]);
        });
        assert_eq!([boundary("multipart/form-data; boundary=x-1"), boundary("Multipart/Form-Data; charset=utf-8; boundary=\"x 2\"")], [Some("x-1"), Some("x 2")]);
        assert_eq!([boundary("multipart/form-data"), boundary("multipart/form-data; boundary="), boundary("text/plain; boundary=x")], [None; 3]);
    }

    #[test]
    fn damaged_uploads() {
        let good = b"--b-1\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nCaf\xc3\xa9\r\n--b-1\r\nContent-Disposition: form-data; name=\"f\"; filename=\"a.png\"\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\n\x1a\n\0\xff\r\n--b-1\r\nContent-Disposition: form-data; name=g; filename*=utf-8''caf%C3%A9.txt\r\n\r\nabc\r\n--b-1--\r\n";
        let pieces: [&[u8]; 14] = [b"\r\n", b"--b-1", b"--b-1--", b"\r\n\r\n", b"\"", b";", b"=", b"filename=", b"name=", b"%ff", b"../", b"\xe2\x80\xae", b"\0", b"form-data"];
        let mut chance = crate::noise::Chance::new(6);
        let mut fine = 0;
        for _ in 0..20_000 {
            let body = chance.damage(good, &pieces);
            testing(|cx| {
                let body = cx.arena.alloc_slice_copy(&body);
                let Ok((fields, files)) = cx.form_of(body, "b-1") else { return };
                fine += 1;
                assert!(fields.iter().map(|f| f.1.len()).chain(files.iter().map(|f| f.1.data.len())).sum::<usize>() < body.len());
                // The mark ends a part, so it is never in one.
                assert!(files.iter().all(|f| memmem::find(f.1.data, b"\r\n--b-1").is_none()));
                for (_, f) in files {
                    let name = f.name();
                    assert!((1..=200).contains(&name.chars().count()) && !name.contains(['/', '\\', '\0', '\r', '\n', '\u{202e}']), "{name:?}");
                    _ = (f.text(), in_image(*f), check_size(*f, 1, 5));
                }
            });
            let kind = chance.damage_text("multipart/form-data; charset=utf-8; boundary=\"b-1\"", &[";", "=", "\"", "boundary=", " "]);
            assert!(boundary(&kind).is_none_or(|b| (1..=70).contains(&b.len())));
        }
        assert!((1_000..15_000).contains(&fine), "{fine}");
    }

    #[test]
    fn long_uploads() {
        let mark = format!("x{}", "-".repeat(69));
        let form = |head: &str, data: &str| format!("--{mark}\r\nContent-Disposition: form-data; name=a{head}\r\n\r\n{data}\r\n--{mark}--");
        // What looks like the mark until its last letter.
        let almost = format!("\r\n--{}", &mark[..69]);
        for (what, one) in [("dashes", "-"), ("line breaks", "\r\n"), ("nearly the mark", almost.as_str())] {
            crate::noise::grows_evenly(what, 40_000 / one.len(), |n| form("", &one.repeat(n)), |s| assert!(parts(s.as_bytes(), &mark).is_some()));
        }
        for (what, one) in [("parts of a head", ";a=b"), ("quotes", ";a=\"\""), ("signs", "="), ("names", "; name=a")] {
            crate::noise::grows_evenly(what, 100, |n| form(&one.repeat(n), "x"), |s| testing(|cx| _ = cx.form_of(cx.arena.alloc_str(s).as_bytes(), &mark)));
        }
        crate::noise::grows_evenly("many parts", 100, |n| format!("{}--{mark}--", format!("--{mark}\r\nContent-Disposition: form-data; name=a\r\n\r\nx\r\n").repeat(n)), |s| testing(|cx| assert!(cx.form_of(cx.arena.alloc_str(s).as_bytes(), &mark).is_ok())));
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
