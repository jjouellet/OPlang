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
        } else if let Some(kind) = item(line).map(|i| i.0).or_else(|| list(line).filter(|k| lines.peek().is_some_and(|l| item(l).is_some_and(|i| i.0 == *k)))) {
            let mut next = Some(line);
            wrap(&mut o, kind, |o| {
                while let Some(l) = next {
                    wrap(o, "li", |o| words(o, item(l).map_or("", |i| i.1), 0));
                    next = lines.next_if(|l| item(l).map(|i| i.0).or_else(|| list(l)) == Some(kind));
                }
            });
        } else if line.starts_with("> ") || line == ">" && lines.peek().is_some_and(|l| l.starts_with("> ")) {
            let mut next = Some(line);
            wrap(&mut o, "blockquote", |o| {
                let mut first = true;
                while let Some(rest) = next.and_then(quoted) {
                    if !std::mem::take(&mut first) {
                        o.push_str("<br>");
                    }
                    words(o, rest, 0);
                    next = lines.next_if(|l| quoted(l).is_some());
                }
            });
        } else if let Some(n) = lines.peek().and_then(|next| columns(line, next)) {
            lines.next();
            wrap(&mut o, "table", |o| {
                wrap(o, "thead", |o| cells(o, "th", line, n));
                if lines.peek().is_some_and(|l| l.starts_with('|')) {
                    wrap(o, "tbody", |o| while let Some(l) = lines.next_if(|l| l.starts_with('|')) {
                        cells(o, "td", l, n);
                    });
                }
            });
        } else {
            wrap(&mut o, "p", |o| {
                words(o, line, 0);
                while let Some(l) = lines.peek().copied().filter(|l| !l.is_empty() && !begins(l)) {
                    let mut after = lines.clone();
                    after.next();
                    if after.next().is_some_and(|next| columns(l, next).is_some()) {
                        break;
                    }
                    lines.next();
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
    let (sign, rest) = l.split_once(' ')?;
    Some((list(sign)?, rest))
}
/// Which list begins with this sign. A line that is only the sign is an item without text when it
/// stands next to other items, and a word when it stands alone.
fn list(sign: &str) -> Option<&'static str> {
    if sign == "-" {
        return Some("ul");
    }
    let n = sign.strip_suffix('.')?;
    ((1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())).then_some("ol")
}
/// What a line of a quote says. One without text is only one next to others.
fn quoted(l: &str) -> Option<&str> {
    l.strip_prefix("> ").or((l == ">").then_some(""))
}
/// How many columns a table has that begins with this line, if the next one is the `|---|---|`
/// that makes it one.
fn columns(line: &str, next: &str) -> Option<usize> {
    let rule = |c: &str| {
        let c = c.trim();
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        !c.is_empty() && c.bytes().all(|b| b == b'-')
    };
    let all = next.strip_prefix('|').filter(|_| line.starts_with('|'))?;
    let n = split(all).try_fold(0, |n, c| rule(c).then_some(n + 1))?;
    (n > 0 && split(&line[1..]).count() == n).then_some(n)
}
/// What stands between the `|` in there, except one with a `\` in front of it.
fn split(mut row: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if row.is_empty() {
            return None;
        }
        let (cell, rest) = closing(row, "|").map_or((row, ""), |at| (&row[..at], &row[at + 1..]));
        row = rest;
        Some(cell)
    })
}
/// One row. It has no more cells than the first one has, and can have less. Those are not filled
/// up: with many columns and many short rows, that would be much more than someone has written.
fn cells(o: &mut Buf, kind: &str, row: &str, n: usize) {
    wrap(o, "tr", |o| for cell in split(&row[1..]).take(n) {
        wrap(o, kind, |o| words(o, &cell.trim().replace("\\|", "|"), 0));
    });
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
/// How many `*` stand here together, up to four: a line can be full of them.
fn stars(t: &str) -> usize {
    t.bytes().take(4).take_while(|b| *b == b'*').count()
}
/// Whether a `*` in there still waits for its end.
fn begun(t: &str) -> bool {
    let mut skip = false;
    t.chars().filter(|&c| {
        let here = !skip && c == '*';
        skip = !skip && c == '\\';
        here
    }).count() % 2 == 1
}
/// Where the `*` is that ends what one `*` began. The two of a `**` in between belong together.
fn single(t: &str) -> Option<usize> {
    let (mut at, mut strong) = (0, false);
    while let Some(n) = closing(&t[at..], "*") {
        at += n;
        match stars(&t[at..]) {
            2 => strong = !strong,
            // The first two end the `**`, and more than three begin the next thing.
            3.. if strong => return Some(at + 2),
            _ => return Some(at),
        }
        at += 2;
    }
    None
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
        // `***a**b*` is a `*` with a `**` in it: what comes first after them ends the last of the three.
        let sign = sign.map(|k| if k == 0 && t.starts_with("***") && closing(&t[3..], "*").is_some_and(|n| stars(&t[3 + n..]) == 2) { 1 } else { k });
        let Some(kind) = sign.filter(|k| open[*k] && deep < 3 && !no_link(*k)) else {
            esc(o, &t[..1]);
            t = &t[1..];
            continue;
        };
        let (from, end) = [(2, "**"), (1, "*"), (1, "`"), (1, "](")][kind];
        let Some(mut n) = (if kind == 1 { single(&t[from..]) } else { closing(&t[from..], end) }) else {
            open[kind] = false;
            continue;
        };
        // `**a *b***` and `***a***`: the first of three or more ends the `*` inside.
        if kind == 0 && stars(&t[from + n..]) >= 3 && begun(&t[from..from + n]) {
            n += 1;
        }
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
            ("***a*** **b *c*** *d **e*** ***f**g* ***h*i** **j***k* *l***m**", "<p><strong><em>a</em></strong> <strong>b <em>c</em></strong> <em>d <strong>e</strong></em> <em><strong>f</strong>g</em> <strong><em>h</em>i</strong> <strong>j</strong><em>k</em> <em>l</em><strong>m</strong></p>"),
            ("*a **b** c*", "<p><em>a <strong>b</strong> c</em></p>"), (r"**a \*b***", "<p><strong>a *b</strong>*</p>"), ("**a***", "<p><strong>a</strong>*</p>"),
            ("*a **b*****c*d*** **e *f*****g** **h*****i*** *j****k*** ***l****m*", "<p><em>a <strong>b</strong></em><strong>c<em>d</em></strong> <strong>e <em>f</em></strong><strong>g</strong> <strong>h</strong><strong><em>i</em></strong> <em>j</em><strong><em>k</em></strong> <strong><em>l</em></strong><em>m</em></p>"),
            ("- a\n-\n- b\n\n-\n- c\n\n1. d\n2.\n\n-\ne\n-", "<ul><li>a</li><li></li><li>b</li></ul><ul><li></li><li>c</li></ul><ol><li>d</li><li></li></ol><p>-<br>e<br>-</p>"),
            ("> a\n>\n> b\n\n>\n> c\n>\n\n>\nd", "<blockquote>a<br><br>b</blockquote><blockquote><br>c<br></blockquote><p>&gt;<br>d</p>"),
            (r"1\. a", "<p>1. a</p>"), ("1.\n2", "<p>1.<br>2</p>"),
            ("a\n| A | *B* |\n|---|:-:|\n| 1 | `x\\|y` | 3 |\n|\n| [l](/a) |\nb", "<p>a</p><table><thead><tr><th>A</th><th><em>B</em></th></tr></thead><tbody><tr><td>1</td><td><code>x|y</code></td></tr><tr></tr><tr><td><a rel=\"nofollow ugc\" href=\"/a\">l</a></td></tr></tbody></table><p>b</p>"),
            ("|a|\n|-|", "<table><thead><tr><th>a</th></tr></thead></table>"), ("|a|b|\n|-|", "<p>|a|b|<br>|-|</p>"), ("| a |\n| b |", "<p>| a |<br>| b |</p>"), ("|\n|", "<p>|<br>|</p>"),
            (r"|a\\|b|
|-|-|", r"<table><thead><tr><th>a\</th><th>b</th></tr></thead></table>"),
            ("", ""), ("```", "<pre><code></code></pre>"), ("\\", "<p>\\</p>"),
        ] {
            assert_eq!(is(text), want, "{text}");
        }
    }
    #[test]
    fn nothing_else_gets_out() {
        for text in ["<script>x</script>", "[a](javascript:x)", "[a](//evil.example)", "[a](/\\evil.example)", "[a](https://a\"onclick=x)", "[a](data:x)", "[<img>](/a)", "**<b>**", "`<b>`", "# <i>", "[a](https://b c)", "[a]( javascript:x)", "|<b>|\n|-|\n|<i onclick=x>|"] {
            let out = is(text);
            let known = ["<p>", "</p>", "<strong>", "</strong>", "<code>", "</code>", "<h2>", "</h2>", "<a rel=\"nofollow ugc\" href=\"/a\">", "</a>", "<table>", "</table>", "<thead>", "</thead>", "<tbody>", "</tbody>", "<tr>", "</tr>", "<th>", "</th>", "<td>", "</td>"];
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
        for sign in ["*", "**", "`", "[", "[a](", "*a **b ", "\\", "***a", "***a**", "*a**", "**a*"] {
            is(&sign.repeat(200_000 / sign.len()));
            // What closes them all stands at the very end, and is not a link.
            for end in ["](x y)", "](/a b)", " )", ")", "](/a"] {
                is(&(sign.repeat(200_000 / sign.len()) + end));
            }
        }
        for sign in ["[a](/", "[a](x", "[a](/b ", "[a](/b\\"] {
            is(&(sign.repeat(200_000 / sign.len()) + " )"));
        }
        // Wide tables with short rows, and lines that could each begin one.
        for text in ["|a".repeat(50_000) + "\n" + &"|-".repeat(50_000) + &"\n|".repeat(50_000), "|a\n|-x\n".repeat(30_000), "|\\".repeat(100_000) + "\n|-"] {
            assert!(is(&text).len() < 10 * text.len());
        }
        let took = computed() - from;
        // Usually 2 seconds, and up to 12 when the processor is slow because all of it is busy. When
        // every sign looked through the rest of the line, a single line took more than this.
        assert!((1..40_000).contains(&took), "{took} ms");
    }
}
