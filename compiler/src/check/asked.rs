//! What goes along with a call to a service: headers for only that call, and tokens
//! that are signed with a private key.

use super::*;

/// The headers that each call gets by itself.
const WRITTEN: [&str; 9] = ["host", "content-type", "content-length", "transfer-encoding", "connection", "te", "trailer", "upgrade", "expect"];
/// What says that a call is the same one as before. It ends like a key, and is no secret.
const NO_KEY: [&str; 1] = ["idempotency-key"];
/// When a token was made and when it ends, which are worked out.
const TIMES: [&str; 3] = ["iat", "exp", "nbf"];
/// Longest that a token can be good, in minutes.
const LONGEST_TOKEN: i64 = 59;

/// Whether a header is where a key goes.
pub(super) fn for_a_key(name: &str) -> bool {
    !NO_KEY.contains(&name) && name.rsplit('-').next().is_some_and(|w| ["cookie", "auth", "authorization", "authentication"].contains(&w) || like_a_key(w))
}
pub(super) fn is_header(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl<'p> Gen<'p> {
    /// Whether a call can have a header with this name.
    pub(super) fn header_name(&mut self, n: &str, s: Span) {
        if !is_header(n) {
            self.err("OP105", "The name of a header has small letters here, like `\"authorization\"`.", s);
        } else if WRITTEN.contains(&n) {
            self.err("OP105", format!("`{n}` is written for you."), s).help = Some("`post` sends JSON, and `post_form` a form.".into());
        }
    }

    /// The headers of one call, like `{"idempotency-key": "order-{order.id}"}`.
    pub(super) fn own_headers(&mut self, i: usize, e: &'p Expr) -> String {
        let service = &self.p.services[i];
        let E::Map(all) = &e.k else {
            self.err("OP105", "The headers of a call are written in place, like `{\"idempotency-key\": \"order-{order.id}\"}`.", e.s);
            self.visit(std::slice::from_ref(e));
            return String::new();
        };
        let (mut out, mut names) = (String::new(), HashSet::new());
        for (name, value) in all {
            if let Some(n) = literal(name) {
                self.header_name(n, name.s);
                if !names.insert(n) {
                    self.err("OP102", format!("`{n}` is set twice."), name.s);
                } else if service.headers.iter().any(|h| h.0 == n) {
                    self.err("OP102", format!("Every call to `{}` says `{n}` already.", service.name), name.s).help =
                        Some("Leave it out in one of the two places. A second `service` with the same address can have other headers.".into());
                }
            } else {
                self.err("OP105", "The name of a header is fixed, like `\"idempotency-key\"`.", name.s);
            }
            let n = literal(name).unwrap_or("");
            _ = write!(out, "({n:?}, {}), ", self.own_header(n, value));
        }
        out
    }
    fn own_header(&mut self, name: &str, e: &'p Expr) -> String {
        let secret = for_a_key(name);
        let (o, mut safe, mut plain) = (self.tmp(), false, None);
        let mut c = format!("{{ let mut {o} = cx.buf(); ");
        let parts: Vec<Result<&'p str, &'p Expr>> = match &e.k {
            E::Str(parts) => parts.iter().map(|p| match p {
                Part::Lit(l) => Ok(l.as_str()),
                Part::Ex(x) => Err(x),
            }).collect(),
            _ => vec![Err(e)],
        };
        for p in parts {
            let x = match p {
                Ok(l) => {
                    if !l.bytes().all(|b| matches!(b, b' '..=b'~')) {
                        self.err("OP105", "A header can only have plain letters, digits and signs.", e.s);
                    }
                    _ = write!(c, "{o}.push_str({l:?}); ");
                    continue;
                }
                Err(x) => x,
            };
            let (t, v) = self.expr(x, None);
            if t == Ty::SecretKey {
                safe = true;
                _ = write!(c, "rt::put_key(&mut {o}, {v}); ");
            } else if self.printable(&t, x.s, "a header") {
                let open = matches!(&x.k, E::Field(_, n, _) if server_says(x) && is_open(n));
                safe |= open || t == Ty::Err;
                if !server_says(x) {
                    plain.get_or_insert(x.s);
                }
                _ = write!(c, "{{ let t = {v}; Put::text(&t, &mut {o}); }} ");
            }
        }
        if secret && (!safe || plain.is_some()) {
            self.err("OP302", format!("`{name}` is where a key goes, and only a `SecretKey` stays secret."), plain.unwrap_or(e.s)).help =
                Some("Take it from a setting, like `settings.shop_key`. For one that a service gives, read its answer as a `type` with a SecretKey in it: `type Access { token: SecretKey as \"access_token\" }`.".into());
        }
        c + &format!("rt::done({o}) }}")
    }

    /// `settings.app_key.token({"iss": settings.app_id}, 9)`: who has it can show for so
    /// many minutes that this server says that.
    pub(super) fn signed_token(&mut self, key: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        if m != "token" {
            return None;
        }
        let [Expr { k: E::Map(claims), .. }, minutes] = a else {
            self.err("OP105", "`token` takes what it says, written in place, and for how many minutes it is good, like `settings.app_key.token({\"iss\": settings.app_id}, 9)`.", s);
            self.visit(a);
            return Some((Ty::SecretKey, String::new()));
        };
        let good = match &minutes.k {
            E::Int(n) => Some(*n).filter(|n| (1..=LONGEST_TOKEN).contains(n)),
            _ => None,
        };
        if good.is_none() {
            self.err("OP105", format!("For how many minutes it is good is a number from 1 to {LONGEST_TOKEN}, written in place."), minutes.s).help =
                Some("Make a new token for each call. That costs almost nothing.".into());
        }
        let (o, mut names) = (self.tmp(), HashSet::new());
        let mut c = format!("{{ let mut {o} = cx.buf(); ");
        for (name, value) in claims {
            let n = literal(name).unwrap_or("");
            if n.is_empty() || !n.bytes().all(|b| matches!(b, b'!'..=b'~') && b != b'"' && b != b'\\') {
                self.err("OP105", "The name of what a token says is fixed, like `\"iss\"`.", name.s);
            } else if TIMES.contains(&n) {
                self.err("OP105", format!("`{n}` is written for you."), name.s).help = Some("The number of minutes says how long the token is good.".into());
            } else if !names.insert(n) {
                self.err("OP102", format!("`{n}` is set twice."), name.s);
            }
            let v = self.as_json(value);
            _ = write!(c, "{o}.push_str({:?}); {{ let t = {v}; ToJson::json(&t, &mut {o}, false); }} ", format!("\"{n}\":"));
            _ = write!(c, "{o}.push(','); ");
        }
        Some((Ty::SecretKey, format!("{c}({key}).token(cx, &{o}, {}) }}", good.unwrap_or(1))))
    }
}
