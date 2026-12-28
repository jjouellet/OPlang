//! How passwords are kept, and checking one. This program makes argon2id hashes.
//! Another one that has the same accounts can use bcrypt, or PBKDF2 the way Django
//! does, and then it has to be able to read those that this one makes.
use crate::auth::{first_time, random};
use crate::limits::{lock, share, Place, Places};
use crate::{Ctx, Stop};
use argon2::password_hash::{Output, ParamsString, PasswordHash, SaltString};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use base64::alphabet::BCRYPT;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::engine::DecodePaddingMode::RequireNone;
use base64::Engine;
use std::hint::black_box;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How the password of an account starts that has none. Nothing fits it. Django
/// writes them like this too.
pub(crate) const NO_PASSWORD: char = '!';

/// How new ones are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Argon2,
    Bcrypt,
    Pbkdf2,
}
impl Kept {
    /// The type of a column that has them.
    pub(crate) fn says(self) -> &'static str {
        match self {
            Kept::Argon2 => "Password",
            Kept::Bcrypt => "Password bcrypt",
            Kept::Pbkdf2 => "Password pbkdf2",
        }
    }
    /// The way of one that is stored, if that is any of these.
    pub(crate) fn of(stored: &str) -> Option<Kept> {
        let starts = |all: &[&str]| all.iter().any(|s| stored.starts_with(s));
        match () {
            _ if starts(&["$argon2"]) => Some(Kept::Argon2),
            _ if starts(&["$2a$", "$2b$", "$2y$"]) => Some(Kept::Bcrypt),
            _ if starts(&["pbkdf2_sha256$"]) => Some(Kept::Pbkdf2),
            _ => None,
        }
    }
    /// Whether this program has what it takes to check those.
    pub(crate) fn known(self) -> bool {
        match self {
            Kept::Argon2 => true,
            Kept::Bcrypt => cfg!(feature = "bcrypt"),
            Kept::Pbkdf2 => cfg!(feature = "pbkdf2"),
        }
    }
}

/// Hashing is slow and memory-hungry on purpose, so cap how much runs at once:
/// half of the processors and an eighth of the memory.
static SLOTS: LazyLock<usize> = LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    n.div_ceil(2).min(share(8) / (Params::DEFAULT_M_COST as usize * 1024)).max(1)
});
static HASHING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(*SLOTS)));
/// Working memory (19 MB each), reused. Never more than there are slots.
static MEMORY: Mutex<Vec<Vec<Block>>> = Mutex::new(Vec::new());
/// What checking one stored password may take at most, in KiB. Ours take 19 MB
/// and 2 rounds. Other programs write hashes that ask for more: many for 64 MB
/// and 3 or 4 rounds, some for 100 MB. Whoever can write a hash into the table
/// could also ask for all the memory there is, or for hours of work.
const MOST_MEMORY: u32 = 128 * 1024;
/// Memory times rounds, which is what the time goes by: 13 times ours.
const MOST_WORK: u64 = MOST_MEMORY as u64 * 4;
/// The same for the two others, where one more of the cost takes twice as long. Most
/// programs use 10 to 12, and Django 1,200,000 rounds with a little more each year.
const MOST_COST: u32 = 14;
const MOST_ROUNDS: u32 = 5_000_000;
/// The most memory for one password on this server, in KiB: a quarter of what
/// it may use, and at least what our own hashes take.
fn most_memory() -> u32 {
    u32::try_from(share(4) / 1024).unwrap_or(u32::MAX).clamp(Params::DEFAULT_M_COST, MOST_MEMORY)
}
fn slots_of(memory: u32) -> u32 {
    memory.div_ceil(Params::DEFAULT_M_COST).clamp(1, *SLOTS as u32)
}

/// How many may wait for each slot: a few seconds of hashing. Beyond that it is
/// better to say so at once than to let everyone wait.
const LINE: usize = 100;
/// Who is waiting.
static WAITING: Places = LazyLock::new(Default::default);

