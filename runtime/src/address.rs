//! Mail addresses with letters outside of English after the `@`, like
//! `info@bücher.example`. Mail servers know that place under another name,
//! `xn--bcher-kva.example`, and some browsers already send that. So this is how an
//! address is kept: one person has one account, however they type it.
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Most letters between two dots, in the name that mail servers know.
const LONGEST: usize = 63;

/// `s` is an address in small letters. `None` if no such place can exist.
pub(crate) fn known(s: &str) -> Option<String> {
    let (who, place) = s.split_once('@').filter(|_| s.len() <= 1000)?;
    // The same letter can be written in more than one way, and there are wide
    // ones, also of the dot.
    let place: String = place.nfkc().flat_map(char::to_lowercase).nfkc().map(|c| if c == '\u{3002}' { '.' } else { c }).collect();
    let parts: Option<Vec<String>> = place.split('.').map(|p| if p.is_ascii() { Some(p.into()) } else { part(p) }).collect();
    Some(format!("{who}@{}", parts?.join(".")))
}
fn part(p: &str) -> Option<String> {
    // Marks belong to the letter before them. Some of them cannot be seen.
    let unseen = |c: char| matches!(c, '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
    let fits = |c: char| c.is_alphanumeric() && !unseen(c) || c == '-' || is_combining_mark(c) && !unseen(c);
    if p.chars().count() > LONGEST || !p.chars().all(fits) || p.starts_with(is_combining_mark) || p.starts_with("xn--") {
        return None;
    }
    punycode(p).map(|p| format!("xn--{p}")).filter(|p| p.len() <= LONGEST)
}

/// The English letters, and after the last `-` which others go where. RFC 3492
/// says how, and what the numbers mean.
fn punycode(s: &str) -> Option<String> {
    let all: Vec<u32> = s.chars().map(u32::from).collect();
    let mut out: String = s.chars().filter(char::is_ascii).collect();
    let plain = out.len() as u32;
    if plain > 0 {
        out.push('-');
    }
    let digit = |n: u32| char::from(if n < 26 { b'a' + n as u8 } else { b'0' + (n - 26) as u8 });
    let (mut n, mut delta, mut bias, mut done) = (128u32, 0u32, 72u32, plain);
    while (done as usize) < all.len() {
        let next = *all.iter().filter(|c| **c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(done + 1)?)?;
        n = next;
        for c in &all {
            if *c < n {
                delta = delta.checked_add(1)?;
            }
            if *c != n {
                continue;
            }
            let (mut q, mut k) = (delta, 36u32);
            loop {
                let t = k.saturating_sub(bias).clamp(1, 26);
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (36 - t)));
                q = (q - t) / (36 - t);
                k += 36;
            }
            out.push(digit(q));
            delta /= if done == plain { 700 } else { 2 };
            delta += delta / (done + 1);
            k = 0;
            while delta > 455 {
                delta /= 35;
                k += 36;
            }
            bias = k + 36 * delta / (delta + 38);
            delta = 0;
            done += 1;
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of the standards, and of others who write such names.
    #[test]
    fn names_of_places() {
        for (typed, want) in [
            ("a@b\u{fc}cher.example", "a@xn--bcher-kva.example"),
            // The same with a letter and a mark, in capitals, and in wide letters.
            ("a@bu\u{308}cher.example", "a@xn--bcher-kva.example"),
            ("a@B\u{dc}CHER.example", "a@xn--bcher-kva.example"),
            ("a@\u{ff42}\u{fc}\u{ff43}\u{ff48}\u{ff45}\u{ff52}\u{ff0e}example", "a@xn--bcher-kva.example"),
            ("a@m\u{fc}nchen.de", "a@xn--mnchen-3ya.de"),
            ("a@fa\u{df}.de", "a@xn--fa-hia.de"),
            ("a@\u{4f8b}\u{3048}\u{3002}\u{30c6}\u{30b9}\u{30c8}", "a@xn--r8jz45g.xn--zckzah"),
            ("a@\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.\u{440}\u{444}", "a@xn--e1afmkfd.xn--p1ai"),
            ("a@\u{645}\u{62b}\u{627}\u{644}.\u{625}\u{62e}\u{62a}\u{628}\u{627}\u{631}", "a@xn--mgbh0fb.xn--kgbechtv"),
            ("a@\u{909}\u{926}\u{93e}\u{939}\u{930}\u{923}.\u{92a}\u{930}\u{940}\u{915}\u{94d}\u{937}\u{93e}", "a@xn--p1b6ci4b4b3a.xn--11b5bs3a9aj6g"),
            ("a@mail.\u{e9}t\u{e9}.example", "a@mail.xn--t-9fab.example"),
            // An English letter that only looks like one.
            ("a@ex\u{430}mple.com", "a@xn--exmple-4nf.com"),
        ] {
            assert_eq!(known(typed).as_deref(), Some(want), "{typed}");
        }
        // From RFC 3492.
        for (s, want) in [
            ("\u{4ed6}\u{4eec}\u{4e3a}\u{4ec0}\u{4e48}\u{4e0d}\u{8bf4}\u{4e2d}\u{6587}", "ihqwcrb4cv8a8dqg056pqjye"),
            ("t\u{1ea1}isaoh\u{1ecd}kh\u{f4}ngth\u{1ec3}ch\u{1ec9}n\u{f3}iti\u{1ebf}ngvi\u{1ec7}t", "tisaohkhngthchnitingvit-kjcr8268qyxafd2f1b9g"),
            ("3\u{5e74}b\u{7d44}\u{91d1}\u{516b}\u{5148}\u{751f}", "3b-ww4c5e180e575a65lsy2b"),
        ] {
            assert_eq!(punycode(s).as_deref(), Some(want));
        }
    }
    #[test]
    fn places_that_cannot_exist() {
        let long = format!("a@{}.example", "\u{e9}".repeat(64));
        for bad in ["a", "a@\u{e9} b.example", "a@\u{e9}/b.example", "a@\u{2615}.example", "a@\u{308}a.example", "a@b\u{200d}\u{fc}.example", "a@ex\u{34f}ample.com", "a@\u{e9}\u{fe0f}.example", "a@xn--b\u{fc}cher.example", &long, &format!("a@{}", "\u{e9}.".repeat(100_000))] {
            assert_eq!(known(bad), None, "{:?}", &bad[..bad.len().min(20)]);
        }
    }
}
