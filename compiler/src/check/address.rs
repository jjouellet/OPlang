//! Mail addresses in the code. An `Email` is kept in one way, however it was typed.
//! A text that is written in another way is never equal to it, and nobody notices.

use super::*;

/// What to do with an address that has letters outside of English after the `@`.
/// Only the server knows how to write those.
pub(super) fn other_letters(text: &str) -> Option<&'static str> {
    let at = text.find('@').map_or(0, |n| n + 1);
    (!text[at..].is_ascii()).then_some("Mail servers know such a place by another name, which starts with `xn--`, and that is how an `Email` is kept. Make it a setting without a default, like `settings { office: Email }`: on the server, it can be written with these letters.")
}

impl Gen<'_> {
    /// Complains if this text has a letter in it that no `Email` has.
    pub(super) fn never_an_address(&mut self, t: &Ty, e: &Expr) {
        let Some(text) = literal(e).filter(|_| *bare(t) == Ty::Email) else { return };
        let small = text.to_ascii_lowercase();
        if text.is_ascii() && small == text {
            return;
        }
        let plain = small.bytes().all(|b| b.is_ascii_alphanumeric() || b"@.-_+".contains(&b));
        let help = match other_letters(text) {
            Some(help) => help.into(),
            None if text.is_ascii() => format!("It is kept in small letters: `\"{small}\"`."),
            None => "Before the `@` it only has English letters, digits and signs.".into(),
        };
        let d = self.err("OP105", "No `Email` ever has this in it.", e.s);
        d.help = Some(help);
        d.edit = plain.then(|| (e.s, format!("\"{small}\"")));
    }
    /// Complains if a part of an address fits more than it seems to. Someone at
    /// `notexample.com` also ends with `example.com`, and `example.com.other.net`
    /// has that in it. `at` is the whole condition.
    pub(super) fn fits_others(&mut self, t: &Ty, on: &Expr, part: &Expr, ends: bool, at: Span) {
        let Some(text) = literal(part).filter(|_| *bare(t) == Ty::Email) else { return };
        let Some(of) = self.src.get(on.s.0..on.s.1) else { return };
        // All that ends with `.edu` is fine.
        let (also, write) = match (text.find('@'), ends) {
            (Some(0), true) => return,
            (None, true) if text.starts_with('.') || !text.contains('.') => return,
            (None, true) => (format!("someone@not{text}"), format!("{of}.ends_with(\"@{text}\")")),
            (Some(_), true) => (format!("not{text}"), format!("{of} == \"{text}\"")),
            (Some(n), _) if !text[n..].contains('.') || text.ends_with('.') => return,
            (Some(0), _) => (format!("someone{text}.other.net"), format!("{of}.ends_with(\"{text}\")")),
            (Some(_), _) => (format!("not{text}.other.net"), format!("{of} == \"{text}\"")),
            (None, _) if !text.contains('.') || text.ends_with('.') => return,
            (None, _) => {
                let whole = if text.starts_with('.') { text.into() } else { format!("@{text}") };
                (format!("someone@a{whole}.other.net").replace("@a@", "@"), format!("{of}.ends_with(\"{whole}\")"))
            }
        };
        let d = self.err("OP105", format!("This also fits `{also}`."), part.s);
        (d.help, d.edit) = (Some(format!("Write `{write}`.")), Some((at, write)));
    }
}
