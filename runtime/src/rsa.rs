//! Tokens that are signed with a private key, as a GitHub App needs them: JSON Web
//! Tokens with RS256.
use crate::settings::base64;
use crate::{bad, Bad, Ctx, SecretKey};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{RsaKeyPair, RSA_PKCS1_SHA256};

/// What such a setting is in a test. Then it is a new key that nobody ever sees.
const MADE_UP: &str = "made up for a test";
/// The clock of the other server can be behind ours, by so many seconds.
const BEHIND: i64 = 60;

/// A private key that only the server knows. Like a `SecretKey`, nothing can write it.
#[derive(Clone, Copy)]
pub struct PrivateKey<'a>(&'a RsaKeyPair);

/// Reads the text of a `.pem` file. In a setting there is often no room for its lines,
/// so there they can be written as `\n`, or all of it can be base64. What is wrong never
/// says what is in it.
pub fn in_private_key(s: &str) -> Result<PrivateKey<'static>, Bad> {
    let kept = |k: RsaKeyPair| PrivateKey(Box::leak(Box::new(k)));
    if cfg!(debug_assertions) && s == MADE_UP {
        return RsaKeyPair::generate(KeySize::Rsa2048).map(kept).map_err(|_| bad("cannot be made up"));
    }
    const LIKE: &str = "must be a private RSA key: the whole text of a .pem file, with its lines ended by \\n, or that file as base64 (`base64 -w0 key.pem`)";
    let text = if s.contains("-----BEGIN ") {
        s.replace("\\r", "").replace("\\n", "\n")
    } else {
        let all: String = s.split_ascii_whitespace().collect();
        base64(&all).and_then(|b| String::from_utf8(b).ok()).filter(|t| t.contains("-----BEGIN ")).ok_or_else(|| bad(LIKE))?
    };
    let begin = text.split_once("-----BEGIN ").and_then(|t| t.1.split_once("-----"));
    let (kind, rest) = begin.ok_or_else(|| bad(LIKE))?;
    let old = match kind {
        "RSA PRIVATE KEY" => true,
        "PRIVATE KEY" => false,
        "ENCRYPTED PRIVATE KEY" => return Err(bad("is a key with a password on it. `openssl pkey -in key.pem -out plain.pem` takes that off")),
        "PUBLIC KEY" | "RSA PUBLIC KEY" | "CERTIFICATE" => return Err(bad("is the public part. The private key is in another file")),
        _ => return Err(bad("is another kind of key. It must begin with BEGIN PRIVATE KEY or BEGIN RSA PRIVATE KEY")),
    };
    let (inside, _) = rest.split_once(&format!("-----END {kind}-----")).ok_or_else(|| bad("is cut off: its last line is missing"))?;
    if inside.contains("ENCRYPTED") {
        return Err(bad("is a key with a password on it. `openssl pkey -in key.pem -out plain.pem` takes that off"));
    }
    let der = base64(&inside.split_ascii_whitespace().collect::<String>()).ok_or_else(|| bad("is damaged: what is between its first and last line is not base64"))?;
    let key = if old { RsaKeyPair::from_der(&der) } else { RsaKeyPair::from_pkcs8(&der) };
    key.map(kept).map_err(|_| bad("is damaged, or not an RSA key of 2048 to 8192 bits"))
}

impl PrivateKey<'_> {
    /// `says` is JSON without its braces, and with a `,` after each part.
    pub fn token<'a>(self, cx: &Ctx<'a>, says: &str, minutes: i64) -> SecretKey<'a> {
        SecretKey(cx.arena.alloc_str(&self.signed(says, crate::now().0 / 1_000_000, minutes)))
    }
    fn signed(self, says: &str, now: i64, minutes: i64) -> String {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;
        let mut o = URL_SAFE_NO_PAD.encode("{\"alg\":\"RS256\",\"typ\":\"JWT\"}");
        o.push('.');
        URL_SAFE_NO_PAD.encode_string(format!("{{{says}\"iat\":{},\"exp\":{}}}", now - BEHIND, now + minutes * 60), &mut o);
        let mut signature = vec![0; self.0.public_modulus_len()];
        self.0.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), o.as_bytes(), &mut signature).expect("this key could sign when it was read");
        o.push('.');
        URL_SAFE_NO_PAD.encode_string(&signature, &mut o);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
    use aws_lc_rs::signature::{KeyPair, UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    fn pem(kind: &str, der: &[u8]) -> String {
        let all = STANDARD.encode(der);
        let lines: Vec<_> = all.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).unwrap()).collect();
        format!("-----BEGIN {kind}-----\n{}\n-----END {kind}-----\n", lines.join("\n"))
    }

    #[test]
    fn tokens() {
        let pair = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
        let der: Pkcs8V1Der = pair.as_der().unwrap();
        let der = der.as_ref();
        // Inside of the new form is the old one, after 26 bytes that say what it is.
        let (new, old) = (pem("PRIVATE KEY", der), pem("RSA PRIVATE KEY", &der[26..]));
        let public = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, pair.public_key().as_ref().to_vec());
        for text in [&new, &old] {
            for given in [text.clone(), text.trim().into(), text.replace('\n', "\\n"), text.replace('\n', "\\r\\n"), text.replace('\n', "\r\n"), STANDARD.encode(text), format!("a note\n{text}")] {
                let key = in_private_key(&given).unwrap_or_else(|e| panic!("{e}"));
                let token = key.signed("\"iss\":\"a\\\"b\",", 1_000_000, 9);
                let (what, signature) = token.rsplit_once('.').unwrap();
                public.verify(what.as_bytes(), &base64(signature).unwrap()).unwrap();
                let parts: Vec<_> = what.split('.').map(|p| String::from_utf8(base64(p).unwrap()).unwrap()).collect();
                assert_eq!(parts, ["{\"alg\":\"RS256\",\"typ\":\"JWT\"}", "{\"iss\":\"a\\\"b\",\"iat\":999940,\"exp\":1000540}"]);
                assert!(!token.contains(['=', '+', '/', '\n']));
            }
        }
        let small = "is damaged, or not";
        for (given, want) in [
            ("a key", "must be a private"), (&STANDARD.encode("a key"), "must be a private"), (&new[..200], "is cut off"), (&pem("PUBLIC KEY", der), "is the public part"),
            (&pem("ENCRYPTED PRIVATE KEY", der), "is a key with a password"), (&old.replacen('\n', "\nProc-Type: 4,ENCRYPTED\n", 1), "is a key with a password"), (&pem("EC PRIVATE KEY", der), "is another kind"),
            (&pem("RSA PRIVATE KEY", der), small), (&pem("PRIVATE KEY", &der[26..]), small), (&pem("PRIVATE KEY", &der[..900]), small), (&new.replacen("\nMII", "\n!II", 1), "is damaged: what"),
        ] {
            let why = in_private_key(given).err().unwrap().to_string();
            assert!(why.starts_with(&format!("The input {want}")), "{why}");
        }
        assert!(in_private_key(MADE_UP).is_ok());
    }
}
