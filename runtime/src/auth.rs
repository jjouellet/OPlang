//! Passwords and sessions.
use crate::limits::{lock, share, Place, Places};
use crate::{Bump, Col, Column, Ctx, FromRow, Password, Query, Secret, Stop, Table};
use argon2::password_hash::{Output, ParamsString, PasswordHash, SaltString};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(crate) const COOKIE: &str = "__Host-session";
const SESSION_DAYS: i64 = 30;
/// How long a token may work, in minutes: 30 days.
const MAX_MINUTES: i64 = 30 * 24 * 60;

const TOKEN: Column = Column { name: "hash", sql: "bytea", null: false, unique: true, default: None, check: None, refs: None };
/// Tokens that work once.
pub const TOKENS_TABLE: Table = Table {
    name: "op_token",
    columns: &[
        TOKEN,
        Column { name: "user_id", sql: "bigint", unique: false, refs: Some(("user", true)), ..TOKEN },
        Column { name: "purpose", sql: "text", unique: false, ..TOKEN },
        Column { name: "expires", sql: "timestamp with time zone", unique: false, ..TOKEN },
        // Of the password and the address that the account had. With another one
        // of them, the token does not work any more.
        Column { name: "account", null: true, unique: false, ..TOKEN },
    ],
    indexes: &["(\"expires\")"],
    uniques: &[],
    inserts: true,
};

/// Hashing is slow and memory-hungry on purpose, so cap how much runs at once:
/// half of the processors and an eighth of the memory.
static SLOTS: LazyLock<usize> = LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    n.div_ceil(2).min(share(8) / (Params::DEFAULT_M_COST as usize * 1024)).max(1)
});
static HASHING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(*SLOTS)));
/// Working memory (19 MB each), reused. Never more than there are slots.
static MEMORY: Mutex<Vec<Vec<Block>>> = Mutex::new(Vec::new());

/// How many may wait for each slot: a few seconds of hashing. Beyond that it is
/// better to say so at once than to let everyone wait.
const LINE: usize = 100;
/// Who is waiting.
static WAITING: Places = LazyLock::new(Default::default);

/// Runs a hash on a thread of its own.
async fn blocking<T: Send + 'static>(slot: OwnedSemaphorePermit, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Stop> {
    let work = move || {
        // The slot belongs to the work, not the request: if the client hangs
        // up, the hash still runs to its end and has to be counted until then.
        let _slot = slot;
        f()
    };
    tokio::task::spawn_blocking(work).await.map_err(|_| Stop::Internal("password task failed".into()))
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // Without system randomness no secret is safe, so stop the request.
    getrandom::fill(&mut b).expect("system randomness unavailable");
    b
}

fn argon2(a: Algorithm, v: Version, params: Params, password: &str, salt: &[u8], out: &mut [u8]) -> Option<()> {
    let mut memory = lock(&MEMORY).pop().unwrap_or_default();
    memory.resize(params.block_count(), Block::default());
    let done = Argon2::new(a, v, params).hash_password_into_with_memory(password.as_bytes(), salt, out, &mut memory[..]);
    lock(&MEMORY).push(memory);
    done.ok()
}

fn hash(password: &str) -> Option<String> {
    let (params, raw) = (Params::default(), random::<16>());
    let salt = SaltString::encode_b64(&raw).ok()?;
    let mut out = [0; Params::DEFAULT_OUTPUT_LEN];
    argon2(Algorithm::Argon2id, Version::V0x13, params.clone(), password, &raw, &mut out)?;
    let hash = PasswordHash {
        algorithm: Algorithm::Argon2id.ident(),
        version: Some(Version::V0x13.into()),
        params: ParamsString::try_from(&params).ok()?,
        salt: Some(salt.as_salt()),
        hash: Some(Output::new(&out).ok()?),
    };
    Some(hash.to_string())
}

fn matches(password: &str, stored: &str) -> Option<bool> {
    let h = PasswordHash::new(stored).ok()?;
    let version = h.version.map_or(Ok(Version::V0x13), Version::try_from).ok()?;
    let mut salt = [0; 64];
    let salt = h.salt?.decode_b64(&mut salt).ok()?;
    let want = h.hash?;
    let mut out = vec![0; want.len()];
    argon2(Algorithm::try_from(h.algorithm).ok()?, version, Params::try_from(&h).ok()?, password, salt, &mut out)?;
    // `Output` compares in constant time.
    Some(Output::new(&out).ok()? == want)
}

/// Checked when the account does not exist, so both cases take the same time.
static DUMMY: LazyLock<String> = LazyLock::new(|| hash("no such account").unwrap_or_default());
/// Prepared at startup, so the first attempt is not slower than the rest.
pub(crate) fn prepare() {
    LazyLock::force(&DUMMY);
}

