//! What a route answers: pages, data, text, redirects and errors.
use crate::value::percent;
use crate::{esc, Buf, Ctx, Html, Language, Method, Put, Url};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Page,
    Json,
    Text,
    Xml,
    /// Which one it is, of those in the request's `sending`.
    File(usize),
    Redirect,
    Error,
}

#[derive(Clone, Copy)]
pub struct Reply<'a> {
    pub(crate) status: u16,
    pub(crate) kind: Kind,
    /// The content. For a redirect where it leads, for an error what is wrong.
    pub(crate) text: &'a str,
}

/// XML built by the compiler. There is no function from text to `Xml`.
#[derive(Clone, Copy)]
pub struct Xml<'a>(pub &'a str);

pub fn error(status: u16, message: &str) -> Reply<'_> {
    Reply { status, kind: Kind::Error, text: message }
}
pub fn redirect(to: &str) -> Reply<'_> {
    Reply { status: 303, kind: Kind::Redirect, text: to }
}
/// To another site. A link from people can have letters that a header cannot.
pub fn redirect_to<'a>(cx: &Ctx<'a>, u: Url<'a>) -> Reply<'a> {
    if u.0.is_ascii() {
        return redirect(u.0);
    }
    let mut o = cx.buf();
    u.0.chars().for_each(|c| if c.is_ascii() { o.push(c) } else { percent(&mut o, c.encode_utf8(&mut [0; 4])) });
    redirect(o.into_bump_str())
}
/// For good, so browsers and search engines remember it. That is only possible
/// for a page: what was sent to another kind of route is not sent again.
pub fn moved<'a>(cx: &Ctx<'a>, to: &'a str) -> Reply<'a> {
    match *cx.method() {
        Method::GET => Reply { status: 301, ..redirect(to) },
        _ => redirect(to),
    }
}
pub fn plain_text(text: &str) -> Reply<'_> {
    Reply { status: 200, kind: Kind::Text, text }
}
pub fn xml<'a>(cx: &Ctx<'a>, x: Xml) -> Reply<'a> {
    let mut o = Buf::with_capacity_in(x.0.len() + 40, cx.arena);
    o.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    o.push_str(x.0);
    Reply { status: 200, kind: Kind::Xml, text: o.into_bump_str() }
}
/// The same answer with another status. A redirect keeps its own, and what
/// went wrong cannot turn into a success.
pub fn with_status(status: u16, r: Reply<'_>) -> Reply<'_> {
    match r.kind {
        Kind::Redirect | Kind::File(_) => r,
        Kind::Error if status < 400 => r,
        _ => Reply { status, ..r },
    }
}

/// What search engines, and sites that show a link, want to know about a page.
#[derive(Clone, Copy, Default)]
pub struct PageInfo<'a> {
    pub description: Option<&'a str>,
    pub image: Option<Url<'a>>,
    pub language: Option<Language>,
    /// The main address of this page, if it has more than one.
    pub address: Option<Url<'a>>,
    pub feed: Option<Url<'a>>,
    pub hidden: Option<bool>,
}

