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
    let mut from = 0;
    for (i, c) in s.char_indices() {
        if !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~')) {
            o.push_str(&s[from..i]);
            from = i + c.len_utf8();
            for b in s[i..from].bytes() {
                o.push('%');
                o.push(b"0123456789ABCDEF"[usize::from(b >> 4)] as char);
                o.push(b"0123456789ABCDEF"[usize::from(b & 15)] as char);
            }
        }
    }
    o.push_str(&s[from..]);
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
// The text of a choice is the program's own, and can still have `&`, `<` or a space in it.
impl<T: Choice> Put for T {
    fn text(&self, o: &mut Buf) {
        o.push_str(self.name())
    }
    fn html(&self, o: &mut Buf) {
        esc(o, self.name())
    }
    fn xml(&self, o: &mut Buf) {
        esc_xml(o, self.name())
    }
    fn url(&self, o: &mut Buf) {
        percent(o, self.name())
    }
}
/// The number in a path, if it is written in the one usual way: `7` and `-7`, but not
/// `+7`, `007` or `-0`. So a page has one address.
pub fn in_path(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let usual = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && (!digits.starts_with('0') || s == "0");
    s.parse().ok().filter(|_| usual)
}
/// An address written into an attribute. Not usable as page text.
pub fn put_url(o: &mut Buf, u: Url) {
    esc(o, u.0)
}

/// A color that the program got from somewhere, or nothing if it could be more than that.
pub fn put_paint(o: &mut Buf, s: &str) {
    if crate::parse::paint(s) {
        esc(o, s);
    }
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
    crate::done(o)
}
pub fn upper<'a>(cx: &Ctx<'a>, s: &str) -> &'a str {
    let mut o = cx.buf();
    s.chars().flat_map(char::to_uppercase).for_each(|c| o.push(c));
    crate::done(o)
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
    crate::done(o)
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
    crate::done(o)
}
pub fn get<T: Copy>(l: &[T], i: i64) -> Option<T> {
    l.get(usize::try_from(i).ok()?).copied()
}
pub fn take<T>(l: &[T], n: i64) -> &[T] {
    &l[..l.len().min(n.max(0) as usize)]
}

