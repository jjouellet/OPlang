//! What the server says to a program when it starts: its settings, and keys that
//! only the server knows.
use crate::auth::hex;
use crate::{at, bad, check_len, Bad, Bump, Ctx, Put, Secret};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Read;
use std::sync::OnceLock;

/// How the names of all settings start on the server.
const OURS: &str = "APP_";
/// Most bytes in a file with a key.
const MAX_KEY: u64 = 64 << 10;

/// One setting. It gets its value once, before the first request or test.
pub struct Setting<T>(OnceLock<T>);
impl<T: Copy> Setting<T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Setting(OnceLock::new())
    }
    pub fn get(&self) -> T {
        *self.0.get().expect("no test can use a setting that has no value there")
    }
    /// The same, before it is clear that all of them have a value.
    pub fn find(&self) -> Option<T> {
        self.0.get().copied()
    }
}

/// Fills the settings, and remembers what is wrong with them. None of it says
/// what a value is, because it could be a key in the wrong place.
pub struct Settings {
    /// For text. It stays as long as the program runs.
    pub arena: &'static Bump,
    given: RefCell<BTreeMap<String, OsString>>,
    wrong: RefCell<Vec<String>>,
}
impl Settings {
    pub(crate) fn new(given: impl IntoIterator<Item = (OsString, OsString)>) -> Settings {
        let ours = |(name, value): (OsString, OsString)| Some((name.into_string().ok().filter(|n| n.starts_with(OURS))?, value));
        Settings { arena: Box::leak(Box::default()), given: RefCell::new(given.into_iter().filter_map(ours).collect()), wrong: RefCell::default() }
    }

    /// What the server says, if that is more than nothing.
    fn text(&self, name: &str) -> Result<Option<&'static str>, Bad> {
        let Some(value) = self.given.borrow_mut().remove(name) else { return Ok(None) };
        let text = value.to_str().ok_or_else(|| bad("is not valid text"))?;
        Ok((!text.trim().is_empty()).then(|| &*self.arena.alloc_str(text)))
    }
    fn keep<T>(&self, to: &Setting<T>, value: Result<T, Bad>) {
        match value {
            Ok(v) => _ = to.0.set(v),
            Err(why) => self.wrong.borrow_mut().push(why.to_string()),
        }
    }

    /// A setting without a default has to be given.
    pub fn read<T>(&self, to: &Setting<T>, name: &str, default: Option<T>, read: impl FnOnce(&'static str) -> Result<T, Bad>) {
        let value = self.text(name).and_then(|t| match t {
            Some(t) => read(t),
            None => default.ok_or_else(|| bad("is required")),
        });
        self.keep(to, at(name, value))
    }
    /// A key can also be in a file, where fewer programs can see it.
    pub fn key<T>(&self, to: &Setting<T>, name: &str, read: impl FnOnce(&'static str) -> Result<T, Bad>) {
        self.secret(to, name, "If only this program uses it, `openssl rand -hex 32` makes a good one", read);
    }
    /// The same for a private key, which has several lines there.
    pub fn private_key<T>(&self, to: &Setting<T>, name: &str, read: impl FnOnce(&'static str) -> Result<T, Bad>) {
        self.secret(to, name, "It is the private RSA key that the other service gave you, or that `openssl genrsa 2048` makes", read);
    }
    /// Where the database of another program is. It has a password in it.
    pub fn address<T>(&self, to: &Setting<T>, name: &str, read: impl FnOnce(&'static str) -> Result<T, Bad>) {
        self.secret(to, name, "It says where the database of the other program is: mysql://user:password@host:3306/name", read);
    }
    fn secret<T>(&self, to: &Setting<T>, name: &str, help: &str, read: impl FnOnce(&'static str) -> Result<T, Bad>) {
        let file = format!("{name}_FILE");
        let given = (self.text(name), self.text(&file));
        let find = || match (at(name, given.0)?, at(&file, given.1)?) {
            (Some(_), Some(_)) => at(name, Err(bad(format!("and {file} cannot both be set")))),
            (Some(key), None) => at(name, read(key)),
            (None, Some(path)) => at(&format!("The key in {file}"), read(at(&file, self.file(path))?)),
            (None, None) => at(name, Err(bad(format!("is required. {help}")))),
        };
        self.keep(to, find())
    }
    fn file(&self, path: &str) -> Result<&'static str, Bad> {
        let mut text = String::new();
        let read = std::fs::File::open(path).and_then(|f| f.take(MAX_KEY + 1).read_to_string(&mut text));
        read.map_err(|e| bad(format!("cannot be read: {e}")))?;
        if text.len() as u64 > MAX_KEY {
            return Err(bad("is too large for a key"));
        }
        // Most editors end the last line too, and some begin with a mark that nobody sees.
        let line = text.trim_start_matches('\u{feff}');
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() { Err(bad("is empty")) } else { Ok(self.arena.alloc_str(line)) }
    }

    /// Everything that is wrong, at once.
    pub(crate) fn done(self) -> Result<(), String> {
        for name in self.given.into_inner().keys() {
            log!("[note] {name} is set, but this program has no such setting.");
        }
        let wrong = self.wrong.into_inner();
        if wrong.is_empty() { Ok(()) } else { Err(format!("some settings are missing or wrong:\n  {}", wrong.join("\n  "))) }
    }
}

/// A key that only the server knows. Deliberately has no Debug, Display, Put or
/// ToJson, so nothing can write it anywhere.
#[derive(Clone, Copy)]
pub struct SecretKey<'a>(pub(crate) &'a str);

pub fn in_key(s: &str) -> Result<SecretKey<'_>, Bad> {
    // With something in it that nobody sees, it would never fit, and nobody would know why.
    if s.trim() == s && s.bytes().all(|b| matches!(b, b' '..=b'~')) { Ok(SecretKey(s)) } else { Err(bad("must be one line of plain letters, digits and signs, without spaces around it")) }
}
pub fn check_key(k: SecretKey, min: i64, max: i64) -> Result<(), Bad> {
    check_len(k.0, min, max)
}
impl SecretKey<'_> {
    /// Whether a visitor sent this key.
    pub fn equals(self, given: Secret) -> bool {
        same(self.0, given.0)
    }
}

