//! Where a program stopped, as a line of its .opl files. Rust only knows the line of the code
//! that was made from them.
use std::cell::RefCell;
use std::panic::{Location, PanicHookInfo};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;

/// What each line of the Rust was made from.
pub struct Made {
    pub files: &'static [&'static str],
    /// The line in the Rust from which on this counts, the file, and the line in there. Line 0
    /// is for what stands in no file.
    pub lines: &'static [[u32; 3]],
}
impl Made {
    fn of(&self, l: &Location) -> Option<String> {
        if l.file() != "src/main.rs" {
            return None;
        }
        let at = self.lines.partition_point(|m| m[0] <= l.line()).checked_sub(1)?;
        let [_, file, line] = self.lines[at];
        (line > 0).then(|| format!("{}:{line}", self.files[file as usize]))
    }
}

static MADE: OnceLock<&'static Made> = OnceLock::new();
/// Whether a crash is only for whoever asks, and not for the log.
static QUIET: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// The last crash in this thread.
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(crate) fn listen(made: &'static Made) {
    if MADE.set(made).is_ok() {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| heard(p, &before)));
    }
}
pub(crate) fn quiet() {
    QUIET.store(true, Relaxed);
}
fn heard(p: &PanicHookInfo, before: &dyn Fn(&PanicHookInfo)) {
    let why = p.payload_as_str().unwrap_or("");
    let at = p.location().and_then(|l| MADE.get()?.of(l));
    // A thread that ends has none of this any more.
    let _ = LAST.try_with(|l| {
        if let Ok(mut l) = l.try_borrow_mut() {
            *l = at.as_ref().map_or(why.into(), |at| format!("{at}: {why}"));
        }
    });
    match at {
        _ if QUIET.load(Relaxed) => {}
        Some(at) => log!("This panicked at {at}: {why}"),
        None => before(p),
    }
}
/// Why the last crash in this thread was, after the place, if that is known.
pub(crate) fn why() -> String {
    LAST.try_with(|l| l.try_borrow_mut().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()).unwrap_or_default()
}
/// The same, for the line in the log that says which request it was.
pub(crate) fn last() -> String {
    format!("the handler panicked: {}", why()).trim_end_matches([':', ' ']).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_line() {
        #[track_caller]
        fn here() -> &'static Location<'static> {
            Location::caller()
        }
        // That is a line of this file, and not of a program.
        let made = Made { files: &["a.opl", "b.opl"], lines: &[[1, 0, 7]] };
        assert_eq!(made.of(here()), None);
        let of = |line: u32| {
            let made = Made { files: &["a.opl", "b.opl"], lines: &[[5, 0, 1], [6, 1, 12], [9, 0, 0]] };
            let at = made.lines.partition_point(|m| m[0] <= line).checked_sub(1)?;
            Some((made.files[made.lines[at][1] as usize], made.lines[at][2]))
        };
        assert_eq!([of(4), of(5), of(8), of(9)], [None, Some(("a.opl", 1)), Some(("b.opl", 12)), Some(("a.opl", 0))]);
    }
}