const MAX_TRIES: u32 = 10;
/// How many mails someone who is signed in may cause in the same time.
#[cfg(feature = "outside")]
const MAX_MAILS: u32 = 100;
const TRY_WINDOW: Duration = Duration::from_secs(300);
/// Tries per address and email. The key is a hash, so entries stay small.
struct Tries {
    seen: HashMap<u64, (u32, Instant)>,
    cleaned: Instant,
}
static TRIES: LazyLock<Mutex<Tries>> =
    LazyLock::new(|| Mutex::new(Tries { seen: HashMap::new(), cleaned: Instant::now() }));
static TRY_KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// Counts a try just before it runs, so parallel tries cannot slip past the
/// limit, and only real work adds an entry.
fn may_try(who: u64) -> bool {
    nth_try(who, MAX_TRIES) <= MAX_TRIES
}
/// Which try this is within the time. Counts up to one more than `most`.
fn nth_try(who: u64, most: u32) -> u32 {
    let now = Instant::now();
    let mut t = lock(&TRIES);
    if t.seen.len() > 10_000 && now - t.cleaned > Duration::from_secs(10) {
        t.cleaned = now;
        t.seen.retain(|_, (_, since)| now - *since < TRY_WINDOW);
        t.seen.shrink_to_fit();
    }
    let e = t.seen.entry(who).or_insert((0, now));
    if now - e.1 >= TRY_WINDOW {
        *e = (0, now);
    }
    e.0 += u32::from(e.0 <= most);
    e.0
}
/// Whether the next try would be refused, without counting it.
fn used_up(who: u64) -> bool {
    lock(&TRIES).seen.get(&who).is_some_and(|(n, since)| *n >= MAX_TRIES && since.elapsed() < TRY_WINDOW)
}
fn hashed(what: impl Hash) -> u64 {
    TRY_KEY.hash_one(what)
}
fn too_many() -> Stop {
    Stop::Invalid("Too many attempts. Try again in a few minutes.".into())
}

pub(crate) fn hex(b: &[u8]) -> String {
    let digit = |n: u8| char::from(if n < 10 { b'0' + n } else { b'a' - 10 + n });
    let mut out = String::with_capacity(2 * b.len());
    b.iter().for_each(|b| out.extend([digit(b >> 4), digit(b & 15)]));
    out
}

