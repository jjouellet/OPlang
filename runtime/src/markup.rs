//! Text with a little markup, as people write it in an editor, becomes a page. Only what
//! is in here can come out: no element, attribute or address of whoever wrote it.
use crate::{esc, Buf, Ctx, Html};

pub fn markup<'a>(cx: &Ctx<'a>, text: &str) -> Html<'a> {
    let mut o = Buf::with_capacity_in(text.len() + text.len() / 4 + 32, cx.arena);
    let mut lines = text.lines().map(str::trim_end).peekable();
    while let Some(line) = lines.next() {
        if line.is_empty() {
            continue;
        }
        if line.starts_with("```") {
            o.push_str("<pre><code>");
            for l in lines.by_ref().take_while(|l| !l.starts_with("```")) {
                esc(&mut o, l);
                o.push('\n');
            }
            o.push_str("</code></pre>");
        } else if let Some((level, rest)) = [("### ", "h4"), ("## ", "h3"), ("# ", "h2")].into_iter().find_map(|(sign, to)| Some((to, line.strip_prefix(sign)?))) {
            wrap(&mut o, level, |o| words(o, rest, 0));
        } else if let Some(kind) = item(line).map(|i| i.0) {
            let mut next = Some(line);
            wrap(&mut o, kind, |o| {
                while let Some((_, rest)) = next.and_then(item).filter(|i| i.0 == kind) {
                    wrap(o, "li", |o| words(o, rest, 0));
                    next = lines.next_if(|l| item(l).is_some_and(|i| i.0 == kind));
                }
            });
        } else if line.starts_with("> ") {
            let mut next = Some(line);
            wrap(&mut o, "blockquote", |o| {
                let mut first = true;
                while let Some(rest) = next.and_then(|l| l.strip_prefix("> ")) {
                    if !std::mem::take(&mut first) {
                        o.push_str("<br>");
                    }
                    words(o, rest, 0);
                    next = lines.next_if(|l| l.starts_with("> "));
                }
            });
        } else {
            wrap(&mut o, "p", |o| {
                words(o, line, 0);
                while let Some(l) = lines.next_if(|l| !l.is_empty() && !begins(l)) {
                    o.push_str("<br>");
                    words(o, l, 0);
                }
            });
        }
    }
    Html(o.into_bump_str())
}
fn wrap(o: &mut Buf, name: &str, inner: impl FnOnce(&mut Buf)) {
    o.push('<');
    o.push_str(name);
    o.push('>');
    inner(o);
    o.push_str("</");
    o.push_str(name);
    o.push('>');
}
/// Which list a line belongs to, and what it says there.
fn item(l: &str) -> Option<(&'static str, &str)> {
    if let Some(rest) = l.strip_prefix("- ") {
        return Some(("ul", rest));
    }
    let (n, rest) = l.split_once(". ")?;
    ((1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())).then_some(("ol", rest))
}
fn begins(l: &str) -> bool {
    item(l).is_some() || ["# ", "## ", "### ", "> ", "```"].iter().any(|s| l.starts_with(s))
}

