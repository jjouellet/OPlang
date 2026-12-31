//! Passwords and sessions.
use crate::key::{who, Key, Loose, Someone, Who};
use crate::limits::lock;
use crate::password::{self, blocking, Kept, NO_PASSWORD};
use crate::{col, Bump, Col, Ctx, FromRow, Password, Query, Secret, Stop};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub(crate) const COOKIE: &str = "__Host-session";
/// How long someone stays signed in who asked for that.
const SESSION_DAYS: i64 = 30;
/// And everyone else, if the browser does not close before that. Many never do,
/// or keep the cookie when they do. Long enough that it does not end on someone
/// who came in this morning, and over before the next one. `OLD_SESSIONS` in the
/// compiler goes by this too.
const SESSION_HOURS: i64 = 16;
/// How long a token may work, in minutes: 30 days.
const MAX_MINUTES: i64 = 30 * 24 * 60;

/// Tokens that work once, for the people in some table: what type their ids have,
/// and where they are.
#[macro_export]
macro_rules! tokens_table {
    ($id:expr, $user:expr) => {
        $crate::Table {
            name: "op_token",
            columns: &[
                $crate::Column { name: "hash", sql: "bytea", unique: true, ..$crate::PLAIN },
                $crate::Column { name: "user_id", sql: $id, refs: Some($user), ..$crate::PLAIN },
                $crate::Column { name: "purpose", ..$crate::PLAIN },
                $crate::Column { name: "expires", sql: "timestamp with time zone", ..$crate::PLAIN },
                // Of the password and the address that the account had. With another
                // one of them, the token does not work any more.
                $crate::Column { name: "account", sql: "bytea", null: true, ..$crate::PLAIN },
            ],
            indexes: &["(\"expires\")"],
            ..$crate::OURS
        }
    };
}

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // Without system randomness no secret is safe, so stop the request.
    getrandom::fill(&mut b).expect("system randomness unavailable");
    b
}

const MAX_TRIES: u32 = 10;
/// How many mails someone who is signed in may cause in the same time.
#[cfg(feature = "outside")]
const MAX_MAILS: u32 = 100;
const TRY_WINDOW: Duration = Duration::from_secs(300);
/// How many are remembered at most, which takes about 12 MB.
const MOST_SEEN: usize = 200_000;
/// Tries per address and email. The key is a hash, so entries stay small.
struct Tries {
    /// How long one counts.
    window: Duration,
    seen: HashMap<u64, (u32, Instant)>,
    cleaned: Instant,
    /// When the log last said that it is full.
    full: Option<Instant>,
}
static TRIES: LazyLock<Mutex<Tries>> =
    LazyLock::new(|| Mutex::new(Tries::new(TRY_WINDOW)));
static TRY_KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// Counts a try just before it runs, so parallel tries cannot slip past the
/// limit, and only real work adds an entry.
fn may_try(who: u64) -> bool {
    nth_try(who, MAX_TRIES) <= MAX_TRIES
}
/// Which try this is within the time. Counts up to one more than `most`.
fn nth_try(who: u64, most: u32) -> u32 {
    lock(&TRIES).nth(who, most, Instant::now())
}
impl Tries {
    fn new(window: Duration) -> Self {
        Tries { window, seen: HashMap::new(), cleaned: Instant::now(), full: None }
    }
    fn nth(&mut self, who: u64, most: u32, now: Instant) -> u32 {
        if self.seen.len() > 10_000 && now - self.cleaned > Duration::from_secs(10) {
            self.cleaned = now;
            self.seen.retain(|_, (_, since)| now - *since < self.window);
            self.seen.shrink_to_fit();
        }
        // Full of tries that still count. Nothing is taken out to make room, or
        // whoever is shut out could come back in by filling it. So someone new
        // has to wait, like everyone who is in it.
        if self.seen.len() >= MOST_SEEN && !self.seen.contains_key(&who) {
            if self.full.is_none_or(|said| now - said >= self.window) {
                self.full = Some(now);
                let what = if self.window == TRY_WINDOW { "tried to sign in or to send mail in 5 minutes. Until some of that is over, new ones are refused" } else { "asked for something that has a `limit`. Until some of that is over, it does not count for new ones" };
                log!("[busy] more than {MOST_SEEN} different visitors and addresses {what}.");
            }
            return most + 1;
        }
        let e = self.seen.entry(who).or_insert((0, now));
        if now - e.1 >= self.window {
            *e = (0, now);
        }
        e.0 += u32::from(e.0 <= most);
        e.0
    }
}
/// In which time a route may be asked for so often: `limit 5 per hour`.
#[derive(Clone, Copy)]
pub enum Per {
    Minute,
    Hour,
    Day,
}
impl Per {
    const ALL: [(Per, u64, &str); 3] = [
        (Per::Minute, 60, "You have done this too often. Try again in a minute."),
        (Per::Hour, 3600, "You have done this too often. Try again in an hour."),
        (Per::Day, 86_400, "You have done this too often. Try again tomorrow."),
    ];
}
/// Who asked for which route how often, for each of those times.
static ASKED: LazyLock<[Mutex<Tries>; 3]> = LazyLock::new(|| Per::ALL.map(|p| Mutex::new(Tries::new(Duration::from_secs(p.1)))));
/// After how many seconds whoever got this answer can try again. Signing in and mail
/// are counted over 5 minutes.
pub(crate) fn again(said: &str) -> u64 {
    Per::ALL.iter().find(|p| p.2 == said).map_or(TRY_WINDOW.as_secs(), |p| p.1)
}

