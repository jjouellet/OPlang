//! A form that costs the computer of whoever sends it a moment of work. For one person
//! that is nothing, and for a program that fills in thousands of them it adds up. It
//! takes no service of anyone else, and nothing to click on.
use crate::{Ctx, Stop};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

/// So many zeros the hash has to begin with. That takes 65,000 tries, more or less.
const ZEROS: u32 = 16;
/// How old that work can be, in seconds. A browser does it when it sends the form, so
/// that is soon. The longer it is, the less it takes to fill what is kept below.
const FRESH: i64 = 120;
/// Each counts once. This many are kept for that, so whoever wants to fill it has to do
/// the work 1,700 times a second.
const MOST: usize = 200_000;
static USED: LazyLock<Mutex<HashMap<[u8; 16], i64>>> = LazyLock::new(Default::default);
pub(crate) const NEEDED: &str = "This form needs a browser that runs scripts. If yours does, load the page again.";

fn hash(work: &str, path: &str) -> [u8; 32] {
    Sha256::digest(format!("{work} {path}")).into()
}
fn enough(h: &[u8; 32]) -> bool {
    u32::from_be_bytes([h[0], h[1], h[2], h[3]]).leading_zeros() >= ZEROS
}
fn check(used: &mut HashMap<[u8; 16], i64>, work: &str, path: &str, now: i64) -> Result<(), Stop> {
    let at: Option<i64> = work.split_once('.').and_then(|w| w.0.parse().ok());
    let h = hash(work, path);
    if work.len() > 60 || !at.is_some_and(|a| (now - FRESH..=now + 30).contains(&a)) || !enough(&h) {
        return Err(Stop::Refused(403, NEEDED));
    }
    if used.len() >= MOST {
        used.retain(|_, at| *at >= now - FRESH);
        if used.len() >= MOST {
            return Err(Stop::Busy);
        }
    }
    let mut key = [0; 16];
    key.copy_from_slice(&h[..16]);
    if used.insert(key, at.unwrap_or(now)).is_some() {
        return Err(Stop::Refused(403, NEEDED));
    }
    Ok(())
}
fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
impl Ctx<'_> {
    /// Refuses a request without that work.
    pub fn worked(&self) -> Result<(), Stop> {
        let work = self.req.header("op-work").unwrap_or("");
        check(&mut USED.lock().unwrap_or_else(PoisonError::into_inner), work, self.req.parts.uri.path(), now())
    }
}
/// What time it is here, for a browser with a clock that is wrong.
pub(crate) fn clock() -> i64 {
    now()
}
/// Does it, for a test that sends a form.
pub(crate) fn solve(path: &str) -> String {
    let at = now();
    (0u64..).map(|n| format!("{at}.{n}")).find(|w| enough(&hash(w, path))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_counts_once() {
        let (mut used, w, t) = (HashMap::new(), solve("/join"), now());
        assert!(check(&mut used, &w, "/other", t).is_err() && check(&mut used, "", "/join", t).is_err() && check(&mut used, &format!("{t}.x"), "/join", t).is_err());
        assert!(check(&mut used, &w, "/join", t + FRESH + 5).is_err() && check(&mut used, &w, "/join", t - 100).is_err());
        assert!(check(&mut used, &w, "/join", t).is_ok());
        assert!(check(&mut used, &w, "/join", t).is_err());
    }
}
