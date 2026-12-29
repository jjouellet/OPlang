//! Counts how often each page is opened, without cookies and without anything that
//! stands for a visitor: only numbers for each day, page, site that led there and kind
//! of device get into the database.
use crate::tls::Database;
use std::collections::{BTreeMap, HashSet};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::timeout;

/// The table for it, as SQL that adds to a number, and that deletes what is too old.
pub struct Visits {
    pub add: &'static str,
    pub tidy: &'static str,
}
const EACH: Duration = Duration::from_secs(60);
/// Anyone can say that any site led here. This many are told apart each day.
const SITES: usize = 500;
/// This many numbers wait in memory at most, if the database cannot be reached.
const MOST: usize = 20_000;
/// This many go to the database at once, and this long it gets for that.
const AT_ONCE: usize = 1_000;
const LONGEST: Duration = Duration::from_secs(30);

/// The day, the page, the site before it, and the device.
type One = (i32, &'static str, String, &'static str);
#[derive(Default)]
struct Seen {
    all: BTreeMap<One, i64>,
    day: i32,
    sites: HashSet<String>,
}
static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);

impl Seen {
    fn count(&mut self, day: i32, page: &'static str, site: String, device: &'static str) {
        if self.day != day {
            self.sites.clear();
            self.day = day;
        }
        let known = site.is_empty() || self.sites.contains(&site) || self.sites.len() < SITES && self.sites.insert(site.clone());
        let one = (day, page, if known { site } else { "others".into() }, device);
        if self.all.len() < MOST || self.all.contains_key(&one) {
            *self.all.entry(one).or_default() += 1;
        }
    }
}
/// Days since 1970, in UTC.
fn today() -> i32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as i32)
}
/// `None` for programs that say what they are.
fn device(agent: &str) -> Option<&'static str> {
    let a = agent.to_ascii_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| a.contains(w));
    if !a.starts_with("mozilla/") || has(&["bot", "crawl", "spider", "slurp", "preview", "headless", "monitor", "http:", "https:"]) {
        return None;
    }
    Some(if has(&["ipad", "tablet"]) || has(&["android"]) && !has(&["mobile"]) { "tablet" } else if has(&["mobi"]) { "phone" } else { "computer" })
}
/// Only the name of the site, because an address can have something about a person in it.
fn site(from: &str, own: &str) -> String {
    let host = from.split_once("://").map_or("", |f| f.1).split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let own = own.split(':').next().unwrap_or("").to_ascii_lowercase();
    let fits = host.len() <= 100 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if fits && host != own.strip_prefix("www.").unwrap_or(&own) { host.into() } else { String::new() }
}
/// Someone has opened this page.
pub(crate) fn seen(page: &'static str, req: &crate::Req) {
    let Some(device) = device(req.header("user-agent").unwrap_or("")) else { return };
    // Browsers also ask for pages that nobody may ever look at.
    if req.header("sec-purpose").is_some_and(|p| p.contains("prefetch")) || req.header("op-live").is_some() {
        return;
    }
    let site = site(req.header("referer").unwrap_or(""), req.header("host").unwrap_or(""));
    SEEN.lock().unwrap_or_else(PoisonError::into_inner).count(today(), page, site, device);
}

/// Some at a time, so that one that takes too long does not undo those before it.
async fn save(database: &Database, v: &Visits, tidy: bool) -> Result<(), String> {
    let mut all = std::mem::take(&mut SEEN.lock().unwrap_or_else(PoisonError::into_inner).all);
    if all.is_empty() && !tidy {
        return Ok(());
    }
    let late = || "the visits cannot be saved in time".to_string();
    let why = |e: tokio_postgres::Error| format!("the visits cannot be saved: {}", crate::why(&e));
    let work = async {
        let db = timeout(LONGEST, crate::connect(database)).await.map_err(|_| late())??;
        while !all.is_empty() {
            let some: Vec<_> = all.iter().take(AT_ONCE).collect();
            let days: Vec<_> = some.iter().map(|o| o.0 .0).collect();
            let words = |f: fn(&One) -> &str| some.iter().map(|o| f(o.0)).collect::<Vec<_>>();
            let counts: Vec<_> = some.iter().map(|o| *o.1).collect();
            // In the order of the table, so two servers never wait for each other.
            let (pages, sites, devices) = (words(|o| o.1), words(|o| &o.2), words(|o| o.3));
            let given: [&(dyn tokio_postgres::types::ToSql + Sync); 5] = [&days, &pages, &sites, &devices, &counts];
            timeout(LONGEST, db.execute(v.add, &given)).await.map_err(|_| late())?.map_err(why)?;
            (0..some.len()).for_each(|_| _ = all.pop_first());
        }
        if tidy {
            timeout(LONGEST, db.execute(v.tidy, &[])).await.map_err(|_| late())?.map_err(why)?;
        }
        Ok(())
    };
    let done = work.await;
    // What is left waits for the next time.
    let mut now = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    for (one, n) in all {
        *now.all.entry(one).or_default() += n;
    }
    done
}
/// Saves them each minute, and once more when the server stops.
pub(crate) async fn work(database: &Database, v: &Visits, mut stop: watch::Receiver<bool>) {
    let mut turn = 0u32;
    loop {
        let last = timeout(EACH, stop.wait_for(|s| *s)).await.is_ok();
        if let Err(why) = save(database, v, turn.is_multiple_of(720) && !last).await {
            log!("[later] {}", why.escape_debug());
        }
        if last {
            return;
        }
        turn = turn.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_counts() {
        for (agent, is) in [
            ("Mozilla/5.0 (X11; Linux x86_64) Chrome/159.0 Safari/537.36", Some("computer")),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 20_0) Mobile/15E148 Safari/604.1", Some("phone")),
            ("Mozilla/5.0 (Linux; Android 16; Pixel 9) Chrome/159.0 Mobile Safari/537.36", Some("phone")),
            ("Mozilla/5.0 (Linux; Android 16; SM-X710) Chrome/159.0 Safari/537.36", Some("tablet")),
            ("Mozilla/5.0 (compatible; Somebot/2.1; +http://example.com/bot.html)", None), ("curl/8.0", None), ("", None),
        ] {
            assert_eq!(device(agent), is, "{agent}");
        }
    }
    #[test]
    fn only_the_name_of_a_site() {
        for (from, is) in [
            ("https://www.Example.org/a?mail=ann@example.com", "example.org"), ("https://ann:pw@example.org:8080/x", "example.org"), ("https://mine.example/x", ""), ("https://www.mine.example/", ""),
            ("", ""), ("android-app://com.example/", "com.example"), ("https://<b>/", ""), ("nothing", ""),
        ] {
            assert_eq!(site(from, "mine.example:443"), is, "{from}");
        }
    }
    #[test]
    fn made_up_sites_do_not_fill_the_table() {
        let mut s = Seen::default();
        for n in 0..5_000 {
            s.count(1, "/", format!("{n}.example"), "phone");
        }
        assert_eq!((s.all.len(), s.all[&(1, "/", "others".into(), "phone")]), (SITES + 1, 4_500));
        s.count(2, "/", "new.example".into(), "phone");
        assert_eq!(s.all[&(2, "/", "new.example".into(), "phone")], 1);
    }
}
