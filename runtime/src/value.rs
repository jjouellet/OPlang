//! Values: text, HTML, URLs, secrets, choices, and what can be done with lists.
use crate::{Buf, Ctx, Date, Language, List, Time, TimeOfDay, Zone};
use std::cmp::Ordering;
use std::fmt::Write;
use std::ops::Add;

/// Markup built by the compiler. There is no function from text to `Html`.
#[derive(Clone, Copy)]
pub struct Html<'a>(pub &'a str);

/// A link target that passed `parse_url`.
#[derive(Clone, Copy)]
pub struct Url<'a>(pub(crate) &'a str);

/// Raw password input. Deliberately has no Debug, Display, Put or ToJson.
#[derive(Clone, Copy)]
pub struct Secret<'a>(pub(crate) &'a str);

/// A password hash. Can only go to and from the database.
#[derive(Clone, Copy)]
pub struct Password<'a>(pub(crate) &'a str);

/// An `enum` of the program. Outside of it, a choice is its name.
pub trait Choice: Copy {
    fn name(self) -> &'static str;
    fn parse(s: &str) -> Option<Self>;
}

// ---- output -----------------------------------------------------------------

pub fn esc(o: &mut Buf, s: &str) {
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        let r = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        o.push_str(&s[from..i]);
        o.push_str(r);
        from = i + 1;
    }
    o.push_str(&s[from..]);
}
/// The same for XML, which cannot hold most control characters at all.
pub fn esc_xml(o: &mut Buf, s: &str) {
    s.split(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')).for_each(|p| esc(o, p));
}

pub(crate) fn percent(o: &mut Buf, s: &str) {
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            let _ = write!(o, "%{b:02X}");
        }
    }
}

/// Writes a value as plain text, as escaped HTML, or as one URL component.
pub trait Put {
    fn text(&self, o: &mut Buf);
    fn html(&self, o: &mut Buf) {
        self.text(o)
    }
    fn xml(&self, o: &mut Buf) {
        self.text(o)
    }
    fn url(&self, o: &mut Buf) {
        self.text(o)
    }
}
impl Put for &str {
    fn text(&self, o: &mut Buf) {
        o.push_str(self)
    }
    fn html(&self, o: &mut Buf) {
        esc(o, self)
    }
    fn xml(&self, o: &mut Buf) {
        esc_xml(o, self)
    }
    fn url(&self, o: &mut Buf) {
        percent(o, self)
    }
}
impl Put for i64 {
    fn text(&self, o: &mut Buf) {
        o.push_str(itoa::Buffer::new().format(*self))
    }
}
impl Put for f64 {
    fn text(&self, o: &mut Buf) {
        let _ = write!(o, "{self}");
    }
}
impl<T: Choice> Put for T {
    fn text(&self, o: &mut Buf) {
        o.push_str(self.name())
    }
}
/// An address written into an attribute. Not usable as page text.
pub fn put_url(o: &mut Buf, u: Url) {
    esc(o, u.0)
}

/// The values of one parameter in an address: `a&tag=b` after `tag=`.
pub fn put_all<T: Put>(o: &mut Buf, l: &[T], next: &str) {
    for (i, v) in l.iter().enumerate() {
        if i > 0 {
            o.push_str(next);
        }
        v.url(o);
    }
}
/// The list without any `x`.
pub fn without<'a, T: Copy + PartialEq>(cx: &Ctx<'a>, l: &[T], x: T) -> &'a [T] {
    let mut out = cx.list();
    out.extend(l.iter().copied().filter(|i| *i != x));
    out.into_bump_slice()
}
/// The parts of a path, with a `/` between them.
pub fn put_path(o: &mut Buf, parts: &[&str]) {
    put_all(o, parts, "/")
}
/// Checks the path that starts at `at`, now that its values are filled in. An
/// empty part can make `//x`, which browsers take for another site, and with
/// `..` they go to another page than the program names. Those cannot be written
/// in any other way, so they become `%00`, where nothing is.
pub fn end_path(o: &mut Buf, at: usize, here: bool) {
    let astray = |p: &str| p == "." || p == ".." || (here && p.is_empty());
    if o[at..].split('/').skip(1).any(astray) {
        let parts: Vec<_> = o[at..].split('/').enumerate().map(|(i, p)| if i > 0 && astray(p) { "%00" } else { p }).collect();
        let path = parts.join("/");
        o.truncate(at);
        o.push_str(&path);
    }
}

// ---- text helpers -----------------------------------------------------------

pub fn parse_url(s: &str) -> Option<Url<'_>> {
    let s = s.trim();
    if s.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let local = s.starts_with('/') && !s.starts_with("//");
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    let web = lower.starts_with("https://") || lower.starts_with("http://");
    (local || web).then_some(Url(s))
}

