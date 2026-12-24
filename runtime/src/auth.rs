//! Passwords and sessions.
use crate::limits::{share, Shares};
use crate::{Bump, Col, Ctx, FromRow, Password, Query, Secret, Stop};
use argon2::password_hash::{Output, ParamsString, PasswordHash, SaltString};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(crate) const COOKIE: &str = "__Host-session";
const SESSION_DAYS: i64 = 30;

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
static WAITING: LazyLock<Mutex<Shares>> = LazyLock::new(Default::default);

/// A place in the line. Hanging up also gives it back.
struct Place(IpAddr);
impl Place {
    fn take(who: IpAddr) -> Option<Place> {
        lock(&WAITING).enter(who, LINE * *SLOTS).then(|| Place(who))
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        lock(&WAITING).leave(self.0);
    }
}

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

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // Without system randomness no secret is safe, so stop the request.
    getrandom::fill(&mut b).expect("system randomness unavailable");
    b
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
    e.0 += u32::from(e.0 < MAX_TRIES + 1);
    e.0 <= MAX_TRIES
}
/// Whether the next try would be refused, without counting it.
fn used_up(who: u64) -> bool {
    lock(&TRIES).seen.get(&who).is_some_and(|(n, since)| *n >= MAX_TRIES && since.elapsed() < TRY_WINDOW)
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
        // Cookies of others can have any characters, and a proxy may send them
        // in more than one line.
        let all = self.req.parts.headers.get_all("cookie").iter().flat_map(|c| c.as_bytes().split(|b| *b == b';'));
        let mut ours = all.filter_map(|c| c.trim_ascii().strip_prefix(COOKIE.as_bytes())?.strip_prefix(b"="));
        ours.next().filter(|v| v.len() == 64).and_then(|v| std::str::from_utf8(v).ok())
    }

    /// The signed-in user, if any.
    pub async fn session<T: FromRow<'a>>(&self, q: &Query) -> Result<Option<T>, Stop> {
        self.private.set(true);
        match self.token() {
            None => Ok(None),
            Some(t) => {
                let rows = self.lookup(q, &[&Sha256::digest(t).as_slice()]).await?;
                Ok(rows.first().map(|r| T::from_row(self.arena, r)))
            }
        }
    }

    /// Waits until it is this request's turn to hash.
    async fn turn(&self) -> Result<OwnedSemaphorePermit, Stop> {
        if let Ok(slot) = HASHING.clone().try_acquire_owned() {
            return Ok(slot);
        }
        // A request with an open transaction keeps a connection from everyone
        // who wants to save something, so few of those may wait here.
        let open = self.tx.borrow().is_some();
        let patience = open.then(|| self.pool.patience.try_acquire());
        if matches!(patience, Some(Err(_))) {
            return Err(Stop::Busy);
        }
        let _place = Place::take(self.req.visitor()).ok_or(Stop::Busy)?;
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
        let who = TRY_KEY.hash_one((self.req.visitor(), email));
        let made = self.made.borrow().clone().filter(|(password, _)| password == s.0);
        if made.is_none() && used_up(who) {
            return Err(too_many());
        }
        let rows = self.lookup(find, &[&email]).await?;
        let user: Option<i64> = rows.first().map(|r| r.get(0));
        let stored: Option<String> = rows.first().map(|r| r.get(1));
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
        let Some(user) = user.filter(|_| good) else { return Ok(false) };
        lock(&TRIES).seen.remove(&who);
        // Only the hash is stored, so a leaked database does not leak sessions.
        let token = hex(&random::<32>());
        let expires = crate::now().plus_days(SESSION_DAYS);
        self.exec(start, &[&Sha256::digest(&token).as_slice(), &user, &expires]).await?;
        self.set_cookie(&token, SESSION_DAYS * 86_400);
        Ok(true)
    }

    pub async fn logout(&self, end: &Query) -> Result<(), Stop> {
        if let Some(t) = self.token() {
            self.exec(end, &[&Sha256::digest(t).as_slice()]).await?;
        }
        self.set_cookie("", 0);
        Ok(())
    }

    fn set_cookie(&self, value: &str, age: i64) {
        *self.cookie.borrow_mut() =
            Some(format!("{COOKIE}={value}; Path=/; Max-Age={age}; Secure; HttpOnly; SameSite=Lax"));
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
