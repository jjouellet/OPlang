//! Passwords and sessions.
use crate::{Ctx, FromRow, Password, Query, Secret, Stop};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub(crate) const COOKIE: &str = "__Host-session";
const SESSION_DAYS: i64 = 30;

/// Hashing is slow and memory-hungry on purpose, so cap how much runs at once.
static HASHING: LazyLock<Semaphore> = LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    Semaphore::new(n.div_ceil(2))
});

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Stop> {
    let _slot = HASHING.acquire().await.map_err(|_| Stop::Busy)?;
    tokio::task::spawn_blocking(f).await.map_err(|_| Stop::Internal("password task failed".into()))
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // Without system randomness no secret is safe, so stop the request.
    getrandom::fill(&mut b).expect("system randomness unavailable");
    b
}

fn hash(password: &str) -> Option<String> {
    let salt = SaltString::encode_b64(&random::<16>()).ok()?;
    Some(Argon2::default().hash_password(password.as_bytes(), &salt).ok()?.to_string())
}

/// Checked when the account does not exist, so both cases take the same time.
static DUMMY: LazyLock<String> = LazyLock::new(|| hash("no such account").unwrap_or_default());

const MAX_FAILURES: u32 = 10;
const FAILURE_WINDOW: Duration = Duration::from_secs(300);
type Failures = HashMap<(IpAddr, String), (u32, Instant)>;
static FAILURES: LazyLock<Mutex<Failures>> = LazyLock::new(Default::default);

fn failures() -> std::sync::MutexGuard<'static, Failures> {
    FAILURES.lock().unwrap_or_else(|e| e.into_inner())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl<'a> Ctx<'a> {
    fn token(&self) -> Option<&'a str> {
        let cookies = self.req.header("cookie")?;
        let found = cookies.split(';').filter_map(|c| c.trim().split_once('='));
        found.into_iter().find(|(k, _)| *k == COOKIE).map(|(_, v)| v).filter(|v| v.len() == 64)
    }

    /// The signed-in user, if any.
    pub async fn session<T: FromRow<'a>>(&self, q: &Query) -> Result<Option<T>, Stop> {
        self.private.set(true);
        match self.token() {
            None => Ok(None),
            Some(t) => self.one(q, &[&Sha256::digest(t).as_slice()]).await,
        }
    }

    pub async fn hash_password(&self, s: Secret<'_>) -> Result<Password<'a>, Stop> {
        let s = s.0.to_owned();
        let h = blocking(move || hash(&s)).await?.ok_or_else(|| Stop::Internal("hashing failed".into()))?;
        Ok(Password(self.arena.alloc_str(&h)))
    }

    /// Starts a session if the password is right. `find` returns (id, hash).
    pub async fn login(&self, find: &Query, start: &Query, email: &str, s: Secret<'_>) -> Result<bool, Stop> {
        let who = (self.req.ip, email.to_owned());
        let blocked = |(n, since): &(u32, Instant)| *n >= MAX_FAILURES && since.elapsed() < FAILURE_WINDOW;
        if failures().get(&who).is_some_and(blocked) {
            return Err(Stop::Invalid("Too many attempts. Try again in a few minutes.".into()));
        }
        let rows = self.rows(find, &[&email]).await?;
        let user: Option<i64> = rows.first().map(|r| r.get(0));
        let stored = rows.first().map_or_else(|| DUMMY.clone(), |r| r.get(1));
        let given = s.0.to_owned();
        let good = blocking(move || {
            PasswordHash::new(&stored)
                .is_ok_and(|h| Argon2::default().verify_password(given.as_bytes(), &h).is_ok())
        });
        let good = good.await?;
        let Some(user) = user.filter(|_| good) else {
            let mut all = failures();
            if all.len() > 100_000 {
                all.retain(|_, (_, since)| since.elapsed() < FAILURE_WINDOW);
            }
            let f = all.entry(who).or_insert((0, Instant::now()));
            if f.1.elapsed() >= FAILURE_WINDOW {
                *f = (0, Instant::now());
            }
            f.0 += 1;
            return Ok(false);
        };
        failures().remove(&who);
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

/// Password columns are read and written through these two.
pub fn col_password<'a>(arena: &'a bumpalo::Bump, r: &tokio_postgres::Row, i: usize) -> Password<'a> {
    Password(crate::col_text(arena, r, i))
}
pub fn password_param<'a>(p: Password<'a>) -> &'a str {
    p.0
}
impl<'a> Ctx<'a> {
    /// 32 hex characters that cannot be guessed.
    pub fn random_token(&self) -> &'a str {
        self.arena.alloc_str(&hex(&random::<16>()))
    }
}