/// Writes a key into a header of a service, or into the environment of a program. The
/// only place where one goes out.
#[cfg(any(feature = "outside", feature = "programs"))]
pub fn put_key(o: &mut crate::Buf, k: SecretKey) {
    o.push_str(k.0)
}

fn mac(key: &str) -> Hmac<Sha256> {
    Hmac::new_from_slice(key.as_bytes()).expect("a key can have any length")
}
/// The signature of all these pieces, one after the other, as other services
/// make it.
pub(crate) fn mac_of(key: &[u8], pieces: &[&[u8]]) -> [u8; 32] {
    let start = Hmac::<Sha256>::new_from_slice(key).expect("a key can have any length");
    pieces.iter().fold(start, |m, p| m.chain_update(p)).finalize().into_bytes().into()
}
/// Whether two signatures are the same, in constant time.
pub(crate) fn same_mac(want: &[u8; 32], given: &[u8]) -> bool {
    let of = |s: &[u8]| mac("").chain_update(s).finalize();
    of(want) == of(given)
}
/// Reads base64, in either alphabet.
pub(crate) fn base64(s: &str) -> Option<Vec<u8>> {
    use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
    use base64::Engine;
    let s = s.trim_end_matches('=');
    STANDARD_NO_PAD.decode(s).or_else(|_| URL_SAFE_NO_PAD.decode(s)).ok()
}
/// Compares two texts. How long that takes says nothing about where they differ.
fn same(a: &str, b: &str) -> bool {
    let of = |s: &str| mac("").chain_update(s).finalize();
    of(a) == of(b)
}

