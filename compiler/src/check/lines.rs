//! Which line of the .opl files each line of the Rust comes from, so that the log of a server
//! can say where a program stopped.
use std::fmt::Write;

/// Stands before the Rust that is made from what is at this place, until all of it is there.
pub(super) fn from(at: usize) -> String {
    format!("\u{4}{at}\u{5}")
}
/// Takes those out again. What comes after one begins a line of its own. Also gives the value
/// of `rt::Made`.
pub(super) fn taken(rust: &str, place: &dyn Fn(usize) -> String) -> (String, String) {
    let (mut out, mut line) = (String::with_capacity(rust.len()), 1);
    let (mut files, mut lines): (Vec<String>, Vec<[usize; 3]>) = (vec![], vec![]);
    let mut add = |at: [usize; 3]| {
        // Of two in one line, the last one is the nearest.
        if lines.last().is_some_and(|l| l[0] == at[0]) {
            lines.pop();
        }
        if lines.last().is_none_or(|l| l[1..] != at[1..]) {
            lines.push(at);
        }
    };
    for (i, part) in rust.split('\u{4}').enumerate() {
        let mut code = part;
        if let Some((at, after)) = part.split_once('\u{5}').filter(|_| i > 0) {
            if !out.ends_with('\n') {
                out.push('\n');
                line += 1;
            }
            let said = place(at.parse().unwrap_or(0));
            if let Some((file, n)) = said.rsplit_once(':') {
                let of = files.iter().position(|f| f == file).unwrap_or_else(|| {
                    files.push(file.into());
                    files.len() - 1
                });
                add([line, of, n.parse().unwrap_or(0)]);
            }
            code = after;
        }
        for l in code.split_inclusive('\n') {
            // The next function, or what belongs to none, is from somewhere else.
            if out.ends_with('\n') && ["async fn ", "fn ", "pub ", "impl", "static ", "const ", "struct ", "#["].iter().any(|b| l.starts_with(b)) {
                add([line, 0, 0]);
            }
            out.push_str(l);
            line += usize::from(l.ends_with('\n'));
        }
    }
    let mut made = format!("rt::Made {{ files: &{files:?}, lines: &[");
    lines.iter().for_each(|l| _ = write!(made, "{l:?}, "));
    (out, made + "] }")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_lines() {
        let place = |at: usize| format!("{}.opl:{}", if at < 100 { "a" } else { "b" }, at % 100);
        let rust = format!("use rt::*;\nfn f() {{\n{}let a = 1;\nlet x = {}{}a;\n}}\nfn g() {{ {}b }}\n", from(3), from(4), from(5), from(107));
        let (out, made) = taken(&rust, &place);
        assert_eq!(out, "use rt::*;\nfn f() {\nlet a = 1;\nlet x = \na;\n}\nfn g() { \nb }\n");
        assert_eq!(made, "rt::Made { files: &[\"a.opl\", \"b.opl\"], lines: &[[2, 0, 0], [3, 0, 3], [5, 0, 5], [7, 0, 0], [8, 1, 7], ] }");
    }
}
