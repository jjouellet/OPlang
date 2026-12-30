//! Scripts of others. Each runs in a frame that the browser shuts in: it has no origin,
//! so it cannot get at the page, at cookies or at anything that this site keeps, and it
//! can only reach the addresses that the program names. A page gives it data, and all
//! that ever comes back is the value of one field in a form.
use crate::{Buf, Ctx};
use base64::prelude::*;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

pub struct Guest {
    pub name: &'static str,
    /// Its file in `public`, with the version.
    pub script: &'static str,
    /// The sites that it may reach, with spaces in between.
    pub reach: &'static str,
    /// Whether it has an address of its own, because it does not run without one.
    pub own: bool,
    /// Whether it has colors for a light page and for a dark one.
    pub both: bool,
}

const SCRIPT: &str = include_str!("cage.js");
/// This one is ours, and has the origin of the site. Without one, browsers do not say
/// which site asks for the pictures of a map, and OpenStreetMap then gives none. So it
/// may do less than the others: run nothing but itself, and only fetch pictures.
const MAP: &str = "/_op/map.js?";
/// Those that come with OPlang. A program names one by its address, `/_op/map.js`.
pub const READY_MAP: &[u8] = include_bytes!("map.js");
pub const READY_CHART: &[u8] = include_bytes!("chart.js");
pub const READY_EDITOR: &[u8] = include_bytes!("editor.js");
/// Where those with an address of their own are. None while someone tries a program out
/// on their own computer: then `localhost` and `127.0.0.1` stand in for two sites.
static APART: OnceLock<Option<String>> = OnceLock::new();

/// Reads the setting for it. Gives the sites that a page may show in frames.
pub(crate) fn start(all: &[Guest], given: Option<String>, site: &str) -> Result<String, String> {
    if !all.iter().any(|g| g.own) {
        return Ok(String::new());
    }
    let Some(given) = given.filter(|g| !g.trim().is_empty()) else {
        let Some(other) = other(site) else {
            return Err("OP_GUESTS is not set. This program has a script of someone else that needs an address of its own, such as https://guests.example.com, which leads to this same server".into());
        };
        let _ = APART.set(None);
        return Ok(format!("{site} {other}"));
    };
    let apart = crate::reply::site(&given).ok_or("OP_GUESTS must be an address and nothing more, like https://guests.example.com")?;
    if name(&apart).eq_ignore_ascii_case(name(site)) {
        return Err("OP_GUESTS must have another name than OP_URL. Otherwise the scripts of others could do everything that this site can".into());
    }
    if site.starts_with("https://") && !apart.starts_with("https://") {
        return Err("OP_GUESTS must begin with https://, as OP_URL does".into());
    }
    let _ = APART.set(Some(apart.clone()));
    Ok(apart)
}
fn host(site: &str) -> &str {
    site.split_once("://").map_or(site, |s| s.1)
}
/// Without the port. Cookies do not look at that, so two of them at one name share theirs.
fn name(site: &str) -> &str {
    let host = host(site);
    host.rsplit_once(':').filter(|h| h.1.bytes().all(|b| b.is_ascii_digit())).map_or(host, |h| h.0)
}
/// The other name of this computer.
fn other(site: &str) -> Option<String> {
    let (scheme, host) = site.split_once("://")?;
    let (name, port) = host.split_once(':').map_or((host, String::new()), |(n, p)| (n, format!(":{p}")));
    let other = match name {
        "localhost" => "127.0.0.1",
        "127.0.0.1" => "localhost",
        _ => return None,
    };
    Some(format!("{scheme}://{other}{port}"))
}
/// Whether this request came to the address for scripts of others. There is nothing of
/// the site there.
pub(crate) fn apart(asked: Option<&str>) -> bool {
    matches!((APART.get(), asked), (Some(Some(a)), Some(h)) if host(a).eq_ignore_ascii_case(h))
}

/// Writes the address of a cage into a page.
pub fn guest(cx: &Ctx, o: &mut Buf, name: &str, version: &str, own: bool) {
    if own {
        match APART.get() {
            Some(Some(a)) => o.push_str(a),
            _ => {
                // Whoever asks says what this is, so nobody else may get it.
                cx.only_mine();
                o.push_str(&other(&format!("http://{}", cx.req.header("host").unwrap_or(""))).unwrap_or_default());
            }
        }
    }
    for part in ["/_op/guest/", name, "?v=", version] {
        o.push_str(part);
    }
}