pub fn page<'a>(cx: &Ctx<'a>, style: &str, title: &str, body: Html) -> Reply<'a> {
    page_about(cx, style, title, body, PageInfo::default())
}
pub fn page_about<'a>(cx: &Ctx<'a>, style: &str, title: &str, body: Html, about: PageInfo) -> Reply<'a> {
    let mut o = Buf::with_capacity_in(body.0.len() + 512, cx.arena);
    o.push_str("<!doctype html><html lang=\"");
    match about.language {
        None => o.push_str("en"),
        Some(l) => {
            l.text(&mut o);
            if l.right_to_left() {
                o.push_str("\" dir=\"rtl");
            }
        }
    }
    o.push_str("\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>");
    esc(&mut o, title);
    o.push_str("</title>");
    described(cx, &mut o, title, about);
    o.push_str(style);
    if let Some(script) = crate::live::reload() {
        o.push_str("<script type=\"module\">");
        o.push_str(script);
        o.push_str("</script>");
    }
    if cx.live.get() {
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(body.0, &mut h);
        cx.print.set(std::hash::Hasher::finish(&h));
        let _ = std::fmt::Write::write_fmt(&mut o, format_args!("<meta name=\"op-live\" content=\"{:x}\"><script type=\"module\">", cx.print.get()));
        o.push_str(crate::live::SCRIPT);
        o.push_str("</script>");
    }
    o.push_str("</head><body>");
    o.push_str(body.0);
    o.push_str("</body></html>");
    Reply { status: 200, kind: Kind::Page, text: o.into_bump_str() }
}
fn described(cx: &Ctx, o: &mut Buf, title: &str, about: PageInfo) {
    let mut put = |before: &str, value: &str| {
        o.push_str(before);
        esc(o, value);
        o.push_str("\">");
    };
    if about.hidden == Some(true) {
        put("<meta name=\"robots\" content=\"", "noindex");
    }
    if let Some(d) = about.description {
        put("<meta name=\"description\" content=\"", d);
        put("<meta property=\"og:description\" content=\"", d);
    }
    if let Some(a) = about.address {
        let a = full(cx, a);
        put("<link rel=\"canonical\" href=\"", a);
        put("<meta property=\"og:url\" content=\"", a);
    }
    if let Some(i) = about.image {
        put("<meta property=\"og:image\" content=\"", full(cx, i));
        put("<meta name=\"twitter:card\" content=\"", "summary_large_image");
    }
    if about.description.is_some() || about.image.is_some() {
        put("<meta property=\"og:title\" content=\"", title);
        put("<meta property=\"og:type\" content=\"", "website");
    }
    if let Some(f) = about.feed {
        put("<link rel=\"alternate\" type=\"application/rss+xml\" href=\"", f.0);
    }
}

// ---- addresses --------------------------------------------------------------

/// Where people reach this site, like `https://example.com`. Set when the
/// server starts, never taken from a request, which can say anything.
pub(crate) static SITE: OnceLock<String> = OnceLock::new();

/// An address that the compiler has put together.
pub fn address(path: &str) -> Url<'_> {
    Url(path)
}
/// The whole address, for places outside of this site.
pub fn full<'a>(cx: &Ctx<'a>, u: Url<'a>) -> &'a str {
    if !u.0.starts_with('/') {
        return u.0;
    }
    let mut o = cx.buf();
    o.push_str(SITE.get().map_or("http://localhost:8080", |s| s));
    o.push_str(u.0);
    crate::done(o)
}
/// Reads the setting for it: a scheme and a host, and nothing after that.
pub(crate) fn site(given: &str) -> Option<String> {
    let s = given.trim().trim_end_matches('/');
    let host = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))?;
    let ok = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b));
    ok.then(|| s.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites() {
        for (given, want) in [("https://example.com", "https://example.com"), (" http://localhost:8080/ ", "http://localhost:8080"), ("https://[::1]:9", "https://[::1]:9")] {
            assert_eq!(site(given).as_deref(), Some(want), "{given}");
        }
        for given in ["", "example.com", "https://", "https://a.b/c", "https://a b", "https://a?b", "ftp://a.b", "https://u:p@a.b", "https://a.b\r\nx: y", "javascript://a"] {
            assert_eq!(site(given), None, "{given}");
        }
    }

    #[test]
    fn statuses() {
        let r = with_status(201, plain_text("made"));
        assert_eq!((r.status, r.kind, r.text), (201, Kind::Text, "made"));
        assert_eq!(with_status(429, error(400, "Too many.")).status, 429);
        assert_eq!(with_status(200, error(400, "No.")).status, 400);
        assert_eq!(with_status(404, redirect("/a")).status, 303);
        assert_eq!(with_status(404, Reply { status: 206, kind: Kind::File(0), text: "" }).status, 206);
    }
}