/// What is signed. Every piece goes in with its length, and with whether it is
/// fixed. So no value can pass for other words, or for a part of its neighbour.
pub struct Signed(Hmac<Sha256>);
impl Signed {
    /// Not with the key itself, but with one that is made from it. The program may
    /// use the same setting for `signed_by`, and what someone gets signed here
    /// must not be good for that.
    pub fn new(key: SecretKey) -> Self {
        let own = mac_of(key.0.as_bytes(), &[b"OPlang sign"]);
        Signed(Hmac::new_from_slice(&own).expect("a key can have any length"))
    }
    fn piece(self, kind: u8, s: &str) -> Self {
        Signed(self.0.chain_update([kind]).chain_update((s.len() as u64).to_be_bytes()).chain_update(s))
    }
    pub fn words(self, s: &str) -> Self {
        self.piece(0, s)
    }
    pub fn value(self, cx: &Ctx, v: impl Put) -> Self {
        let mut o = cx.buf();
        v.text(&mut o);
        self.piece(1, &o)
    }
    pub fn sign<'a>(self, cx: &Ctx<'a>) -> &'a str {
        cx.arena.alloc_str(&hex(&self.0.finalize().into_bytes()))
    }
    /// How long this takes says nothing about where a signature is wrong.
    pub fn verify(self, signature: &str) -> bool {
        unhex(signature).is_some_and(|s| self.0.verify_slice(&s).is_ok())
    }
}
/// Reads what `sign` wrote. There is only one way to write a signature, so that
/// nobody can make a second one that is also good.
pub(crate) fn unhex(s: &str) -> Option<[u8; 32]> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let (s, mut out): (&[u8; 64], _) = (s.as_bytes().try_into().ok()?, [0; 32]);
    for (o, [a, b]) in out.iter_mut().zip(s.as_chunks().0) {
        *o = digit(*a)? << 4 | digit(*b)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{in_int, in_text, testing};

    fn server(all: &[(&str, &str)]) -> Settings {
        Settings::new(all.iter().map(|(n, v)| (n.into(), v.into())))
    }

    #[test]
    fn settings() {
        let (name, size, note, key) = (Setting::new(), Setting::new(), Setting::new(), Setting::new());
        let fill = |all: &[(&str, &str)]| {
            let s = server(all);
            s.read(&name, "APP_NAME", Some("shop"), in_text);
            s.read(&size, "APP_SIZE", None, in_int);
            s.read(&note, "APP_NOTE", Some(None), |t| in_text(t).map(Some));
            s.key(&key, "APP_KEY", |t| in_key(t).and_then(|k| check_key(k, 16, 40).map(|_| k)));
            s.done()
        };
        let far = Setting::<SecretKey>::new();
        let s = Settings::new([]);
        s.address(&far, "APP_SHOP_DB", in_key);
        assert_eq!(s.done().unwrap_err(), "some settings are missing or wrong:\n  APP_SHOP_DB is required. It says where the database of the other program is: mysql://user:password@host:3306/name.");
        // `NAME` belongs to someone else.
        let said = fill(&[("NAME", "laptop"), ("APP_NAME", " "), ("APP_KEY", "a secret of few")]).unwrap_err();
        assert_eq!(said, "some settings are missing or wrong:\n  APP_SIZE is required.\n  APP_KEY must be at least 16 characters.");
        assert_eq!((name.get(), note.get()), ("shop", None));
        assert_eq!(fill(&[("APP_SIZE", "x"), ("APP_KEY", "a key\nof two lines")]).unwrap_err().lines().skip(1).collect::<Vec<_>>(), ["  APP_SIZE must be a whole number.", "  APP_KEY must be one line of plain letters, digits and signs, without spaces around it."]);

        let path = std::env::temp_dir().join(format!("oplang-key-{}", std::process::id()));
        let file = path.to_str().unwrap();
        for (text, want) in [("a key from a file\r\n", Ok(())), ("\u{feff}a key from a file", Ok(())), ("a key\u{200b} from a file", Err("The key in APP_KEY_FILE must be one line of plain letters, digits and signs, without spaces around it")), ("too short\n", Err("The key in APP_KEY_FILE must be at least 16 characters")), ("\n", Err("APP_KEY_FILE is empty")), (&"x".repeat(70_000), Err("APP_KEY_FILE is too large for a key"))] {
            std::fs::write(&path, text).unwrap();
            let got = fill(&[("APP_SIZE", "5"), ("APP_KEY_FILE", file)]);
            assert_eq!(got, want.map_err(|w| format!("some settings are missing or wrong:\n  {w}.")));
        }
        std::fs::remove_file(&path).unwrap();
        assert!(key.get().equals(Secret("a key from a file")) && size.get() == 5);
        for (all, want) in [([("APP_KEY_FILE", file), ("APP_SIZE", "5")], "APP_KEY_FILE cannot be read: No such file or directory"), ([("APP_KEY_FILE", file), ("APP_KEY", "x")], "APP_KEY and APP_KEY_FILE cannot both be set.")] {
            assert!(fill(&all).unwrap_err().contains(want));
        }
    }

    #[test]
    fn signatures() {
        testing(|cx| {
            let key = |k: &'static str| in_key(k).unwrap();
            let ours = || Signed::new(key("0123456789abcdef0123456789abcdef"));
            // Made with Python. If this changes, all links that people have stop working.
            let sig = ours().words("unsubscribe ").value(cx, 7).sign(cx);
            assert_eq!(sig, "c1c4e4e12305bf198f93e8b3a78c4f24fa7837b9bd21786d73c1588a0a652b56");
            // The same with the key itself is what `signed_by` would accept.
            assert_eq!(hex(&mac_of(b"0123456789abcdef0123456789abcdef", &[b"\0\0\0\0\0\0\0\0\x0cunsubscribe \x01\0\0\0\0\0\0\0\x017"])), "8047718e6389c9ec60fb7e281c9c2a2e66f1014659293458b71d4b5b2c0e07ff");
            let check = |s: Signed| s.verify(sig);
            assert!(check(ours().words("unsubscribe ").value(cx, "7")));
            for other in [
                Signed::new(key("0123456789abcdef0123456789abcdeF")).words("unsubscribe ").value(cx, 7),
                ours().words("unsubscribe ").value(cx, 8), ours().words("unsubscribe 7"), ours().value(cx, "unsubscribe ").value(cx, 7),
                ours().words("unsubscribe").value(cx, " 7"), ours().words("unsubscribe ").value(cx, 7).words(""), ours().words("unsubscribe ").words("7"),
            ] {
                assert!(!check(other));
            }
            let upper = sig.to_uppercase();
            // Another digit in each place, the same text twice, and an odd length.
            let changed: Vec<String> = (0..64).map(|n| format!("{}{}{}", &sig[..n], if &sig[n..=n] == "0" { "1" } else { "0" }, &sig[n + 1..])).collect();
            for wrong in ["", &sig[..62], &sig[..63], &upper, &format!("{sig}0"), &format!("{sig}00"), &format!("{sig}{sig}"), &format!(" {sig}"), &format!("{}\n", &sig[..63]), &format!("{}\u{e9}", &sig[..62])].into_iter().chain(changed.iter().map(|s| s.as_str())) {
                assert!(!ours().words("unsubscribe ").value(cx, 7).verify(wrong));
            }
            assert!(!key("a key").equals(Secret("a key\0")) && !key("a key").equals(Secret("")) && key("a key").equals(Secret("a key")));
        });
    }
}