/// What a browser gets for that, and what it may do there.
pub(crate) fn page(all: &[Guest], path: &str, asked: Option<&str>) -> Option<(String, String)> {
    let g = all.iter().find(|g| Some(g.name) == path.strip_prefix("/_op/guest/"))?;
    let here = format!("http://{}", asked.unwrap_or(""));
    let site = crate::reply::SITE.get().cloned().unwrap_or_default();
    let (rights, above) = match (g.own, APART.get()) {
        (false, _) => ("allow-scripts", "'self'".to_string()),
        // On the site itself it would have all that the site has.
        (true, Some(Some(_))) if !apart(asked) => return None,
        (true, Some(Some(_))) => ("allow-scripts allow-same-origin allow-forms allow-popups", site),
        (true, _) => ("allow-scripts allow-same-origin allow-forms allow-popups", other(&here)?),
    };
    let r = g.reach;
    let frames = if r.is_empty() { "'none'" } else { r };
    let forms = if g.own { frames } else { "'none'" };
    // Only letters, digits and `:/.*-` are in there.
    let sites: Vec<_> = r.split(' ').filter(|s| !s.is_empty()).map(|s| format!("{s:?}")).collect();
    let script = SCRIPT.replace("REACHES", &format!("Object.freeze([{}])", sites.join(", ")));
    // Then it is as dark as the part of the page that it is in, and from the start: a script
    // that says so itself is on white until it runs. Any other may have dark letters
    // whatever the page is like, so it stays on white.
    let theme = if g.both { "<meta name=\"color-scheme\" content=\"light dark\">" } else { "" };
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">{theme}<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title><style>html, body {{ margin: 0; height: 100% }}</style><body><script>{script}</script><script src=\"{}\"></script></body></html>",
        g.name, g.script
    );
    if !g.own && g.script.starts_with(MAP) {
        let print = BASE64_STANDARD.encode(Sha256::digest(&script));
        let policy = format!("sandbox allow-scripts allow-same-origin; default-src 'none'; script-src 'self' 'sha256-{print}'; style-src 'unsafe-inline'; img-src {r}; form-action 'none'; base-uri 'none'; frame-ancestors 'self'");
        return Some((policy, html));
    }
    let policy = format!(
        "sandbox {rights}; default-src 'none'; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob: {r}; worker-src blob:; style-src 'self' 'unsafe-inline' {r}; img-src 'self' data: blob: {r}; font-src 'self' data: {r}; media-src 'self' data: blob: {r}; connect-src {frames}; frame-src {frames}; form-action {forms}; base-uri 'none'; webrtc 'block'; frame-ancestors {above}"
    );
    Some((policy, html))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Guest; 2] = [
        Guest { name: "map", script: "/m.js?v=1", reach: "https://tiles.example.com", own: false, both: false },
        Guest { name: "pay", script: "/p.js?v=1", reach: "", own: true, both: true },
    ];
    #[test]
    fn addresses_of_their_own() {
        assert_eq!(start(&ALL[..1], None, "https://example.com"), Ok(String::new()));
        for (given, site) in [(None, "https://example.com"), (Some(""), "https://example.com"), (Some("https://EXAMPLE.com"), "https://example.com"), (Some("https://example.com:8443"), "https://example.com"), (Some("http://[::1]:81"), "http://[::1]:80"), (Some("http://a.example.com"), "https://example.com"), (Some("https://a.example.com/x"), "https://example.com")] {
            assert!(start(&ALL, given.map(String::from), site).is_err(), "{given:?}");
        }
        assert_eq!(start(&ALL, None, "http://localhost:8080").unwrap(), "http://localhost:8080 http://127.0.0.1:8080");
    }
    #[test]
    fn shut_in() {
        let (policy, html) = page(&ALL, "/_op/guest/map", Some("example.com")).unwrap();
        assert!(policy.starts_with("sandbox allow-scripts; default-src 'none';") && !policy.contains("allow-same-origin"), "{policy}");
        assert!(policy.contains("connect-src https://tiles.example.com;") && policy.ends_with("frame-ancestors 'self'") && html.contains("src=\"/m.js?v=1\""));
        assert!(page(&ALL, "/_op/guest/other", None).is_none() && page(&ALL, "/_op/guest/", None).is_none());
        // One that has an origin is never at the name that asks for the page.
        assert!(page(&ALL, "/_op/guest/pay", Some("example.com")).is_none());
        let (policy, dark) = page(&ALL, "/_op/guest/pay", Some("localhost:80")).unwrap();
        assert!(policy.ends_with("frame-ancestors http://127.0.0.1:80"));
        // Before any script, or it would be white until that one runs.
        assert!(dark.find("content=\"light dark\"").unwrap() < dark.find("<script").unwrap() && !html.contains("color-scheme"));
    }
}