impl<'a> Ctx<'a> {
    fn token(&self) -> Option<&'a str> {
        self.cookie_named(COOKIE).filter(|v| v.len() == 64)
    }

    /// The signed-in user, if any.
    pub async fn session<T: FromRow<'a>>(&self, q: &Query) -> Result<Option<T>, Stop> {
        self.private.set(true);
        match self.token() {
            None => Ok(None),
            Some(t) => {
                let session: [u8; 32] = Sha256::digest(t).into();
                let rows = self.lookup(q, &[&session.as_slice()]).await?;
                self.user.set(rows.first().map(|r| (r.get(0), Some(session))));
                Ok(rows.first().map(|r| T::from_row(self.arena, r)))
            }
        }
    }

    /// Waits until it is this request's turn to hash.
    async fn turn(&self) -> Result<OwnedSemaphorePermit, Stop> {
        if let Ok(slot) = HASHING.clone().try_acquire_owned() {
            return Ok(slot);
        }
        let place = Place::take(&WAITING, self.req.visitor(), 1, LINE * *SLOTS);
        if place.is_none() {
            self.busy()?;
        }
        self.step_aside().or_else(|_| self.busy())?;
        HASHING.clone().acquire_owned().await.map_err(|_| Stop::Busy)
    }

    pub async fn hash_password(&self, s: Secret<'_>) -> Result<Password<'a>, Stop> {
        let (slot, given) = (self.turn().await?, s.0.to_owned());
        let h = blocking(slot, move || hash(&given)).await?.ok_or_else(|| Stop::Internal("hashing failed".into()))?;
        let password = Password(self.arena.alloc_str(&h));
        *self.made.borrow_mut() = Some((s.0.to_owned(), h));
        Ok(password)
    }

    /// Starts a session if the password is right. `find` returns (id, hash).
    pub async fn login(&self, find: &Query, start: &Query, email: &str, s: Secret<'_>) -> Result<bool, Stop> {
        let who = hashed((self.req.visitor(), email));
        let made = self.made.borrow().clone().filter(|(password, _)| password == s.0);
        if made.is_none() && used_up(who) {
            return Err(too_many());
        }
        let rows = self.lookup(find, &[&email]).await?;
        let user: Option<i64> = rows.first().map(|r| r.get(0));
        let stored: Option<String> = rows.first().map(|r| r.get(1));
        // The session only counts as long as the account has this password. It
        // can get another one while we look at what was typed.
        let password = stored.as_ref().map(Sha256::digest);
        // Someone who just signed up or changed their password: this request
        // made the stored hash itself, from the same password.
        let good = if made.is_some_and(|(_, hash)| stored.as_ref() == Some(&hash)) {
            true
        } else {
            let (slot, given) = (self.turn().await?, s.0.to_owned());
            if !may_try(who) {
                return Err(too_many());
            }
            blocking(slot, move || matches(&given, stored.as_deref().unwrap_or(&DUMMY)) == Some(true)).await?
        };
        let (Some(user), Some(password), true) = (user, password, good) else { return Ok(false) };
        lock(&TRIES).seen.remove(&who);
        // Only the hash is stored, so a leaked database does not leak sessions.
        let token = hex(&random::<32>());
        let expires = crate::now().plus_days(SESSION_DAYS);
        self.exec(start, &[&Sha256::digest(&token).as_slice(), &user, &expires, &password.as_slice()]).await?;
        self.set_cookie(COOKIE, &token, SESSION_DAYS * 86_400);
        Ok(true)
    }

    pub async fn logout(&self, end: &Query) -> Result<(), Stop> {
        if let Some(t) = self.token() {
            if self.exec(end, &[&Sha256::digest(t).as_slice()]).await? == 1 {
                self.user.set(self.user.get().map(|u| (u.0, None)));
            }
        }
        self.set_cookie(COOKIE, "", 0);
        Ok(())
    }

    /// Makes a token that works once, for one purpose. Whoever sends it back got
    /// the message that it was in. As with sessions, only its hash is stored.
    pub async fn one_time(&self, add: &Query, user: i64, purpose: &str, minutes: i64) -> Result<&'a str, Stop> {
        let token = hex(&random::<32>());
        let expires = crate::now().plus_seconds(minutes.clamp(1, MAX_MINUTES) * 60);
        // Whoever makes one for their own account still has to be signed in now,
        // unless this request changed the password. It can be someone whom the
        // owner has just shut out with a new one.
        let session = self.user.get().filter(|u| u.0 == user).and_then(|u| u.1);
        let password = self.made.borrow().as_ref().map(|(_, hash)| hash.clone());
        let made = self.exec(add, &[&Sha256::digest(&token).as_slice(), &user, &purpose, &expires, &session.as_ref().map(|s| s.as_slice()), &password]).await?;
        match (made, session) {
            (1, _) => Ok(self.arena.alloc_str(&token)),
            (_, Some(_)) => Err(Stop::SignIn),
            _ => Err(Stop::NotFound),
        }
    }
    /// Uses it up, and gives whom it was for. If the request fails after this, it
    /// is not used up, because all of that happens or nothing does.
    pub async fn redeem<T: FromRow<'a>>(&self, take: &Query, token: &str, purpose: &str) -> Result<Option<T>, Stop> {
        self.private.set(true);
        let rows = self.rows(take, &[&Sha256::digest(token.trim()).as_slice(), &purpose]).await?;
        Ok(rows.first().map(|r| T::from_row(self.arena, r)))
    }

    /// For routes that send mail to anyone who asks. Counts what a visitor asks
    /// for, whether or not there is an account, and has the answer take as long
    /// for both.
    pub fn anyone_mails(&self) -> Result<(), Stop> {
        self.steady.set(Some(Instant::now()));
        if may_try(hashed(("mail from", self.req.visitor()))) { Ok(()) } else { Err(too_many()) }
    }
    /// For routes that only some people may use, such as those who run the site.
    /// They may send mail to everyone.
    pub fn some_mail(&self) {
        self.chosen.set(true);
    }
    /// The account that sends mail, or the visitor without one.
    #[cfg(feature = "outside")]
    fn sender(&self) -> Result<i64, std::net::IpAddr> {
        self.user.get().map(|u| u.0).ok_or_else(|| self.req.visitor())
    }
    /// Whether this address may get one more message now. For people who are
    /// signed in, it counts what each of them has sent there.
    #[cfg(feature = "outside")]
    pub(crate) fn may_mail(&self, to: &str) -> bool {
        let by = if self.steady.get().is_some() { None } else { Some(self.sender()) };
        may_try(hashed(("mail to", to, by)))
    }
    /// How many mails the same person has sent in the last minutes. `None` if
    /// that is more than people send. Then the request fails, if it still can.
    #[cfg(feature = "outside")]
    pub(crate) fn mails_before(&self) -> Result<Option<u32>, Stop> {
        if self.chosen.get() {
            return Ok(Some(0));
        }
        let n = nth_try(hashed(("mails of", self.sender())), MAX_MAILS);
        if n <= MAX_MAILS {
            return Ok(Some(n - 1));
        }
        log!("[mail] refused, because one visitor asked for more than {MAX_MAILS} in 5 minutes");
        if self.sure() { Ok(None) } else { Err(Stop::Invalid("This is a lot of mail. Try again in a few minutes.".into())) }
    }
}

/// The only way in and out for a hash: a column.
impl<'a> Col<'a> for Password<'a> {
    type Raw<'r> = &'r str;
    type Out = &'a str;
    fn read(arena: &'a Bump, raw: &str) -> Self {
        Password(arena.alloc_str(raw))
    }
    fn write(self, _: &'a Bump) -> &'a str {
        self.0
    }
}
impl<'a> Ctx<'a> {
    /// 32 hex characters that cannot be guessed.
    pub fn random_token(&self) -> &'a str {
        self.arena.alloc_str(&hex(&random::<16>()))
    }
}
