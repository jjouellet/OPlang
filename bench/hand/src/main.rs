//! Step 1 of the spec: the Rust we want the compiler to generate, by hand.
#![forbid(unsafe_code)]
use rt::*;

#[derive(Clone, Copy)]
struct Note<'a> {
    id: i64,
    title: &'a str,
    body: &'a str,
}
impl<'a> FromRow<'a> for Note<'a> {
    fn from_row(a: &'a Bump, r: &DbRow) -> Self {
        Note { id: r.get(0), title: col(a, r, 1), body: col(a, r, 2) }
    }
}

static ONE: Query = Query { id: 0, sql: "SELECT id, title, body FROM \"note\" WHERE id = $1::bigint LIMIT 1" };
static LIST: Query = Query { id: 1, sql: "SELECT id, title, body FROM \"note\" ORDER BY id DESC LIMIT $1::bigint" };

const COL: Column = Column { name: "title", sql: "text", null: false, unique: false, default: None, check: None, refs: None };
struct Hand;
impl App for Hand {
    const TABLES: &'static [Table] = &[Table { name: "note", columns: &[COL, Column { name: "body", ..COL }], indexes: &[], uniques: &[], inserts: false }];
    const ZONES: bool = false;
    const STYLE: &'static str = "";
    const LOGIN: Option<&'static str> = None;
    async fn handle<'a>(cx: &'a Ctx<'a>) -> Result<Reply<'a>, Stop> {
        match (cx.method(), cx.path()?) {
            (&Method::GET, ["hello", name]) => {
                let mut o = cx.buf();
                o.push_str("<h1>Hello ");
                name.html(&mut o);
                o.push_str("</h1>");
                Ok(page(cx, "", "Hello", Html(o.into_bump_str())))
            }
            (&Method::GET, ["notes", id]) => {
                let id: i64 = id.parse().map_err(|_| Stop::NotFound)?;
                let n: Note = cx.one(&ONE, &[&id]).await?.ok_or(Stop::NotFound)?;
                let mut o = cx.buf();
                o.push_str("<article><h1>");
                n.title.html(&mut o);
                o.push_str("</h1><p>");
                n.body.html(&mut o);
                o.push_str("</p></article>");
                Ok(page(cx, "", n.title, Html(o.into_bump_str())))
            }
            (&Method::GET, ["list"]) => {
                let l: &[Note] = cx.all(&LIST, &[&50i64]).await?;
                let mut o = cx.buf();
                o.push_str("<ul>");
                for n in l {
                    cx.tick();
                    o.push_str("<li><a href=\"/notes/");
                    n.id.url(&mut o);
                    o.push_str("\">");
                    n.title.html(&mut o);
                    o.push_str("</a><p>");
                    n.body.html(&mut o);
                    o.push_str("</p></li>");
                }
                o.push_str("</ul>");
                Ok(page(cx, "", "Notes", Html(o.into_bump_str())))
            }
            _ => Err(Stop::NotFound),
        }
    }
    fn tests() -> Vec<(&'static str, fn(&Ctx) -> Result<(), String>)> {
        vec![]
    }
}
fn main() -> std::process::ExitCode {
    rt::main::<Hand>()
}