/// Whether this is the first time in 5 minutes that the log says something, so
/// that nobody can fill it with the same line.
pub(crate) fn first_time(what: impl Hash) -> bool {
    nth_try(hashed(("said", what)), 1) == 1
}
/// Whether the next try would be refused, without counting it.
fn used_up(who: u64) -> bool {
    lock(&TRIES).seen.get(&who).is_some_and(|(n, since)| *n >= MAX_TRIES && since.elapsed() < TRY_WINDOW)
}
fn hashed(what: impl Hash) -> u64 {
    TRY_KEY.hash_one(what)
}
fn too_many() -> Stop {
    Stop::Refused(429, "Too many attempts. Try again in a few minutes.")
}

/// What the browser gets, and when it ends. Only the hash of it is stored, so a
/// leaked database does not leak sessions.
fn new_session(keep: bool) -> (String, crate::Time) {
    let now = crate::now();
    (hex(&random::<32>()), if keep { now.plus_days(SESSION_DAYS) } else { now.plus_seconds(SESSION_HOURS * 3600) })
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
    pub async fn session<T: Someone>(&self, q: &Query, read: impl FromRow<'a, T>) -> Result<Option<T>, Stop> {
        self.private.set(true);
        let Some(t) = self.token() else { return Ok(None) };
        self.only_mine();
        let session: [u8; 32] = Sha256::digest(t).into();
        let user = self.lookup(q, &[&session.as_slice()]).await?.first().map(|r| read(self.arena, r)).transpose()?;
        self.user.set(user.as_ref().map(|u| (u.who(), Some(session))));
        Ok(user)
    }

    pub async fn hash_password(&self, s: Secret<'_>, new: Kept) -> Result<Password<'a>, Stop> {
        if password::too_long(s.0, new) {
            return Err(Stop::Invalid("This password is too long. Take a shorter one.".into()));
        }
        let (slot, given) = (self.turn().await?, s.0.to_owned());
        let h = blocking(slot, move || password::make(&given, new)).await?.ok_or_else(|| Stop::Internal("hashing failed".into()))?;
        Ok(self.keep_made(Some(s.0.to_owned()), h))
    }
    fn keep_made(&self, password: Option<String>, hash: String) -> Password<'a> {
        let new = Password(self.arena.alloc_str(&hash));
        *self.made.borrow_mut() = Some((password, hash));
        new
    }
    /// For an account that nobody gets into with a password. No two are the same,
    /// so that giving an account another one ends its sessions, as always.
    pub fn no_password(&self) -> Password<'a> {
        self.keep_made(None, format!("{NO_PASSWORD}{}", hex(&random::<16>())))
    }

    /// Starts a session if the password is right. `find` returns (id, hash), and
    /// `keep` says whether it should last.
    pub async fn login<K: Key<'a>>(&self, find: &Query, start: &Query, email: &str, s: Secret<'_>, keep: bool) -> Result<bool, Stop> {
        let who = hashed((self.req.visitor(), email));
        let made = self.made.borrow().clone().filter(|(password, _)| password.as_deref() == Some(s.0));
        if made.is_none() && used_up(who) {
            return Err(too_many());
        }
        let rows = self.lookup(find, &[&Loose(email)]).await?;
        let user: Option<K> = rows.first().map(|r| col(self.arena, r, 0));
        let stored: Option<String> = rows.first().map(|r| r.get(1));
        // The session only counts as long as the account has this password. It
        // can get another one while we look at what was typed.
        let password = stored.as_ref().map(Sha256::digest);
        // Someone who just signed up or changed their password: this request
        // made the stored hash itself, from the same password.
        let good = if made.is_some_and(|(_, hash)| stored.as_ref() == Some(&hash)) {
            true
        } else {
            let stored = stored.filter(|s| password::readable(s));
            let (slot, given) = (self.turn().await?, s.0.to_owned());
            if !may_try(who) {
                return Err(too_many());
            }
            blocking(slot, move || password::check(&given, stored.as_deref())).await?
        };
        let (Some(user), Some(password), true) = (user, password, good) else { return Ok(false) };
        lock(&TRIES).seen.remove(&who);
        let (token, expires) = new_session(keep);
        self.exec(start, &[&Sha256::digest(&token).as_slice(), &user.write(self.arena), &expires, &password.as_slice(), &self.until_now().as_deref()]).await?;
        self.now_in(user.who(), &token, keep);
        Ok(true)
    }
    /// Starts one for someone who has shown who they are in another way. `password`
    /// is what the account had when they did.
    pub async fn sign_in(&self, start: &Query, user: impl Key<'a>, password: Password<'_>, keep: bool) -> Result<(), Stop> {
        // Another one that this request has made is fine too.
        let made = self.made.borrow().as_ref().map(|(_, hash)| hash.clone());
        let (token, expires) = new_session(keep);
        let started = self.exec(start, &[&Sha256::digest(&token).as_slice(), &user.write(self.arena), &expires, &password.0, &made, &self.until_now().as_deref()]).await?;
        if started != 1 {
            // Someone else has just changed it, which ends all sessions.
            return Err(Stop::SignIn);
        }
        self.now_in(user.who(), &token, keep);
        Ok(())
    }
    /// The session that this browser came with, as the database has it.
    fn until_now(&self) -> Option<Vec<u8>> {
        self.token().map(|t| Sha256::digest(t).to_vec())
    }
    /// From here on, this browser has this session, and no longer the one before.
    fn now_in(&self, who: Who, token: &str, keep: bool) {
        self.user.set(self.user.get().map(|u| (u.0, (u.0 == who).then(|| Sha256::digest(token).into()))));
        self.set_cookie(COOKIE, token, keep.then_some(SESSION_DAYS * 86_400));
    }

    pub async fn logout(&self, end: &Query) -> Result<(), Stop> {
        if let Some(t) = self.token() {
            if self.exec(end, &[&Sha256::digest(t).as_slice()]).await? == 1 {
                self.user.set(self.user.get().map(|u| (u.0, None)));
            }
        }
        self.set_cookie(COOKIE, "", Some(0));
        Ok(())
    }

    /// Makes a token that works once, for one purpose. Whoever sends it back got
    /// the message that it was in. As with sessions, only its hash is stored.
    pub async fn one_time(&self, add: &Query, user: impl Key<'a>, purpose: &str, minutes: i64) -> Result<&'a str, Stop> {
        let token = hex(&random::<32>());
        let expires = crate::now().plus_seconds(minutes.clamp(1, MAX_MINUTES) * 60);
        // Whoever makes one for their own account still has to be signed in now,
        // unless this request changed the password. It can be someone whom the
        // owner has just shut out with a new one.
        let session = self.user.get().filter(|u| u.0 == who(user)).and_then(|u| u.1);
        let password = self.made.borrow().as_ref().map(|(_, hash)| hash.clone());
        let made = self.exec(add, &[&Sha256::digest(&token).as_slice(), &user.write(self.arena), &purpose, &expires, &session.as_ref().map(|s| s.as_slice()), &password]).await?;
        match (made, session) {
            (1, _) => Ok(self.arena.alloc_str(&token)),
            (_, Some(_)) => Err(Stop::SignIn),
            _ => Err(Stop::NotFound),
        }
    }
    /// Uses it up, and gives whom it was for. If the request fails after this, it
    /// is not used up, because all of that happens or nothing does.
    pub async fn redeem<T>(&self, take: &Query, token: &str, purpose: &str, read: impl FromRow<'a, T>) -> Result<Option<T>, Stop> {
        self.private.set(true);
        self.only_mine();
        self.one(take, &[&Sha256::digest(token.trim()).as_slice(), &purpose], read).await
    }

    /// For a route with a `limit`: whether this account has not asked for it more often than
    /// that, or this visitor where nobody has to be signed in. There, whoever has ten accounts
    /// would get ten times as much.
    pub fn limited(&self, route: usize, most: u32, per: Per, person: bool) -> Result<(), Stop> {
        let who = match self.user.get().filter(|_| person) {
            Some((id, _)) => hashed(("route of", route, id)),
            // What a page of another site loads, like an image, uses up nothing of theirs.
            None => hashed(("route from", route, self.req.visitor(), self.req.loaded_elsewhere())),
        };
        let mut asked = lock(&ASKED[per as usize]);
        // Whoever can fill this comes from so many addresses that no limit stops them.
        // So then someone new is let in, and not everyone kept out.
        if asked.nth(who, most, Instant::now()) <= most || !asked.seen.contains_key(&who) { Ok(()) } else { Err(Stop::Refused(429, Per::ALL[per as usize].2)) }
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
    /// Whom mail counts for: the account that is signed in, or the visitor without
    /// one. With a job, this waits in the database. So it says nothing about where a
    /// visitor is: nobody else has the key of this hash, and it is never saved.
    #[cfg(any(feature = "outside", feature = "jobs"))]
    pub(crate) fn sender(&self) -> String {
        #[cfg(feature = "jobs")]
        if let Some(job) = self.job {
            return job.sender();
        }
        match self.user.get().map(|u| u.0) {
            Some(Who::Number(n)) => format!("person {n}"),
            Some(Who::Uuid(id)) => format!("person {}", hex(&id.0)),
            Some(Who::Text(hash)) => format!("person {}", hex(&hash)),
            None => format!("visitor {:016x}", hashed(("visitor", self.req.visitor()))),
        }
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
        if first_time(("mails of", self.sender())) {
            log!("[mail] refused, because one visitor asked for more than {MAX_MAILS} in 5 minutes");
        }
        if self.sure() { Ok(None) } else { Err(Stop::Refused(429, "This is a lot of mail. Try again in a few minutes.")) }
    }
}

/// The only way in and out for a hash: a column.
impl<'a> Col<'a> for Password<'a> {
    type Raw<'r> = &'r str;
    type Out = &'a str;
    fn read(arena: &'a Bump, raw: &str) -> Option<Self> {
        Some(Password(arena.alloc_str(raw)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_remembered_about_tries_has_an_end() {
        let start = Instant::now();
        let mut t = Tries { cleaned: start, ..Tries::new(TRY_WINDOW) };
        let shut_out = (0..=MAX_TRIES).map(|_| t.nth(0, MAX_TRIES, start)).last();
        assert_eq!(shut_out, Some(MAX_TRIES + 1));
        (1..MOST_SEEN as u64).for_each(|who| _ = t.nth(who, MAX_TRIES, start));
        assert_eq!(t.seen.len(), MOST_SEEN);
        // Someone new is refused and adds nothing. Whoever is shut out stays so.
        let soon = start + Duration::from_secs(60);
        assert_eq!((t.nth(u64::MAX, MAX_TRIES, soon), t.seen.len()), (MAX_TRIES + 1, MOST_SEEN));
        assert_eq!((t.nth(0, MAX_TRIES, soon), t.nth(5, MAX_TRIES, soon)), (MAX_TRIES + 1, 2));
        // After the 5 minutes there is room again.
        let later = start + TRY_WINDOW + Duration::from_secs(1);
        assert_eq!((t.nth(u64::MAX, MAX_TRIES, later), t.seen.len()), (1, 1));
    }
    #[test]
    fn a_limit_counts_for_as_long_as_it_says() {
        for (i, seconds) in [60, 3600, 86_400].into_iter().enumerate() {
            let mut t = Tries::new(ASKED[i].lock().unwrap().window);
            let at = |s| t.cleaned + Duration::from_secs(s);
            let (start, just, over) = (at(0), at(seconds - 1), at(seconds));
            assert_eq!([start, start, just, over].map(|now| t.nth(7, 2, now)), [1, 2, 3, 1], "{seconds}");
            assert_eq!(again(Per::ALL[i].2), seconds);
        }
        assert_eq!(again("Something else."), TRY_WINDOW.as_secs());
    }
}