/// Runs a hash on a thread of its own.
pub(crate) async fn blocking<T: Send + 'static>(slot: OwnedSemaphorePermit, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Stop> {
    let work = move || {
        // The slot belongs to the work, not the request: if the client hangs
        // up, the hash still runs to its end and has to be counted until then.
        let _slot = slot;
        f()
    };
    tokio::task::spawn_blocking(work).await.map_err(|_| Stop::Internal("password task failed".into()))
}
impl Ctx<'_> {
    /// Waits until it is this request's turn to hash.
    pub(crate) async fn turn(&self) -> Result<OwnedSemaphorePermit, Stop> {
        // One for each 19 MB, and all of them if there are fewer.
        let slots = lock(&USUAL).argon2.map_or(1, |(memory, ..)| slots_of(memory));
        if let Ok(slot) = HASHING.clone().try_acquire_many_owned(slots) {
            return Ok(slot);
        }
        let place = Place::take(&WAITING, self.req.visitor(), 1, LINE * *SLOTS);
        if place.is_none() {
            self.busy()?;
        }
        self.step_aside().or_else(|_| self.busy())?;
        HASHING.clone().acquire_many_owned(slots).await.map_err(|_| Stop::Busy)
    }
}

fn argon2(a: Algorithm, v: Version, params: Params, password: &str, salt: &[u8], out: &mut [u8]) -> Option<()> {
    // Only memory of our own size is kept for the next one.
    let (blocks, ours) = (params.block_count(), Params::DEFAULT_M_COST as usize);
    let mut memory = if blocks <= ours { lock(&MEMORY).pop().unwrap_or_default() } else { Vec::new() };
    memory.resize(blocks, Block::default());
    let done = Argon2::new(a, v, params).hash_password_into_with_memory(password.as_bytes(), salt, out, &mut memory[..]);
    if blocks <= ours {
        lock(&MEMORY).push(memory);
    }
    done.ok()
}
/// It goes by the first 72 bytes, with a zero after fewer.
#[cfg(feature = "bcrypt")]
fn bcrypt(cost: u32, salt: [u8; 16], password: &str) -> Option<[u8; 23]> {
    let mut key = password.as_bytes()[..password.len().min(LONGEST)].to_vec();
    key.push(0);
    key.truncate(LONGEST);
    bcrypt::bcrypt(cost, salt, &key)[..23].try_into().ok()
}
#[cfg(not(feature = "bcrypt"))]
fn bcrypt(_: u32, _: [u8; 16], _: &str) -> Option<[u8; 23]> {
    None
}
#[cfg(feature = "pbkdf2")]
fn pbkdf2(rounds: u32, salt: &str, password: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    aws_lc_rs::pbkdf2::derive(aws_lc_rs::pbkdf2::PBKDF2_HMAC_SHA256, rounds.try_into().ok()?, salt.as_bytes(), password.as_bytes(), &mut out);
    Some(out)
}
#[cfg(not(feature = "pbkdf2"))]
fn pbkdf2(_: u32, _: &str, _: &str) -> Option<[u8; 32]> {
    None
}

/// The letters that bcrypt writes bytes with. Some programs leave something in the
/// bits that are left over.
const LETTERS: GeneralPurpose = GeneralPurpose::new(&BCRYPT, GeneralPurposeConfig::new().with_encode_padding(false).with_decode_padding_mode(RequireNone).with_decode_allow_trailing_bits(true));
/// Bcrypt does nothing with what comes after so many bytes.
const LONGEST: usize = 72;

