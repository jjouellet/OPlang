//! An `<svg>` in a page: a small picture that takes the colors of what is around it. It has
//! only shapes and words. Nothing in it can load something, lead somewhere, or run.

use super::*;

const SHAPES: &str = " g path circle ellipse line polyline polygon rect text tspan title desc ";
const HOW: &str = " id class lang role viewBox preserveAspectRatio width height d cx cy r rx ry x y dx dy x1 y1 x2 y2 points pathLength transform fill fill-rule fill-opacity clip-rule stroke stroke-width stroke-linecap stroke-linejoin stroke-dasharray stroke-dashoffset stroke-miterlimit stroke-opacity opacity vector-effect text-anchor dominant-baseline font-size font-weight ";

/// Whether an element only goes in an `<svg>`.
pub(super) fn is(name: &str) -> bool {
    SHAPES.contains(&format!(" {name} "))
}
/// Whether something in it could be read to people who cannot see it.
fn says(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Text(_) | Node::Ex(_) => true,
        Node::Elem { kids, .. } => says(kids),
        Node::For(_, kids) => says(kids),
        Node::If(all, no) => all.iter().any(|a| says(&a.1)) || says(no),
    })
}
/// Whether a value is written here, and so was looked at as a part of the drawing.
fn in_place(e: &Expr) -> bool {
    match &e.k {
        E::Html(_) => true,
        E::If(all, no) => all.iter().all(|a| in_place(&a.1)) && in_place(no),
        E::Match(_, arms) => arms.iter().all(|a| in_place(&a.2)),
        _ => false,
    }
}

impl<'p> Gen<'p> {
    pub(super) fn shape(&mut self, name: &str, s: Span) {
        if is(name) {
            return;
        }
        let known: Vec<String> = SHAPES.split_whitespace().map(Into::into).collect();
        // No edit, because the name can be there a second time, where it ends.
        self.err("OP501", format!("<{name}> cannot be in an <svg> here."), s).help = Some(match closest(name, &known) {
            Some(n) if !ELEMENTS.contains(&format!(" {name} ")) => format!("Did you mean `{n}`?"),
            _ => format!("It can have {}. For more than that, put the picture in `public/`, and show it with `<img src=\"/logo.svg\" alt=\"Our logo\"/>`.", known.join(", ")),
        });
    }
    /// An attribute that an element of an `<svg>` does not have here.
    pub(super) fn not_drawn(&mut self, n: &str, s: Span) {
        let known: Vec<String> = HOW.split_whitespace().map(Into::into).collect();
        // `strokeWidth`, as other languages write it, and `viewbox`.
        let dashed: String = n.chars().flat_map(|c| c.is_ascii_uppercase().then_some('-').into_iter().chain([c.to_ascii_lowercase()])).collect();
        let same = known.iter().find(|k| **k == dashed || k.eq_ignore_ascii_case(n)).cloned();
        let help = match n {
            _ if n.starts_with("xml") => "Leave it out. In a page, an `<svg>` needs no such thing.",
            _ if n.starts_with("on") => "Pages have no scripts of their own. Put the `<svg>` in a `<button>` or an `<a>`.",
            "style" => "Use `class` and a `style` block, or attributes like `fill=\"currentColor\"`.",
            "title" => "Put `<title>Search</title>` in it, or write `aria-label=\"Search\"`.",
            "hidden" => "Use an `if`, or a `class`.",
            "href" => "Put the `<svg>` in an `<a>`.",
            _ => "Set it in a `style` block, with a `class`.",
        };
        let close = same.or_else(|| closest(n, &known).filter(|_| help.starts_with("Set")));
        let d = self.err("OP502", format!("The attribute `{n}` is not allowed in an <svg>."), s);
        d.help = Some(close.as_ref().map_or(help.into(), |n| format!("Did you mean `{n}`?")));
        d.edit = close.map(|n| (s, n));
    }
    pub(super) fn draws(n: &str) -> bool {
        HOW.contains(&format!(" {n} "))
    }
    /// The color of a shape. An address in it would load something from there.
    pub(super) fn paint(&mut self, n: &str, v: &'p Attr, s: Span, o: &str, c: &mut String, lit: &mut String) {
        let written = match v {
            Attr::Flag => Some(""),
            Attr::Str(all) => match &all[..] {
                [] => Some(""),
                [Part::Lit(l)] => Some(l.as_str()),
                _ => None,
            },
            Attr::Ex(e) => literal(e),
        };
        if let Some(color) = written {
            if color.trim().is_empty() || !parse::paint(color) {
                self.err("OP504", format!("`{n}` is a color here, like `currentColor`, `#2563eb` or `none`."), s).help =
                    Some("`currentColor` is the color of the text around it. For a pattern or a gradient, put the picture in `public/`, and show it with an `<img>`.".into());
            }
            _ = write!(lit, " {n}=\"{}\"", escape(color));
            return;
        }
        let color = match v {
            Attr::Str(all) => self.text(all),
            Attr::Ex(e) => self.want(e, &Ty::Text),
            Attr::Flag => return,
        };
        _ = write!(lit, " {n}=\"");
        flush(o, c, lit);
        _ = writeln!(c, "{{ let t = {color}; rt::put_paint(&mut {o}, t); }}");
        lit.push('"');
    }
    /// What a page reads to people who cannot see an `<svg>`: its name, the words in it, or
    /// nothing at all.
    pub(super) fn heard(attrs: &[(String, Span, Attr)], kids: &[Node]) -> &'static str {
        let has = |n: &str| attrs.iter().any(|a| a.0 == n);
        let named = has("aria-label") || has("aria-labelledby") || kids.iter().any(|k| matches!(k, Node::Elem { name, .. } if name == "title"));
        match (named, has("role") || has("aria-hidden")) {
            (_, true) => "",
            (true, _) => " role=\"img\"",
            _ if says(kids) => "",
            _ => " aria-hidden=\"true\"",
        }
    }
    /// A value in an `<svg>` that is a part of a page, and does not belong there.
    pub(super) fn not_in_a_drawing(&mut self, e: &Expr) {
        if !in_place(e) {
            self.err("OP501", "A part of a page cannot be in an <svg>.", e.s).help =
                Some("Write the shapes here. A function can give a whole one: `fn cross() -> Html { return <svg viewBox=\"0 0 24 24\"><path d=\"M6 6 18 18\"/></svg> }`.".into());
        }
    }
}
