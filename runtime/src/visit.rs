//! What comes with a request besides its input: headers, cookies, and the
//! signatures of other services.
use crate::settings::{base64, mac_of, same_mac};
use crate::value::percent;
use crate::{decode, parse_language, Ctx, Language, Secret, SecretKey, Stop};

/// How the names of our cookies start. Browsers then only take them over HTTPS,
/// and never let another part of a domain set them.
const OURS: &str = "__Host-";
/// Most bytes in the value of a cookie, as it is written there: what `percent` changes counts
/// three times. Browsers stop at 4,096 for all of it.
const MAX_COOKIE: usize = 3500;
/// Browsers do not keep a cookie for longer than this.
const MAX_DAYS: i64 = 400;
/// How old a signed message may be, in seconds. Later, someone else could send
/// it again.
const FRESH: i64 = 300;

/// How a service signs what it sends.
#[derive(Clone, Copy)]
pub enum Signer {
    Stripe,
    Slack,
    /// What many services agreed on: standardwebhooks.com.
    Standard,
    /// The signature is all that this header has.
    Header(&'static str),
    /// The same, and another header has the time. That is signed too: `<time>.<body>`.
    Timed(&'static str, &'static str),
}
impl Signer {
    /// What a service with this key sends along with `body`, for a test.
    pub(crate) fn sign(self, key: SecretKey, body: &[u8]) -> Vec<(&'static str, String)> {
        use base64::Engine;
        let (at, key) = ((crate::now().0 / 1_000_000).to_string(), key.0);
        let (time, hex) = (at.as_bytes(), |pieces: &[&[u8]]| crate::auth::hex(&mac_of(key.as_bytes(), pieces)));
        match self {
            Signer::Stripe => vec![("stripe-signature", format!("t={at},v1={}", hex(&[time, b".", body])))],
            Signer::Slack => vec![("x-slack-signature", format!("v0={}", hex(&[b"v0:", time, b":", body]))), ("x-slack-request-timestamp", at)],
            Signer::Standard => {
                let mac = mac_of(&standard_key(key), &[b"test.", time, b".", body]);
                vec![("webhook-id", "test".into()), ("webhook-signature", format!("v1,{}", base64::engine::general_purpose::STANDARD.encode(mac))), ("webhook-timestamp", at)]
            }
            Signer::Header(name) => vec![(name, format!("sha256={}", hex(&[body])))],
            Signer::Timed(name, when) => vec![(name, hex(&[time, b".", body])), (when, at)],
        }
    }
}
/// In that way of signing, a key is base64.
fn standard_key(key: &str) -> Vec<u8> {
    base64(key.strip_prefix("whsec_").unwrap_or(key)).unwrap_or_else(|| key.as_bytes().to_vec())
}

impl<'a> Ctx<'a> {
    /// A header with plain text in it. `None` if it is there twice, because two
    /// programs could disagree about which one counts.
    fn sent(&self, name: &str) -> Option<&'a str> {
        let mut all = self.req.parts.headers.get_all(name).iter();
        let first = all.next()?.to_str().ok()?;
        all.next().is_none().then(|| first.trim())
    }
    /// The same for the program. What it shows then is only for this visitor.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        self.private.set(true);
        self.only_mine();
        self.sent(name).filter(|v| !v.is_empty())
    }
    /// The key in `Authorization: Bearer ...`.
    pub fn bearer(&self) -> Option<Secret<'a>> {
        self.private.set(true);
        self.only_mine();
        let (kind, key) = self.sent("authorization")?.split_once(' ')?;
        kind.eq_ignore_ascii_case("bearer").then(|| Secret(key.trim()))
    }

    /// The one of these languages that the visitor's browser likes best. The
    /// first of them if it says nothing that fits.
    pub fn preferred(&self, ours: &[Language]) -> Language {
        self.private.set(true);
        self.only_mine();
        let main = |l: Language| l.tag().split('-').next();
        let find = |tag: &str| match tag.trim() {
            "*" => ours.first().copied(),
            tag => {
                let asked = parse_language(tag)?;
                ours.iter().find(|l| **l == asked).or_else(|| ours.iter().find(|l| main(**l) == main(asked))).copied()
            }
        };
        let mut best: Option<(f32, Language)> = None;
        for one in self.sent("accept-language").unwrap_or("").split(',').take(50) {
            let (tag, more) = one.split_once(';').unwrap_or((one, ""));
            let much = more.trim().strip_prefix("q=").map_or(Some(1.0), |q| q.trim().parse().ok()).filter(|q| (0.0..=1.0).contains(q)).unwrap_or(0.0);
            if much > best.map_or(0.0, |b| b.0) {
                best = find(tag).map(|l| (much, l)).or(best);
            }
        }
        best.map(|b| b.1).or(ours.first().copied()).unwrap_or_else(|| parse_language("en").expect("English is in the list"))
    }

    /// The first cookie with this whole name.
    pub(crate) fn cookie_named(&self, name: &str) -> Option<&'a str> {
        // Cookies of others can have any characters, and a proxy may send them
        // in more than one line.
        let all = self.req.parts.headers.get_all("cookie").iter().flat_map(|c| c.as_bytes().split(|b| *b == b';'));
        let mut named = all.filter_map(|c| c.trim_ascii().strip_prefix(name.as_bytes())?.strip_prefix(b"="));
        named.next().and_then(|v| std::str::from_utf8(v).ok())
    }
    /// What an earlier answer has set, if the browser still has it. People can
    /// change it, so it is input like any other.
    pub fn cookie(&self, name: &str) -> Option<&'a str> {
        self.private.set(true);
        self.only_mine();
        let value = decode(self.arena, self.cookie_named(&format!("{OURS}{name}"))?, false)?;
        (!value.contains('\0')).then_some(value)
    }
    pub fn keep_cookie(&self, name: &str, value: &str, days: i64) -> Result<(), Stop> {
        let mut o = self.buf();
        percent(&mut o, value);
        if o.len() > MAX_COOKIE {
            return Err(Stop::Invalid("This is too long to remember.".into()));
        }
        self.set_cookie(&format!("{OURS}{name}"), &o, Some(days.clamp(0, MAX_DAYS) * 86_400));
        Ok(())
    }
    /// Sends a cookie with the answer, if that says that all went well. `age` is
    /// for how many seconds browsers keep it. Without that, until they close.
    pub(crate) fn set_cookie(&self, name: &str, value: &str, age: Option<i64>) {
        let mut all = self.cookies.borrow_mut();
        // The last one counts, and browsers should not have to know that.
        all.retain(|c| !c.strip_prefix(name).is_some_and(|c| c.starts_with('=')));
        let age = age.map_or(String::new(), |n| format!(" Max-Age={n};"));
        all.push(format!("{name}={value}; Path=/;{age} Secure; HttpOnly; SameSite=Lax"));
    }

    /// Refuses a request that nobody with this key has signed.
    pub fn signed_by(&self, by: Signer, key: SecretKey) -> Result<(), Stop> {
        if self.incoming.borrow().is_some() {
            return Err(Stop::Invalid("What is signed here has to be JSON or a plain form.".into()));
        }
        let refused = |why: &str| Err(Stop::Invalid(why.into()));
        match self.fits(by, key.0) {
            None => refused("The signature is missing, or is not written the way it should be."),
            Some((_, false)) => refused("The signature does not fit this message and this key."),
            // Only now, so that nobody else learns what our clock says.
            Some((at, _)) if at.is_some_and(|at| (crate::now().0 / 1_000_000 - at).abs() > FRESH) => refused("This message is too old, or a clock is wrong."),
            _ => {
                self.signed.set(true);
                Ok(())
            }
        }
    }
    /// When the message was signed, if it says so, and whether that is right.
    /// `None` if there is no signature to look at.
    fn fits(&self, by: Signer, key: &str) -> Option<(Option<i64>, bool)> {
        let body = &self.req.body[..];
        let time = |s: &str| s.parse::<i64>().ok().filter(|t| (0..1 << 40).contains(t));
        // Other services write their signatures as they like, some in capitals.
        let hex = |s: &str| crate::settings::unhex(&s.to_ascii_lowercase());
        let either = |name: &str| {
            let given = self.sent(name).filter(|g| !g.is_empty())?;
            let given = given.strip_prefix("sha256=").unwrap_or(given);
            Some(hex(given).map(Vec::from).or_else(|| base64(given)).unwrap_or_default())
        };
        Some(match by {
            Signer::Stripe => {
                let parts = || self.sent("stripe-signature").unwrap_or("").split(',').filter_map(|p| p.trim().split_once('='));
                let at = parts().find(|p| p.0 == "t")?.1;
                let mut given = parts().filter(|p| p.0 == "v1").take(10).peekable();
                given.peek()?;
                let want = mac_of(key.as_bytes(), &[at.as_bytes(), b".", body]);
                (Some(time(at)?), given.any(|g| hex(g.1).is_some_and(|g| same_mac(&want, &g))))
            }
            Signer::Slack => {
                let (at, given) = (self.sent("x-slack-request-timestamp")?, self.sent("x-slack-signature")?.strip_prefix("v0=")?);
                (Some(time(at)?), same_mac(&mac_of(key.as_bytes(), &[b"v0:", at.as_bytes(), b":", body]), &hex(given)?))
            }
            Signer::Standard => {
                // Some still use the names from before others joined. A message can have both,
                // if they say the same. Otherwise a program could read one that is not signed.
                const NAMES: [&str; 3] = ["id", "timestamp", "signature"];
                let family = |of: &str| {
                    let names = NAMES.map(|n| format!("{of}-{n}"));
                    let there = names.iter().any(|n| self.req.parts.headers.contains_key(n));
                    there.then(|| names.map(|n| self.sent(&n)))
                };
                let [id, at, all] = match (family("webhook"), family("svix")) {
                    (Some(new), Some(old)) if new != old => return None,
                    (new, old) => new.or(old)?,
                };
                let (id, at, all) = (id?, at?, all?);
                let want = mac_of(&standard_key(key), &[id.as_bytes(), b".", at.as_bytes(), b".", body]);
                let mut given = all.split(' ').filter_map(|g| g.strip_prefix("v1,")).take(10);
                (Some(time(at)?), given.any(|g| base64(g).is_some_and(|g| same_mac(&want, &g))))
            }
            Signer::Header(name) => (None, same_mac(&mac_of(key.as_bytes(), &[body]), &either(name)?)),
            Signer::Timed(name, when) => {
                let (at, given) = (self.sent(when)?, either(name)?);
                (Some(time(at)?), same_mac(&mac_of(key.as_bytes(), &[at.as_bytes(), b".", body]), &given))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{in_key, Bump, Pool, Req};

    fn with<T>(headers: &[(&'static str, &str)], body: &'static str, f: impl FnOnce(&Ctx) -> T) -> T {
        let mut r = hyper::Request::new(());
        headers.iter().for_each(|(n, v)| _ = r.headers_mut().append(*n, v.parse().unwrap()));
        let req = Req { body: body.into(), ..Req::new(r.into_parts().0, [127, 0, 0, 1].into(), None) };
        let (arena, pool) = (Bump::new(), Pool::new(crate::tls::Database::none(), 1, 0, 1, 0));
        f(&Ctx::new(&arena, &req, &pool))
    }

    #[test]
    fn languages() {
        let ours: Vec<Language> = ["en", "nl", "pt-PT"].iter().map(|l| parse_language(l).unwrap()).collect();
        for (asked, want) in [
            ("nl", "nl"),
            ("nl-BE,nl;q=0.9,en;q=0.8", "nl"),
            ("de, nl;q=0.5", "nl"),
            ("de;q=1.0, en;q=0.4, nl;q=0.7", "nl"),
            ("pt-BR", "pt-PT"),
            ("de", "en"),
            ("nl;q=0", "en"),
            ("nl;q=x, *;q=0.1", "en"),
            ("", "en"),
            (",;,=;q", "en"),
        ] {
            assert_eq!(with(&[("accept-language", asked)], "", |cx| cx.preferred(&ours).tag()), want, "{asked}");
        }
        assert_eq!(with(&[], "", |cx| cx.preferred(&[]).tag()), "en");
    }

    #[test]
    fn headers_and_cookies() {
        let all = [("user-agent", " x "), ("x-two", "a"), ("x-two", "b"), ("x-none", ""), ("authorization", "bearer  k1 "), ("cookie", "lang=no; __Host-langs=no; __Host-lang=n%C3%A9l; __Host-lang=b"), ("cookie", "__Host-bad=%ff")];
        with(&all, "", |cx| {
            assert_eq!([cx.header("user-agent"), cx.header("x-two"), cx.header("x-none"), cx.header("x-other")], [Some("x"), None, None, None]);
            assert_eq!([cx.cookie("lang"), cx.cookie("bad"), cx.cookie("la")], [Some("n\u{e9}l"), None, None]);
            assert_eq!(cx.bearer().map(|s| s.0), Some("k1"));
            assert!(cx.keep_cookie("lang", "a; b=\u{e9}\r\nx", 9999).is_ok() && cx.keep_cookie("other", "1", 1).is_ok() && cx.keep_cookie("lang", "nl\r\n;", 9999).is_ok());
            assert!(cx.keep_cookie("lang", &"\u{e9}".repeat(600), 1).is_err());
            assert_eq!(*cx.cookies.borrow(), ["__Host-other=1; Path=/; Max-Age=86400; Secure; HttpOnly; SameSite=Lax", "__Host-lang=nl%0D%0A%3B; Path=/; Max-Age=34560000; Secure; HttpOnly; SameSite=Lax"]);
        });
        with(&[("authorization", "Basic x")], "", |cx| assert!(cx.bearer().is_none()));
    }

    #[test]
    fn signatures() {
        const KEY: &str = "a key that a service has";
        let now = crate::now().0 / 1_000_000;
        let hex = |parts: &[&str]| crate::auth::hex(&mac_of(KEY.as_bytes(), &parts.iter().map(|p| p.as_bytes()).collect::<Vec<_>>()));
        let key = in_key(KEY).unwrap();
        let why = |by: Signer, headers: &[(&'static str, &str)]| {
            with(headers, "{\"a\":1}", |cx| match cx.signed_by(by, key) {
                Ok(()) => String::new(),
                Err(Stop::Invalid(m)) => m.split(' ').nth(2).unwrap().trim_end_matches(',').to_string(),
                Err(e) => format!("{e:?}"),
            })
        };
        let body = "{\"a\":1}";
        for (at, want) in [(now, ""), (now - 290, ""), (now - 400, "is"), (now + 400, "is")] {
            let good = hex(&[&at.to_string(), ".", body]);
            assert_eq!(why(Signer::Stripe, &[("stripe-signature", &format!("t={at},v1={},v1={good},v0=x", "0".repeat(64)))]), want, "{at}");
            let good = hex(&["v0:", &at.to_string(), ":", body]);
            assert_eq!(why(Signer::Slack, &[("x-slack-request-timestamp", &at.to_string()), ("x-slack-signature", &format!("v0={good}"))]), want, "{at}");
            let good = hex(&[&at.to_string(), ".", body]);
            for good in [good.clone(), good.to_uppercase(), format!("sha256={good}")] {
                assert_eq!(why(Signer::Timed("x-sig", "x-at"), &[("x-at", &at.to_string()), ("x-sig", &good)]), want, "{at}");
            }
        }
        // The time has to be there once, and be the one that was signed.
        let good = hex(&[&now.to_string(), ".", body]);
        let (sig, at, other) = (("x-sig", &*good), now.to_string(), (now - 1).to_string());
        for (all, want) in [(vec![sig], "is"), (vec![("x-at", &*at)], "is"), (vec![sig, ("x-at", &at), ("x-at", &at)], "is"), (vec![sig, ("x-at", "soon")], "is"), (vec![sig, ("x-at", &other)], "does"), (vec![("x-sig", "x"), ("x-at", &at)], "does"), (vec![("x-sig", &*hex(&[body])), ("x-at", &at)], "does")] {
            assert_eq!(why(Signer::Timed("x-sig", "x-at"), &all), want, "{all:?}");
        }
        // What a test sends is what each way asks for.
        // Put together here, because scanners take one that is written out for a real key.
        let whsec = format!("whsec_{}", base64::engine::general_purpose::STANDARD.encode("secret of a service"));
        for key in [KEY, &whsec, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
            for by in [Signer::Stripe, Signer::Slack, Signer::Standard, Signer::Header("x-sig"), Signer::Timed("x-sig", "x-at")] {
                let key = in_key(key).unwrap();
                let sent = by.sign(key, body.as_bytes());
                let all: Vec<_> = sent.iter().map(|(n, v)| (*n, &**v)).collect();
                assert!(with(&all, "{\"a\":1}", |cx| cx.signed_by(by, key).is_ok()), "{all:?}");
                assert!(with(&all, "{\"a\":2}", |cx| cx.signed_by(by, key).is_err()), "{all:?}");
            }
        }
        // Another time, another message, another key, and nothing that fits.
        let good = hex(&[&now.to_string(), ".", body]);
        assert_eq!(why(Signer::Stripe, &[("stripe-signature", &format!("t={},v1={good}", now - 1))]), "does");
        assert_eq!(why(Signer::Stripe, &[("stripe-signature", &format!("t={now},v1={}", hex(&[&now.to_string(), ".", "{}"])))]), "does");
        assert_eq!(why(Signer::Stripe, &[("stripe-signature", &format!("t={now}"))]), "is");
        assert_eq!([why(Signer::Stripe, &[]), why(Signer::Slack, &[]), why(Signer::Standard, &[]), why(Signer::Header("x-sig"), &[])], ["is"; 4]);

        use base64::Engine;
        let text = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let secret = format!("whsec_{}", text(KEY.as_bytes()));
        let secret = in_key(&secret).unwrap();
        for names in [["webhook-id", "webhook-timestamp", "webhook-signature"], ["svix-id", "svix-timestamp", "svix-signature"]] {
            let (at, good) = (now.to_string(), text(&mac_of(KEY.as_bytes(), &[b"m1.", now.to_string().as_bytes(), b".", body.as_bytes()])));
            let sig = format!("v2,x v1,{} v1,{good}", text(&[0; 32]));
            assert!(with(&[(names[0], "m1"), (names[1], &at), (names[2], &sig)], "{\"a\":1}", |cx| cx.signed_by(Signer::Standard, secret).is_ok()));
            assert!(with(&[(names[0], "m2"), (names[1], &at), (names[2], &sig)], "{\"a\":1}", |cx| cx.signed_by(Signer::Standard, secret).is_err()));
        }
        // With the names of both, only when they say the same, and never a part from each.
        let (at, good) = (now.to_string(), format!("v1,{}", text(&mac_of(KEY.as_bytes(), &[b"m1.", now.to_string().as_bytes(), b".", body.as_bytes()]))));
        let new = [("webhook-id", "m1"), ("webhook-timestamp", &at), ("webhook-signature", &good)];
        let old = [("svix-id", "m1"), ("svix-timestamp", &at), ("svix-signature", &good)];
        let takes = |all: &[(&'static str, &str)]| with(all, "{\"a\":1}", |cx| cx.signed_by(Signer::Standard, secret).is_ok());
        assert!(takes(&new) && takes(&old) && takes(&[new, old].concat()));
        for (name, value) in [("svix-id", "m2"), ("svix-id", ""), ("svix-id", "m1"), ("svix-timestamp", "1"), ("svix-signature", "v1,x"), ("webhook-id", "m1")] {
            assert!(!takes(&[&new[..], &[(name, value)]].concat()), "{name}: {value}");
        }
        assert!(!takes(&[&old[..], &[("webhook-id", "m2")]].concat()));
        assert!(!takes(&[new[0], old[1], old[2]]) && !takes(&[old[0], new[1], new[2]]));
        let raw = mac_of(KEY.as_bytes(), &[body.as_bytes()]);
        for (given, want) in [(format!("sha256={}", hex(&[body])), ""), (hex(&[body]), ""), (hex(&[body]).to_uppercase(), ""), (format!("sha256={}", hex(&[body]).to_uppercase()), ""), (text(&raw), ""), (hex(&["{}"]), "does"), ("x".into(), "does"), (format!("sha1={}", hex(&[body])), "does")] {
            assert_eq!(why(Signer::Header("x-sig"), &[("x-sig", &given)]), want, "{given}");
        }
    }
}