/// One that is stored, taken apart.
enum Stored<'h> {
    Argon2(Box<PasswordHash<'h>>, Params),
    Bcrypt { letter: char, cost: u32, salt: [u8; 16], hash: [u8; 23] },
    Pbkdf2 { rounds: u32, salt: &'h str, hash: [u8; 32] },
}
impl<'h> Stored<'h> {
    /// Otherwise what is wrong with it, for the log, or nothing for an account that
    /// has no password.
    fn read(stored: &'h str) -> Result<Self, String> {
        let strange = || "it is not kept in a way that this program knows".to_string();
        let much = |what: String| format!("it was stored by another program, and checking it would take more than is allowed here ({what})");
        if stored.is_empty() || stored.starts_with(NO_PASSWORD) {
            return Err(String::new());
        }
        let kept = Kept::of(stored).ok_or_else(strange)?;
        if !kept.known() {
            return Err(format!("it was stored by another program, and the type of that column has to say how: `{}`", kept.says()));
        }
        match kept {
            Kept::Argon2 => {
                let h = PasswordHash::new(stored).map_err(|_| strange())?;
                let p = Params::try_from(&h).map_err(|_| strange())?;
                if p.m_cost() > most_memory() || work(&p) > MOST_WORK {
                    return Err(much(format!("memory: {} of at most {} MB, rounds: {}, memory times rounds: at most {} MB", p.m_cost() / 1024, most_memory() / 1024, p.t_cost(), MOST_WORK / 1024)));
                }
                Ok(Stored::Argon2(Box::new(h), p))
            }
            Kept::Bcrypt => {
                let parts = || {
                    let (cost, rest) = stored.get(4..)?.split_once('$')?;
                    let (salt, hash) = (LETTERS.decode(rest.get(..22)?).ok()?, LETTERS.decode(rest.get(22..)?).ok()?);
                    let letter = char::from(stored.as_bytes()[2]);
                    Some((letter, cost.parse().ok().filter(|c| (4..32).contains(c))?, salt.try_into().ok()?, hash.try_into().ok()?))
                };
                let (letter, cost, salt, hash) = parts().ok_or_else(strange)?;
                if cost > MOST_COST {
                    return Err(much(format!("bcrypt with cost {cost} of at most {MOST_COST}")));
                }
                Ok(Stored::Bcrypt { letter, cost, salt, hash })
            }
            Kept::Pbkdf2 => {
                let parts = || {
                    let mut parts = stored.split('$').skip(1);
                    let (rounds, salt, hash) = (parts.next()?.parse().ok().filter(|n| *n > 0)?, parts.next()?, STANDARD.decode(parts.next()?).ok()?);
                    parts.next().is_none().then_some((rounds, salt, hash.try_into().ok()?))
                };
                let (rounds, salt, hash) = parts().ok_or_else(strange)?;
                if rounds > MOST_ROUNDS {
                    return Err(much(format!("PBKDF2 with {rounds} rounds of at most {MOST_ROUNDS}")));
                }
                Ok(Stored::Pbkdf2 { rounds, salt, hash })
            }
        }
    }
    fn fits(&self, given: &str) -> Option<bool> {
        Some(match self {
            Stored::Argon2(h, params) => {
                let version = h.version.map_or(Ok(Version::V0x13), Version::try_from).ok()?;
                let mut salt = [0; 64];
                let (salt, want) = (h.salt?.decode_b64(&mut salt).ok()?, h.hash?);
                let mut out = vec![0; want.len()];
                argon2(Algorithm::try_from(h.algorithm).ok()?, version, params.clone(), given, salt, &mut out)?;
                same(&out, want.as_bytes())
            }
            Stored::Bcrypt { cost, salt, hash, .. } => same(&bcrypt(*cost, *salt, given)?, hash),
            Stored::Pbkdf2 { rounds, salt, hash } => same(&pbkdf2(*rounds, salt, given)?, hash),
        })
    }
}
/// Takes as long wherever the first difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    Output::new(a).is_ok_and(|a| Output::new(b).is_ok_and(|b| a == b))
}
fn work(p: &Params) -> u64 {
    u64::from(p.m_cost()) * u64::from(p.t_cost())
}