/// Whether at least one of these values is in the list. Counts as a loop,
/// because both can be long.
pub fn has_any<T: Order + PartialEq + Copy>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
    match sorted(l, of) {
        Some(l) => of.iter().any(|v| {
            cx.tick();
            l.binary_search_by(|x| x.order(v)).is_ok()
        }),
        None => holds_any(cx, l, of),
    }
}
pub fn has_all<T: Order + PartialEq + Copy>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
    match sorted(l, of) {
        Some(l) => of.iter().all(|v| {
            cx.tick();
            l.binary_search_by(|x| x.order(v)).is_ok()
        }),
        None => holds_all(cx, l, of),
    }
}
/// The list in order, if there is enough to look up in it to be worth that.
fn sorted<T: Order + Copy>(l: &[T], of: &[T]) -> Option<Vec<T>> {
    (l.len().min(of.len()) > 64).then(|| {
        let mut l = l.to_vec();
        l.sort_unstable_by(Order::order);
        l
    })
}
/// The same for values that have no order, like records.
pub fn holds_any<T: PartialEq>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
    of.iter().any(|v| {
        cx.tick();
        l.contains(v)
    })
}
pub fn holds_all<T: PartialEq>(cx: &Ctx, l: &[T], of: &[T]) -> bool {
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
        // Adding a zero makes `-0` a plain one.
        (self + 0.0).total_cmp(&(o + 0.0))
    }
}
/// `a / b` and `a % b`, for a `b` that can be zero. Then there is no answer. An
/// answer that is too large ends the request, like with all arithmetic.
pub trait Divide: Copy {
    fn over(self, by: Self) -> Option<Self>;
    fn rest(self, by: Self) -> Option<Self>;
}
impl Divide for i64 {
    #[track_caller]
    fn over(self, by: i64) -> Option<i64> {
        if by == 0 { None } else { Some(self / by) }
    }
    fn rest(self, by: i64) -> Option<i64> {
        // Nothing is left of the smallest number after dividing it by -1, though
        // the answer itself is too large.
        (by != 0).then(|| self.wrapping_rem(by))
    }
}
impl Divide for f64 {
    #[track_caller]
    fn over(self, by: f64) -> Option<f64> {
        if by == 0.0 { None } else { Some(finite(self / by)) }
    }
    fn rest(self, by: f64) -> Option<f64> {
        (by != 0.0).then(|| self % by)
    }
}
#[track_caller]
pub fn over<T: Divide>(a: T, b: T) -> Option<T> {
    a.over(b)
}
pub fn rest<T: Divide>(a: T, b: T) -> Option<T> {
    a.rest(b)
}
/// What arithmetic on Floats gave. A result that is too large to be a number
/// ends the request, like a whole number that is too large does.
#[track_caller]
pub fn finite(n: f64) -> f64 {
    if !n.is_finite() {
        panic!("attempt to calculate a Float that is too large");
    }
    n
}
/// The whole number nearest to a Float. An Int cannot hold all of them: `as`
/// would quietly give the largest one that there is.
#[track_caller]
pub fn round(n: f64) -> i64 {
    let n = n.round();
    // 2 to the power 63 is the first that is too large. Its negative still fits.
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&n) {
        panic!("attempt to round a Float that is too large for an Int");
    }
    n as i64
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
/// Whole numbers, of which only the sum has to fit: `[big, 1, -2]` is not too large on the way.
#[track_caller]
pub fn sum_whole(l: &[i64]) -> i64 {
    i64::try_from(l.iter().map(|n| i128::from(*n)).sum::<i128>()).expect("The sum is too large for an Int.")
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

    /// A Float is always a number, and a rounded one an Int that it fits in.
    #[test]
    fn floats_stay_numbers() {
        let stops = |f: fn() -> f64| std::panic::catch_unwind(f).is_err();
        assert_eq!((finite(1e308 + 7e307), finite(-f64::MAX), finite(0.0)), (1.7e308, -f64::MAX, 0.0));
        assert!(stops(|| finite(1e308 * 10.0)) && stops(|| finite(-1e308 - 1e308)) && stops(|| finite(f64::NAN)) && stops(|| finite(1.0 / 0.0)));
        assert_eq!([2.5, -2.5, 2.4, -0.4, 9007199254740993.0, 9.2e18].map(round), [3, -3, 2, 0, 9007199254740992, 9_200_000_000_000_000_000]);
        // The largest and the smallest that fit, and the first on each side that do not.
        assert_eq!((round(9_223_372_036_854_774_784.0), round(-9_223_372_036_854_775_808.0)), (9_223_372_036_854_774_784, i64::MIN));
        assert!(stops(|| round(9_223_372_036_854_775_808.0) as f64) && stops(|| round(-9_223_372_036_854_777_856.0) as f64));
        assert!(stops(|| round(9.3e18) as f64) && stops(|| round(f64::NAN) as f64) && stops(|| round(f64::INFINITY) as f64) && stops(|| round(f64::NEG_INFINITY) as f64));
    }

    /// Only a zero gives nothing. Everything else is the same as `/` and `%`.
    #[test]
    fn dividing() {
        assert_eq!((over(7, 2), over(-7, 2), over(0, 5), over(7, 0), over(0, 0)), (Some(3), Some(-3), Some(0), None, None));
        assert_eq!((rest(7, 2), rest(-7, 2), rest(7, -2), rest(7, 0), rest(i64::MIN, -1)), (Some(1), Some(-1), Some(1), None, Some(0)));
        assert_eq!((over(7.0, 2.0), over(-1.0, 0.0), over(0.0, -0.0), rest(7.5, 2.0), rest(7.5, 0.0)), (Some(3.5), None, None, Some(1.5), None));
        assert!(std::panic::catch_unwind(|| over(i64::MIN, -1)).is_err() && std::panic::catch_unwind(|| over(1e300, 1e-300)).is_err());
    }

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

    /// The text of a choice is escaped like any other text.
    #[test]
    fn a_choice_is_written_like_text() {
        #[derive(Clone, Copy)]
        struct K;
        impl Choice for K {
            fn name(self) -> &'static str {
                "R&D <b> 50%"
            }
            fn parse(_: &str) -> Option<Self> {
                None
            }
        }
        let b = Bump::new();
        let written = |put: fn(&K, &mut Buf)| {
            let mut o = Buf::new_in(&b);
            put(&K, &mut o);
            o.into_bump_str()
        };
        assert_eq!([written(Put::text), written(Put::html), written(Put::xml), written(Put::url)], ["R&D <b> 50%", "R&amp;D &lt;b&gt; 50%", "R&amp;D &lt;b&gt; 50%", "R%26D%20%3Cb%3E%2050%25"]);
    }

    #[test]
    fn a_number_in_a_path_has_one_form() {
        assert_eq!(["0", "7", "-7", "10", "9223372036854775807", "-9223372036854775808"].map(in_path), [0, 7, -7, 10, i64::MAX, i64::MIN].map(Some));
        assert_eq!(["", "-", "+7", "007", "00", "-0", "-07", "7.0", " 7", "7 ", "0x1", "１", "--7", "9223372036854775808"].map(in_path), [None; 14]);
    }

    #[test]
    fn parts_of_an_address() {
        let b = Bump::new();
        let written = |s: &str| {
            let mut o = Buf::new_in(&b);
            percent(&mut o, s);
            o.into_bump_str()
        };
        assert_eq!(written("a b/c?d=é&~x_y-z.\n%"), "a%20b%2Fc%3Fd%3D%C3%A9%26~x_y-z.%0A%25");
        // Every character, alone and next to others.
        for c in ('\0'..='\u{3000}').chain(['😀', '\u{ffff}', '\u{10ffff}']) {
            for s in [c.into(), format!("a{c}"), format!("{c}{c}é{c}b")] {
                let right: String = s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).into() } else { format!("%{b:02X}") }).collect();
                assert_eq!(written(&s), right, "{s:?}");
            }
        }
    }

    #[test]
    fn long_lists() {
        crate::testing(|cx| {
            // Whether it is sorted first or not, the answer is the same.
            for (n, m) in [(3, 70), (70, 3), (70, 70), (200, 90), (90, 200)] {
                for step in 1..40i64 {
                    let list = |n: i64, from: i64| (0..n).map(|i| (from + i * 7919) % (n * step / 9 + 2)).collect::<Vec<_>>();
                    let (a, b) = (list(n, 1), list(m, step));
                    let text = |l: &[i64]| l.iter().map(|x| format!("é{x}")).collect::<Vec<_>>();
                    let (ta, tb) = (text(&a), text(&b));
                    let (ta, tb): (Vec<&str>, Vec<&str>) = (ta.iter().map(|s| &**s).collect(), tb.iter().map(|s| &**s).collect());
                    let right = (b.iter().any(|x| a.contains(x)), b.iter().all(|x| a.contains(x)));
                    assert_eq!((has_any(cx, &a, &b), has_all(cx, &a, &b)), right, "{n} {m} {step}");
                    assert_eq!((has_any(cx, &ta, &tb), has_all(cx, &ta, &tb)), right, "{n} {m} {step}");
                }
            }
            let zeros = [-0.0f64; 100];
            assert!(has_all(cx, &[0.0; 100], &zeros) && has_any(cx, &[0.0; 100], &zeros) && has_all(cx, &zeros, &[0.0]));
        });
        // 30,000 times 30,000 would take many seconds.
        let all: Vec<String> = (0..30_000).map(|n| format!("a name {n}")).collect();
        let (all, others): (Vec<&str>, Vec<&str>) = (all.iter().map(|s| &**s).collect(), all.iter().map(|s| &s[1..]).collect());
        let start = std::time::Instant::now();
        crate::testing(|cx| assert!(has_all(cx, &all, &all) && !has_any(cx, &all, &others)));
        assert!(start.elapsed().as_secs() < 2, "took {:?}", start.elapsed());
    }
}