/// Where `sign` is, if no `\` stands in front of it.
fn closing(t: &str, sign: &str) -> Option<usize> {
    let mut skip = false;
    t.char_indices().find(|&(i, c)| {
        let here = !skip && t[i..].starts_with(sign);
        skip = !skip && c == '\\';
        here
    }).map(|f| f.0)
}
/// `**strong**`, `*other*`, `` `code` `` and `[a link](https://example.com)`.
fn words(o: &mut Buf, mut t: &str, deep: usize) {
    // Once nothing closes one of them, nothing further on does. So a line full of them
    // is not looked through again and again.
    let mut open = [true; 4];
    // How much text there is after two places that are looked for only once: the `](` of
    // what turned out to be no link, and the first thing after one that ends an address.
    let (mut refused, mut stop) = (None, None);
    while let Some(at) = t.find(['\\', '*', '`', '[']) {
        esc(o, &t[..at]);
        t = &t[at..];
        let sign = ["**", "*", "`", "["].iter().position(|s| t.starts_with(s));
        if let Some(rest) = t.strip_prefix('\\') {
            let n = rest.chars().next().filter(char::is_ascii_punctuation).map_or(0, char::len_utf8);
            esc(o, if n == 0 { "\\" } else { &rest[..n] });
            t = &rest[n..];
            continue;
        }
        let no_link = |k: usize| k == 3 && refused.is_some_and(|r| r < t.len());
        let Some(kind) = sign.filter(|k| open[*k] && deep < 3 && !no_link(*k)) else {
            esc(o, &t[..1]);
            t = &t[1..];
            continue;
        };
        let (from, end) = [(2, "**"), (1, "*"), (1, "`"), (1, "](")][kind];
        let Some(n) = closing(&t[from..], end) else {
            open[kind] = false;
            continue;
        };
        let (inner, rest) = (&t[from..from + n], &t[from + n + end.len()..]);
        match kind {
            _ if inner.is_empty() => {
                esc(o, &t[..from]);
                t = &t[from..];
                continue;
            }
            0 => wrap(o, "strong", |o| words(o, inner, deep + 1)),
            1 => wrap(o, "em", |o| words(o, inner, deep + 1)),
            2 => wrap(o, "code", |o| esc(o, inner)),
            _ => {
                let left = stop.filter(|s| *s <= rest.len()).unwrap_or_else(|| rest.find(|c| c == ')' || odd(c)).map_or(0, |n| rest.len() - n));
                stop = Some(left);
                let (address, after) = rest.split_at(rest.len() - left);
                let Some(after) = after.strip_prefix(')').filter(|_| leads(address)) else {
                    refused = Some(rest.len());
                    esc(o, "[");
                    t = &t[1..];
                    continue;
                };
                o.push_str("<a rel=\"nofollow ugc\" href=\"");
                esc(o, address);
                o.push_str("\">");
                // A link in a link is not possible.
                esc(o, inner);
                o.push_str("</a>");
                t = after;
                continue;
            }
        }
        t = rest;
    }
    esc(o, t);
}
/// Whether a link may lead there: to another site, a mail address, or a page of this one.
fn leads(a: &str) -> bool {
    let own = a.starts_with('/') && !a[1..].starts_with(['/', '\\']);
    let web = ["https://", "http://", "mailto:"].iter().any(|s| a.len() > s.len() && a.starts_with(s));
    (own || web) && !a.contains(odd)
}
/// What no address has in it.
fn odd(c: char) -> bool {
    c.is_whitespace() || c.is_control() || "\"<>\\".contains(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(text: &str) -> String {
        crate::testing(|cx| markup(cx, text).0.to_string())
    }
    #[test]
    fn what_comes_out() {
        for (text, want) in [
            ("a\nb\n\nc", "<p>a<br>b</p><p>c</p>"),
            ("# One\n### Three\ntext", "<h2>One</h2><h4>Three</h4><p>text</p>"),
            ("- a\n- **b**\n1. c", "<ul><li>a</li><li><strong>b</strong></li></ul><ol><li>c</li></ol>"),
            ("> a\n> b\nc", "<blockquote>a<br>b</blockquote><p>c</p>"),
            ("```\n<b>*x*\n```\ny", "<pre><code>&lt;b&gt;*x*\n</code></pre><p>y</p>"),
            ("**a *b* c** `d*`", "<p><strong>a <em>b</em> c</strong> <code>d*</code></p>"),
            (r"\*a\* 2 * 3 \x", r"<p>*a* 2 * 3 \x</p>"),
            ("[a](https://b.c/?d=1&e) [f](/g)", "<p><a rel=\"nofollow ugc\" href=\"https://b.c/?d=1&amp;e\">a</a> <a rel=\"nofollow ugc\" href=\"/g\">f</a></p>"),
            ("[a [b](x y) [c](/d)", "<p>[a [b](x y) <a rel=\"nofollow ugc\" href=\"/d\">c</a></p>"), ("[a](/b [c](/d)", "<p>[a](/b <a rel=\"nofollow ugc\" href=\"/d\">c</a></p>"),
            ("** ** é*", "<p><strong> </strong> é*</p>"),
            ("", ""), ("```", "<pre><code></code></pre>"), ("\\", "<p>\\</p>"),
        ] {
            assert_eq!(is(text), want, "{text}");
        }
    }
    #[test]
    fn nothing_else_gets_out() {
        for text in ["<script>x</script>", "[a](javascript:x)", "[a](//evil.example)", "[a](/\\evil.example)", "[a](https://a\"onclick=x)", "[a](data:x)", "[<img>](/a)", "**<b>**", "`<b>`", "# <i>", "[a](https://b c)", "[a]( javascript:x)"] {
            let out = is(text);
            let known = ["<p>", "</p>", "<strong>", "</strong>", "<code>", "</code>", "<h2>", "</h2>", "<a rel=\"nofollow ugc\" href=\"/a\">", "</a>"];
            let left = known.iter().fold(out.clone(), |o, k| o.replace(k, ""));
            assert!(!left.contains(['<', '>']) && !out.contains("href=\"j") && !out.contains("href=\"//"), "{text}: {out}");
        }
    }
    #[test]
    fn a_long_line_does_not_take_long() {
        // What this thread has computed, and not how long it had to wait for others: other tests and
        // whole builds run at the same time.
        let computed = || std::fs::read_to_string("/proc/thread-self/schedstat").unwrap().split(' ').next().unwrap().parse::<u64>().unwrap() / 1_000_000;
        let from = computed();
        for sign in ["*", "**", "`", "[", "[a](", "*a **b ", "\\"] {
            is(&sign.repeat(200_000 / sign.len()));
            // What closes them all stands at the very end, and is not a link.
            for end in ["](x y)", "](/a b)", " )", ")", "](/a"] {
                is(&(sign.repeat(200_000 / sign.len()) + end));
            }
        }
        for sign in ["[a](/", "[a](x", "[a](/b ", "[a](/b\\"] {
            is(&(sign.repeat(200_000 / sign.len()) + " )"));
        }
        let took = computed() - from;
        // Usually 2 seconds, and up to 12 when the processor is slow because all of it is busy. When
        // every sign looked through the rest of the line, a single line took more than this.
        assert!((1..40_000).contains(&took), "{took} ms");
    }
}
