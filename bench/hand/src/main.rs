//! Step 1 of the spec: the Rust we want the compiler to generate, by hand.
#![forbid(unsafe_code)]
use rt::*;

#[derive(Clone, Copy)]
struct Note<'a> {
    id: i64,
    title: &'a str,
    body: &'a str,
}
fn note<'a>(a: &'a Bump, r: &DbRow) -> Result<Note<'a>, Stop> {
    Ok(Note { id: col(a, r, 0), title: col(a, r, 1), body: col(a, r, 2) })
}

static ONE: Query = Query { id: 0, sql: "SELECT id, title, body FROM \"note\" WHERE id = $1::bigint LIMIT 1", reads: &[], writes: &[] };
static LIST: Query = Query { id: 1, sql: "SELECT id, title, body FROM \"note\" ORDER BY id DESC LIMIT $1::bigint", reads: &[], writes: &[] };

struct Hand;
impl App for Hand {
    const NEEDS: &'static Needs = &Needs {
        tables: &[Table { name: "note", columns: &[Column { name: "title", says: "Text", ..PLAIN }, Column { name: "body", says: "Text", ..PLAIN }], inserts: false, ..OURS }],
        gone: &[],
        queries: &[],
    };
    const ZONES: bool = false;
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
                let n = cx.one(&ONE, &[&id], note).await?.ok_or(Stop::NotFound)?;
                let mut o = cx.buf();
                o.push_str("<article><h1>");
                n.title.html(&mut o);
                o.push_str("</h1><p>");
                n.body.html(&mut o);
                o.push_str("</p></article>");
                Ok(page(cx, "", n.title, Html(o.into_bump_str())))
            }
            (&Method::GET, ["list"]) => {
                let l = cx.all(&LIST, &[&50i64], note).await?;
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