pub fn lower<'a>(cx: &Ctx<'a>, s: &str) -> &'a str {
    let mut o = cx.buf();
    s.chars().flat_map(char::to_lowercase).for_each(|c| o.push(c));
    o.into_bump_str()
}
pub fn upper<'a>(cx: &Ctx<'a>, s: &str) -> &'a str {
    let mut o = cx.buf();
    s.chars().flat_map(char::to_uppercase).for_each(|c| o.push(c));
    o.into_bump_str()
}
pub fn replace<'a>(cx: &Ctx<'a>, s: &str, from: &str, to: &str) -> &'a str {
    if from.is_empty() {
        return cx.arena.alloc_str(s);
    }
    let mut o = cx.buf();
    let mut last = 0;
    for (i, m) in s.match_indices(from) {
        o.push_str(&s[last..i]);
        o.push_str(to);
        last = i + m.len();
    }
    o.push_str(&s[last..]);
    o.into_bump_str()
}
/// First `n` characters.
pub fn first_chars(s: &str, n: i64) -> &str {
    match s.char_indices().nth(n.max(0) as usize) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}
pub fn split<'a>(cx: &Ctx<'a>, s: &'a str, by: &str) -> &'a [&'a str] {
    let mut l = cx.list();
    if by.is_empty() {
        l.push(s);
    } else {
        s.split(by).for_each(|p| l.push(p));
    }
    l.into_bump_slice()
}
pub fn join<'a>(cx: &Ctx<'a>, l: &[&str], by: &str) -> &'a str {
    let mut o = cx.buf();
    for (i, s) in l.iter().enumerate() {
        if i > 0 {
            o.push_str(by);
        }
        o.push_str(s);
    }
    o.into_bump_str()
}
pub fn get<T: Copy>(l: &[T], i: i64) -> Option<T> {
    l.get(usize::try_from(i).ok()?).copied()
}
pub fn take<T>(l: &[T], n: i64) -> &[T] {
    &l[..l.len().min(n.max(0) as usize)]
}

/// Whether at least one of these values is in the list. Counts as a loop,
/// because both can be long.
pub fn has_any<T: PartialEq>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
    of.iter().any(|v| {
        cx.tick();
        l.contains(v)
    })
}
pub fn has_all<T: PartialEq>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
    of.iter().all(|v| {
        cx.tick();
        l.contains(v)
    })
}
pub fn concat<'a, T: Copy>(cx: &Ctx<'a>, a: &[T], b: &[T]) -> &'a [T] {
    let mut l = List::with_capacity_in(a.len() + b.len(), cx.arena);
    l.extend_from_slice_copy(a);
    l.extend_from_slice_copy(b);
    l.into_bump_slice()
}

/// How values sort. Like in the database, `none` comes last.
pub trait Order {
    fn order(&self, other: &Self) -> Ordering;
}
macro_rules! ord {
    ($($t:ty),*) => { $(impl Order for $t { fn order(&self, o: &Self) -> Ordering { self.cmp(o) } })* };
}
ord!(i64, bool, &str, Time, Date, TimeOfDay, Zone, Language);
impl<T: Choice> Order for T {
    fn order(&self, o: &Self) -> Ordering {
        self.name().cmp(o.name())
    }
}
impl Order for f64 {
    fn order(&self, o: &Self) -> Ordering {
        self.total_cmp(o)
    }
}
impl<T: Order> Order for Option<T> {
    fn order(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Some(a), Some(b)) => a.order(b),
            _ => self.is_none().cmp(&o.is_none()),
        }
    }
}
/// Sorts by the keys and keeps the values. Equal keys keep their order.
pub fn ordered<'a, K, T: Copy>(cx: &Ctx<'a>, mut l: List<'a, (K, T)>, by: impl Fn(&K, &K) -> Ordering) -> &'a [T] {
    l.sort_by(|a, b| by(&a.0, &b.0));
    let mut out = List::with_capacity_in(l.len(), cx.arena);
    out.extend(l.iter().map(|x| x.1));
    out.into_bump_slice()
}
pub fn sum<T: Add<Output = T> + Copy + Default>(l: &[T]) -> T {
    l.iter().fold(T::default(), |a, b| a + *b)
}
pub fn lowest<T: Order + Copy>(l: &[T]) -> Option<T> {
    l.iter().copied().min_by(|a, b| a.order(b))
}
pub fn highest<T: Order + Copy>(l: &[T]) -> Option<T> {
    l.iter().copied().max_by(|a, b| a.order(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bump;

    #[test]
    fn values_do_not_change_where_an_address_leads() {
        let b = Bump::new();
        let end = |path: &str, here: bool| {
            let before = "<a href=\"//x/../\"><a href=\"";
            let mut o = Buf::from_str_in(before, &b);
            o.push_str(path);
            end_path(&mut o, before.len(), here);
            o.strip_prefix(before).map(String::from).unwrap()
        };
        for (path, to) in [("//evil.example/a", "/%00/evil.example/a"), ("/", "/%00"), ("/a/", "/a/%00"), ("///", "/%00/%00/%00"), ("/../b", "/%00/b"), ("/a/./..", "/a/%00/%00")] {
            assert_eq!(end(path, true), to);
        }
        for fine in ["/a/b", "/.../..a/b../.c", "/%252E/%2F."] {
            assert_eq!(end(fine, true), fine);
        }
        assert_eq!(end("https://a.example//b/../", false), "https://a.example//b/%00/");
    }
}