/// What the passwords here ask for: for each way of keeping them, the most of any
/// that was seen. Every try takes as long as all of that, because the time would
/// say otherwise who has an account, or an old password. New ones are made like it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Usual {
    /// Memory in KiB, rounds and lanes.
    argon2: Option<(u32, u32, u32)>,
    /// The cost, and the letter that this program writes after `$2`. PHP only takes
    /// a `y`, and others only an `a` or a `b`.
    bcrypt: Option<(u32, char)>,
    pbkdf2: Option<u32>,
}
static USUAL: Mutex<Usual> = Mutex::new(Usual::NOTHING);
impl Usual {
    const NOTHING: Self = Usual { argon2: None, bcrypt: None, pbkdf2: None };
    fn see(&mut self, stored: &Stored) {
        match stored {
            Stored::Argon2(_, p) => self.at_least(p),
            Stored::Bcrypt { cost, letter, .. } if self.bcrypt.is_none_or(|(most, _)| most < *cost) => self.bcrypt = Some((*cost, *letter)),
            Stored::Bcrypt { .. } => {}
            Stored::Pbkdf2 { rounds, .. } => self.pbkdf2 = self.pbkdf2.max(Some(*rounds)),
        }
    }
    fn at_least(&mut self, p: &Params) {
        if self.argon2.is_none_or(|(memory, rounds, _)| u64::from(memory) * u64::from(rounds) < work(p)) {
            self.argon2 = Some((p.m_cost(), p.t_cost(), p.p_cost()));
        }
    }
    /// Adds what new ones take, which is never less than what is safe now.
    fn makes(&mut self, new: Kept) {
        match new {
            Kept::Argon2 => self.at_least(&Params::default()),
            Kept::Bcrypt => self.bcrypt = Some(self.bcrypt.map_or((12, 'b'), |(cost, letter)| (cost.max(10), letter))),
            Kept::Pbkdf2 => self.pbkdf2 = Some(self.pbkdf2.map_or(1_200_000, |rounds| rounds.max(600_000))),
        }
    }
    /// What is left of that after one password was checked, or all of it: memory,
    /// rounds and lanes, costs one after the other, and rounds.
    fn left(&self, done: Option<&Stored>) -> ((u32, u32, u32), Range<u32>, u32) {
        let argon2 = match (self.argon2.unwrap_or_default(), done) {
            ((memory, rounds, _), Some(Stored::Argon2(_, p))) => {
                let left = (u64::from(memory) * u64::from(rounds)).saturating_sub(work(p));
                (p.m_cost(), left.div_ceil(u64::from(p.m_cost())) as u32, p.p_cost())
            }
            (all, _) => all,
        };
        // Each cost takes twice as long as the one before it. So those from this one
        // on, up to the last, are together as much as the last less this one.
        let costs = match (self.bcrypt, done) {
            (Some((most, _)), Some(Stored::Bcrypt { cost, .. })) => *cost..most,
            (Some((most, _)), _) => most..most + 1,
            (None, _) => 0..0,
        };
        let done = if let Some(Stored::Pbkdf2 { rounds, .. }) = done { *rounds } else { 0 };
        (argon2, costs, self.pbkdf2.unwrap_or(0).saturating_sub(done))
    }
    fn rest(&self, done: Option<&Stored>, given: &str) {
        let ((memory, rounds, lanes), costs, more) = self.left(done);
        // Without any rounds, these are no parameters.
        if let Ok(p) = Params::new(memory, rounds, lanes, None) {
            let mut out = [0; Params::DEFAULT_OUTPUT_LEN];
            black_box(argon2(Algorithm::Argon2id, Version::V0x13, p, given, &[0; 16], &mut out));
            black_box(out);
        }
        costs.for_each(|cost| _ = black_box(bcrypt(cost, [0; 16], given)));
        black_box(pbkdf2(more, "", given));
    }
}

/// Looks at some that are stored, and gets ready to make new ones. The first try
/// after this takes as long as the rest.
pub(crate) fn prepare(new: Kept, some: &[String]) {
    let mut usual = Usual::NOTHING;
    some.iter().filter_map(|s| Stored::read(s).ok()).for_each(|s| usual.see(&s));
    usual.makes(new);
    *lock(&USUAL) = usual;
    check("", None);
}
/// Whether that can be checked. If not, it is treated like no account: the same
/// work, and the same answer. The log says why, at most once in 5 minutes.
pub(crate) fn readable(stored: &str) -> bool {
    match Stored::read(stored) {
        Ok(s) => lock(&USUAL).see(&s),
        Err(why) => {
            if !why.is_empty() && first_time(("password", &why)) {
                log!("[login] the password of an account never matches, until the account gets a new one: {why}.");
            }
            return false;
        }
    }
    true
}
/// Whether this is the password of the account. Without an account, or with one that
/// asks for less than others do, it takes just as long.
pub(crate) fn check(given: &str, stored: Option<&str>) -> bool {
    let (usual, stored) = (*lock(&USUAL), stored.and_then(|s| Stored::read(s).ok()));
    let good = stored.as_ref().and_then(|s| s.fits(given)) == Some(true);
    usual.rest(stored.as_ref(), given);
    good
}
pub(crate) fn make(given: &str, new: Kept) -> Option<String> {
    let mut usual = *lock(&USUAL);
    usual.makes(new);
    let raw = random::<16>();
    Some(match new {
        Kept::Argon2 => {
            let (little, rounds, lanes) = usual.argon2?;
            // Many rounds with little memory take as long here, but whoever guesses with a
            // lot of small processors has it much easier. So it gets as much work, and
            // never less memory than is safe now.
            let memory = little.max(Params::DEFAULT_M_COST);
            let rounds = (u64::from(little) * u64::from(rounds)).div_ceil(u64::from(memory)) as u32;
            let params = Params::new(memory, rounds, lanes, None).ok()?;
            let salt = SaltString::encode_b64(&raw).ok()?;
            let mut out = [0; Params::DEFAULT_OUTPUT_LEN];
            argon2(Algorithm::Argon2id, Version::V0x13, params.clone(), given, &raw, &mut out)?;
            let hash = PasswordHash {
                algorithm: Algorithm::Argon2id.ident(),
                version: Some(Version::V0x13.into()),
                params: ParamsString::try_from(&params).ok()?,
                salt: Some(salt.as_salt()),
                hash: Some(Output::new(&out).ok()?),
            };
            hash.to_string()
        }
        Kept::Bcrypt => {
            let (cost, letter) = usual.bcrypt?;
            format!("$2{letter}${cost:02}${}{}", LETTERS.encode(raw), LETTERS.encode(bcrypt(cost, raw, given)?))
        }
        Kept::Pbkdf2 => {
            let (rounds, salt) = (usual.pbkdf2?, crate::auth::hex(&raw));
            format!("pbkdf2_sha256${rounds}${salt}${}", STANDARD.encode(pbkdf2(rounds, &salt, given)?))
        }
    })
}
/// Whether bcrypt would leave some of it out.
pub(crate) fn too_long(given: &str, new: Kept) -> bool {
    new == Kept::Bcrypt && given.len() > LONGEST
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What another program stores for a password.
    fn stored(memory: u32, rounds: u32, lanes: u32, password: &str) -> String {
        let (params, raw, mut out) = (Params::new(memory, rounds, lanes, None).unwrap(), *b"0123456789abcdef", [0; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params.clone()).hash_password_into(password.as_bytes(), &raw, &mut out).unwrap();
        let salt = SaltString::encode_b64(&raw).unwrap();
        let hash = PasswordHash {
            algorithm: Algorithm::Argon2id.ident(),
            version: Some(Version::V0x13.into()),
            params: ParamsString::try_from(&params).unwrap(),
            salt: Some(salt.as_salt()),
            hash: Some(Output::new(&out).unwrap()),
        };
        hash.to_string()
    }
    fn asks_for(memory: u32, rounds: u32) -> String {
        format!("$argon2id$v=19$m={memory},t={rounds},p=1$c29tZXNhbHRzb21lc2FsdA${}", "A".repeat(43))
    }
    fn matches(given: &str, stored: &str) -> Option<bool> {
        Stored::read(stored).ok()?.fits(given)
    }

    #[test]
    fn hashes_from_other_programs() {
        // Other numbers than ours: less memory, more rounds, several lanes.
        let other = stored(8 * 1024, 3, 4, "correct horse");
        assert_eq!((matches("correct horse", &other), matches("wrong", &other)), (Some(true), Some(false)));
        // What PHP writes takes the place of four of ours, or all there are.
        assert_eq!((slots_of(64 * 1024), slots_of(8), slots_of(Params::DEFAULT_M_COST + 1)), (4.min(*SLOTS as u32), 1, 2.min(*SLOTS as u32)));
        // Nobody gets all the memory, or hours of work. Nothing is worked out for these.
        for (memory, rounds) in [(MOST_MEMORY + 1, 1), (4 << 20, 1), (Params::DEFAULT_M_COST, 4_000_000), (MOST_MEMORY, 5), (8, u32::MAX)] {
            let why = Stored::read(&asks_for(memory, rounds)).err().unwrap();
            assert!(why.contains("more than is allowed here (memory: "), "{memory} {rounds}: {why}");
        }
        // Not a hash at all, or no password.
        let why = |s: &str| Stored::read(s).err();
        assert!(["x", "$2x$05$abc", "$argon2id$x", "5f4dcc3b5aa765d61d8327deb882cf99"].iter().all(|s| why(s).unwrap().contains("not kept in a way")));
        assert_eq!((why(""), why("!abc")), (Some(String::new()), Some(String::new())));
    }

    /// From the tests of jBCrypt, and what Postgres and Python make of them.
    #[cfg(all(feature = "bcrypt", feature = "pbkdf2"))]
    #[test]
    fn hashes_of_other_kinds() {
        const HASH: &str = "YywoEuRtRgQQK6dhjp1tfS+BKPYma0oDJk0qBGC33LM=";
        for (password, stored) in [
            ("abc", "$2a$06$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0i"),
            ("", "$2a$06$DCq7YPn5Rq63x1Lad4cll.TV4S6ytwfsfvkgY8jIucDrjc8deX1s."),
            ("rasmuslerdorf", "$2y$07$BCryptRequires22Chrcte/VlQH0piJtjXl.0t1XkA8pw9dMXTpOq"),
            // The last letter of the salt says more than fits in it.
            ("correct horse é", "$2b$06$abcdefghijklmnopqrstuvweFluOTZuQ0Boo1w.y.les8URrwaTdW"),
            ("password", &format!("pbkdf2_sha256$1000$salt${HASH}")),
        ] {
            assert_eq!((matches(password, stored), matches("wrong", stored)), (Some(true), Some(false)), "{stored}");
        }
        // Whatever is made can be read, and is like what is there.
        for (new, like, start) in [
            (Kept::Bcrypt, "$2y$11$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0i", "$2y$11$"),
            (Kept::Bcrypt, "$2a$05$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0i", "$2a$10$"),
            (Kept::Pbkdf2, &format!("pbkdf2_sha256$700000$salt${HASH}"), "pbkdf2_sha256$700000$"),
            (Kept::Argon2, &asks_for(Params::DEFAULT_M_COST, 3), "$argon2id$v=19$m=19456,t=3,p=1$"),
            // As much work, but not with so little memory.
            (Kept::Argon2, &asks_for(1024, 60), "$argon2id$v=19$m=19456,t=4,p=1$"),
        ] {
            let mut usual = Usual::NOTHING;
            usual.see(&Stored::read(like).ok().unwrap());
            usual.makes(new);
            let before = std::mem::replace(&mut *lock(&USUAL), usual);
            let made = make("correct horse", new).unwrap();
            *lock(&USUAL) = before;
            assert!(made.starts_with(start), "{made}");
            assert_eq!((matches("correct horse", &made), matches("correct horsf", &made)), (Some(true), Some(false)), "{made}");
        }
        // Only the first 72 bytes count when one is checked, so none longer is made.
        let long = "é".repeat(36);
        let made = make(&long, Kept::Bcrypt).unwrap();
        assert_eq!((matches(&format!("{long}x"), &made), too_long(&long, Kept::Bcrypt), too_long(&format!("{long}x"), Kept::Bcrypt)), (Some(true), false, true));
        for much in ["$2b$15$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0i", &format!("pbkdf2_sha256$5000001$salt${HASH}")] {
            assert!(Stored::read(much).err().unwrap().contains("more than is allowed"), "{much}");
        }
        for none in ["$2b$03$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0i", "$2b$06$If6bvum7DFjUnE9p2uDeDu0YHzrHM6tf.iqN8.yx.jNN1ILEf7h0", "$2b$06$é", &format!("pbkdf2_sha256$0$salt${HASH}"), "pbkdf2_sha256$1$salt"] {
            assert!(Stored::read(none).err().unwrap().contains("not kept in a way"), "{none}");
        }
    }

    /// An old password that is quicker to check, or no account at all, takes as much
    /// work as the hardest one that is there.
    #[test]
    fn all_take_as_long() {
        let work_of = |usual: &Usual, stored: Option<&Stored>| {
            let (argon2, bcrypt, pbkdf2) = match stored {
                Some(Stored::Argon2(_, p)) => (work(p), 0, 0),
                Some(Stored::Bcrypt { cost, .. }) => (0, 1u64 << cost, 0),
                Some(Stored::Pbkdf2 { rounds, .. }) => (0, 0, *rounds),
                None => (0, 0, 0),
            };
            let ((memory, rounds, _), costs, more) = usual.left(stored);
            (argon2 + u64::from(memory) * u64::from(rounds), bcrypt + costs.map(|c| 1u64 << c).sum::<u64>(), pbkdf2 + more)
        };
        let bcrypt = |cost| Stored::Bcrypt { letter: 'b', cost, salt: [0; 16], hash: [0; 23] };
        let [weak, strong] = [stored(8 * 1024, 1, 1, "x"), stored(16 * 1024, 4, 1, "x")];
        let all = [bcrypt(4), bcrypt(9), bcrypt(12), Stored::Pbkdf2 { rounds: 1000, salt: "", hash: [0; 32] }, Stored::Pbkdf2 { rounds: 70_000, salt: "", hash: [0; 32] }, Stored::read(&weak).ok().unwrap(), Stored::read(&strong).ok().unwrap()];
        let mut usual = Usual::NOTHING;
        all.iter().for_each(|s| usual.see(s));
        assert_eq!(usual, Usual { argon2: Some((16 * 1024, 4, 1)), bcrypt: Some((12, 'b')), pbkdf2: Some(70_000) });
        let none = work_of(&usual, None);
        assert_eq!(none, (64 * 1024, 4096, 70_000));
        all.iter().for_each(|s| assert_eq!(work_of(&usual, Some(s)), none));
    }
}
