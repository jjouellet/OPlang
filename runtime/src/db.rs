//! Postgres. SQL text is always a constant from the compiler; values are always
//! bound parameters.
use crate::live::{Change, Read, Write};
use crate::key::{each, Unlike, Uuid};
use crate::limits::{Held, Place, Places};
use crate::tls::Database;
use crate::{parse, parse_language, parse_zone, Choice, Ctx, Date, Decimal, FileId, Language, List, Password, Stop, Time, TimeOfDay, Zone};
use bumpalo::Bump;
use bytes::{BufMut, Bytes, BytesMut};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::future::Future;
use futures_util::{SinkExt, TryStreamExt};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout, timeout_at};
use tokio_postgres::error::{DbError, Severity};
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Client, Config, Row, SimpleQueryMessage, Statement};

pub type Param<'p> = &'p (dyn ToSql + Sync);

pub struct Query {
    pub id: usize,
    pub sql: &'static str,
    /// What it reads and changes, for pages that change by themselves.
    pub reads: &'static [Read],
    pub writes: &'static [Write],
}

pub struct Conn {
    client: Client,
    prepared: RefCell<Vec<Option<Statement>>>,
    /// Queries waiting for an answer, and when the last answer came (or, with
    /// nothing waiting before, when the first query was sent). For one that saves,
    /// when it was last put back.
    busy: Cell<usize>,
    since: Cell<Instant>,
    extra: bool,
    /// Whether it has read a very large row. The driver keeps the room that its
    /// largest row took for as long as the connection lives, so this one is not
    /// used again, and a new one takes its place.
    large: Cell<bool>,
}

/// Spare read connections open right now, over all threads.
static EXTRA: AtomicUsize = AtomicUsize::new(0);
/// Queries on a shared connection are answered in order. Once one takes this
/// long, new reads go elsewhere.
const STUCK: Duration = Duration::from_millis(20);
const EXTRA_IDLE: Duration = Duration::from_secs(30);
/// After this long without any visitor, a thread closes all its connections.
/// With dozens of sites on one database, it has no room for what each of them
/// needed once.
const UNUSED: Duration = Duration::from_secs(60);
/// How long to wait for a connection to save something with.
const PATIENCE: Duration = Duration::from_secs(5);
/// For a job, in milliseconds: how long one query may take, and how long the database
/// waits for the next one. That is more than a job has.
#[cfg(any(feature = "jobs", feature = "mysql"))]
pub(crate) const LONG_QUERY: u32 = 300_000;
#[cfg(any(feature = "jobs", feature = "mysql"))]
pub(crate) const LONG_PAUSE: u32 = 720_000;

/// Requests that wait for something else, such as a service, in the middle of
/// saving. Each keeps a connection meanwhile.
static WAITING: Places = LazyLock::new(Default::default);
/// How many of them there may be, for all threads together.
static MAY_WAIT: AtomicUsize = AtomicUsize::new(0);
/// Connections only for them. Whoever has one leaves the place of a writer to
/// someone else.
static ASIDE: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(0)));
/// Called once, before the first request. Gives how many writers of a thread may
/// wait like that without one of those. The others are for people who only save
/// something, unless there is no other way.
pub(crate) fn set_aside(connections: usize, threads: usize, writers: usize) -> usize {
    let patient = if connections == 0 { (writers / 2).max(1) } else { writers / 2 };
    ASIDE.add_permits(connections);
    MAY_WAIT.store(connections + threads * patient, Relaxed);
    patient
}
/// Most data one query may load. Rows live outside the request's arena.
const MAX_ROWS_SIZE: usize = 64 << 20;
/// After a row of this size, its connection is closed.
const LARGE_ROW: usize = 1 << 20;

impl Drop for Conn {
    fn drop(&mut self) {
        if self.extra {
            EXTRA.fetch_sub(1, Relaxed);
        }
    }
}

/// The connections that all who read share.
type Readers = Rc<RefCell<Vec<Rc<Conn>>>>;
/// A connection in use for one query.
struct Lease {
    conn: Rc<Conn>,
    /// The ones that others read with too, when this is one of them.
    shared: Option<Readers>,
    done: bool,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let Some(all) = self.shared.take() else { return };
        let conn = self.conn.clone();
        if self.done {
            return conn.release(&all);
        }
        // The request went away but Postgres is still working. An empty query
        // is answered after it, which is when the connection is free again.
        tokio::task::spawn_local(async move {
            let _ = conn.client.simple_query("").await;
            conn.release(&all);
        });
    }
}

impl Conn {
    fn lease(self: Rc<Self>, all: &Readers) -> Lease {
        if self.busy.get() == 0 {
            self.since.set(Instant::now());
        }
        self.busy.set(self.busy.get() + 1);
        Lease { conn: self, shared: Some(all.clone()), done: false }
    }
    fn release(self: &Rc<Self>, all: &Readers) {
        self.busy.set(self.busy.get() - 1);
        self.since.set(Instant::now());
        // Now, and not when someone reads again. That can take long where answers are kept.
        if self.large.get() {
            all.borrow_mut().retain(|c| !Rc::ptr_eq(c, self));
        }
    }
    fn stuck(&self, now: Instant) -> bool {
        self.busy.get() > 0 && now.saturating_duration_since(self.since.get()) > STUCK
    }

    async fn statement(&self, q: &Query) -> Result<Statement, tokio_postgres::Error> {
        if let Some(Some(s)) = self.prepared.borrow().get(q.id) {
            return Ok(s.clone());
        }
        let s = self.client.prepare(q.sql).await?;
        let mut all = self.prepared.borrow_mut();
        if all.len() <= q.id {
            all.resize(q.id + 1, None);
        }
        all[q.id] = Some(s.clone());
        Ok(s)
    }
}

/// One pool per thread. Reads share a few pipelined connections. Each request
/// that writes gets a connection to itself, because it runs in a transaction.
pub struct Pool {
    to: Database,
    readers: Readers,
    base: usize,
    /// Limit on `EXTRA`.
    extra: usize,
    connecting: Mutex<()>,
    /// Do not try to open spares before this, after one failed.
    retry: Cell<Instant>,
    idle: RefCell<Vec<Rc<Conn>>>,
    writers: Arc<Semaphore>,
    /// Taken by requests that keep a writer while they wait for something else.
    patience: Arc<Semaphore>,
    /// Those for the databases of other programs.
    #[cfg(feature = "mysql")]
    pub(crate) away: std::cell::OnceCell<Vec<Rc<crate::mysql::Pool>>>,
}

pub struct Tx {
    conn: Rc<Conn>,
    pool: Rc<Pool>,
    /// The place of a writer. `None` once it is left to someone else.
    permit: Option<OwnedSemaphorePermit>,
    /// What lets it wait for something else, from the first time until the end.
    aside: Option<(Place, OwnedSemaphorePermit)>,
    open: bool,
    /// What it has changed, once it is being saved. If nobody hears how that went, it may
    /// be different all the same.
    wrote: Vec<Change>,
    /// The number that the database gave it, and when it had not begun yet. To
    /// ask what became of it, in case the answer gets lost.
    number: Option<i64>,
    before: Instant,
}

impl Pool {
    pub fn new(to: Database, readers: usize, extra: usize, writers: usize, patient: usize) -> Rc<Pool> {
        Rc::new(Pool {
            to,
            readers: Readers::default(),
            base: readers,
            extra,
            connecting: Mutex::new(()),
            retry: Cell::new(Instant::now()),
            idle: RefCell::new(Vec::new()),
            writers: Arc::new(Semaphore::new(writers)),
            patience: Arc::new(Semaphore::new(patient)),
            #[cfg(feature = "mysql")]
            away: Default::default(),
        })
    }

    async fn connect(&self, extra: bool) -> Result<Rc<Conn>, Stop> {
        let (client, connection) = self.to.reach().await?;
        tokio::task::spawn_local(async move {
            let _ = connection.await;
        });
        let (busy, since) = (Cell::new(0), Cell::new(Instant::now()));
        Ok(Rc::new(Conn { client, prepared: RefCell::new(Vec::new()), busy, since, extra, large: Cell::new(false) }))
    }

    /// The least busy read connection, or `None` if one should be opened.
    /// `any` takes what there is.
    fn pick(&self, any: bool) -> Option<Rc<Conn>> {
        let now = Instant::now();
        let mut all = self.readers.borrow_mut();
        all.retain(|c| {
            let unused = c.extra && c.busy.get() == 0 && now.saturating_duration_since(c.since.get()) > EXTRA_IDLE;
            !c.client.is_closed() && !unused && !c.large.get()
        });
        let best = all.iter().min_by_key(|c| (c.stuck(now), c.busy.get()))?;
        let enough = all.len() >= self.base && (!best.stuck(now) || EXTRA.load(Relaxed) >= self.extra);
        (any || enough || now < self.retry.get()).then(|| best.clone())
    }

    /// Whether there are as many as there may be, or the last try to open one failed.
    fn full(&self) -> bool {
        let extra = self.readers.borrow().len() >= self.base;
        extra && EXTRA.load(Relaxed) >= self.extra || Instant::now() < self.retry.get()
    }

    async fn reader(&self) -> Result<Lease, Stop> {
        if let Some(c) = self.pick(false) {
            return Ok(c.lease(&self.readers));
        }
        let slow = self.readers.borrow().len() >= self.base;
        let _one_at_a_time = self.connecting.lock().await;
        // Someone else may have opened one meanwhile. What they ask there can take long,
        // and nobody knows that yet. So where all others were slow already, only take one
        // that has nothing to do, or what there is when there cannot be more.
        if let Some(c) = self.pick(false).filter(|c| !slow || c.busy.get() == 0 || self.full()) {
            return Ok(c.lease(&self.readers));
        }
        let extra = self.readers.borrow().len() >= self.base;
        if extra && EXTRA.fetch_add(1, Relaxed) >= self.extra {
            EXTRA.fetch_sub(1, Relaxed);
            return self.pick(true).map(|c| c.lease(&self.readers)).ok_or(Stop::Busy);
        }
        // Gives the spare's place back if connecting fails or is cancelled.
        let mut place = Spare(extra);
        match self.connect(extra).await {
            Ok(c) => {
                place.0 = false;
                self.readers.borrow_mut().push(c.clone());
                Ok(c.lease(&self.readers))
            }
            Err(e) => {
                self.retry.set(Instant::now() + Duration::from_secs(1));
                self.pick(true).map(|c| c.lease(&self.readers)).ok_or(e)
            }
        }
    }

    async fn begin(self: &Rc<Self>, until: tokio::time::Instant) -> Result<Tx, Stop> {
        let wait = timeout_at(until, self.writers.clone().acquire_owned());
        let permit = wait.await.ok().and_then(Result::ok).ok_or(Stop::Busy)?;
        let idle = self.idle.borrow_mut().pop().filter(|c| !c.client.is_closed());
        let conn = match idle {
            Some(c) => c,
            None => self.connect(false).await?,
        };
        let mut tx = Tx { conn, pool: self.clone(), permit: Some(permit), aside: None, open: true, wrote: vec![], number: None, before: Instant::now() };
        // The database can have another level for everyone. With that, whoever got a
        // `lock` would go on with what was there before they had to wait for it.
        let said = tx.conn.client.simple_query("BEGIN ISOLATION LEVEL READ COMMITTED; SELECT txid_current()").await?;
        tx.number = said.iter().find_map(|m| if let SimpleQueryMessage::Row(r) = m { r.get(0)?.parse().ok() } else { None });
        Ok(tx)
    }

    /// Whether there are connections to databases of other programs.
    pub(crate) fn elsewhere(&self) -> bool {
        #[cfg(feature = "mysql")]
        return self.away.get().is_some_and(|all| !all.is_empty());
        #[cfg(not(feature = "mysql"))]
        false
    }

    /// Whether the database has saved a transaction, asked with a connection of
    /// its own. `None` if it cannot tell either, or does not answer in time.
    async fn saved(&self, number: i64, before: Instant) -> Option<bool> {
        let ask = async {
            loop {
                match self.look(number, before).await {
                    Ok(Fate::Saved) => return Some(true),
                    Ok(Fate::Gone) => return Some(false),
                    Ok(Fate::Unknown) => return None,
                    // It still runs, or the database is starting again.
                    Ok(Fate::Running) | Err(_) => sleep(Duration::from_millis(200)).await,
                }
            }
        };
        timeout(ASK_TIME, ask).await.ok().flatten()
    }
    async fn look(&self, number: i64, before: Instant) -> Result<Fate, Stop> {
        let db = &self.connect(false).await?.client;
        // The statistics begin anew when the database has crashed.
        let sql = "SELECT txid_status($1), extract(epoch FROM clock_timestamp() - stats_reset)::float8 FROM pg_stat_bgwriter";
        let fate = match db.query_one(sql, &[&number]).await {
            Ok(r) => Fate::of(r.get(0), r.get(1), before.elapsed()),
            // Nobody has this number any more, or not yet again.
            Err(e) if e.code().is_some_and(|c| c.code() == "22023") => Fate::Gone,
            Err(e) => return Err(e.into()),
        };
        if fate == Fate::Running {
            // What we sent may still be on its way there. This decides it: either
            // the database is done with it by now, or it never will be.
            db.execute("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE backend_xid::text = ($1::bigint % 4294967296)::text", &[&number]).await?;
        }
        Ok(fate)
    }
    /// Closes the connections that nobody has used for a while, for as long as this
    /// thread runs. It only takes a few milliseconds to open one again.
    pub(crate) async fn rest(&self) {
        loop {
            sleep(UNUSED / 4).await;
            let now = Instant::now();
            let unused = |c: &Rc<Conn>| c.busy.get() == 0 && now.saturating_duration_since(c.since.get()) > UNUSED;
            // While one of these has work, the next visitor may need the others.
            let mut readers = self.readers.borrow_mut();
            if readers.iter().all(unused) {
                readers.clear();
            }
            self.idle.borrow_mut().retain(|c| !unused(c));
            #[cfg(feature = "mysql")]
            self.away.get().into_iter().flatten().for_each(|p| p.rest());
        }
    }
    /// Keeps a connection for the next one who saves something. Without the
    /// place of a writer, only if there would be too few of them.
    fn put_back(&self, conn: Rc<Conn>, writer: bool) {
        conn.since.set(Instant::now());
        let mut idle = self.idle.borrow_mut();
        if !conn.large.get() && (writer || idle.len() < self.writers.available_permits()) {
            idle.push(conn);
        }
    }
}

/// What became of a transaction.
#[derive(Debug, PartialEq)]
enum Fate {
    Saved,
    Gone,
    Running,
    Unknown,
}
impl Fate {
    /// From what the database says about its number, how many seconds ago the
    /// database last crashed (or was new), and how long ago the transaction began.
    /// After a crash, a number that nothing was saved with is given out again. So
    /// it can be of someone else then, but only if ours came to nothing.
    fn of(status: Option<&str>, crashed: Option<f64>, began: Duration) -> Fate {
        let since = crashed.map(|ago| ago <= began.as_secs_f64());
        match (status, since) {
            (Some("aborted"), _) | (Some("in progress"), Some(true)) => Fate::Gone,
            (Some("committed"), Some(false)) => Fate::Saved,
            (Some("in progress"), Some(false)) => Fate::Running,
            _ => Fate::Unknown,
        }
    }
}

/// Whether an error in answer to a commit says that nothing was saved. One that also
/// ends the connection does not: a pool of connections in between says that too when
/// it has lost the database, and then nobody knows how far that was.
fn sure(e: &DbError) -> bool {
    let ends = !matches!(e.parsed_severity(), Some(Severity::Error)) && e.severity() != "ERROR";
    !ends && !e.code().code().starts_with("08")
}

struct Spare(bool);
impl Drop for Spare {
    fn drop(&mut self) {
        if self.0 {
            EXTRA.fetch_sub(1, Relaxed);
        }
    }
}

/// How long the database gets to say what became of a transaction whose answer
/// got lost. It is enough for one that starts again after a crash.
pub(crate) const ASK_TIME: Duration = Duration::from_secs(10);
/// What a visitor hears when nobody could find out whether their work is saved.
/// Not a 503, because then many programs try again by themselves.
pub(crate) const UNSURE: &str = "The server does not know whether this was saved. Look before you try again.";

impl Tx {
    /// Has the database look at everything now that it would only look at in the end:
    /// other programs make rules like that. After this, nothing in here is in the way
    /// of saving.
    #[cfg(feature = "mysql")]
    pub(crate) async fn ready(&self, limit: Duration) -> Result<(), Stop> {
        let look = self.conn.client.batch_execute("SET CONSTRAINTS ALL IMMEDIATE");
        Ok(timeout(limit, look).await.map_err(|_| Stop::Busy)??)
    }
    /// Postgres only waits for the disk when there is something to keep. How long
    /// that takes would tell that something was saved, so for a `steady` answer
    /// there always is. After `limit`, it is asked again in another way.
    pub(crate) async fn commit(mut self, steady: bool, limit: Duration, wrote: Vec<Change>) -> Result<(), Stop> {
        self.wrote = wrote;
        let sql = if steady { "SELECT pg_logical_emit_message(true, 'op', ''); COMMIT" } else { "COMMIT" };
        let why = match timeout(limit, self.conn.client.batch_execute(sql)).await {
            Ok(Ok(())) => {
                self.open = false;
                self.pool.put_back(self.conn.clone(), self.permit.is_some());
                return Ok(());
            }
            // It says so itself.
            Ok(Err(e)) if e.as_db_error().is_some_and(sure) => return Err(e.into()),
            Ok(Err(e)) => why(&e),
            Err(_) => format!("no answer within {} seconds", limit.as_secs()),
        };
        // The answer got lost, and the database may have saved it all the same.
        let saved = match self.number {
            Some(n) => self.pool.saved(n, self.before).await,
            None => None,
        };
        let why = why.escape_debug();
        match saved {
            Some(true) => {
                log!("[note] database: {why} while saving. Asked again, it says that this is saved");
                Ok(())
            }
            Some(false) => {
                log!("[error] database: {why} while saving. Asked again, it says that nothing of this is saved");
                Err(Stop::Busy)
            }
            None => {
                log!("[error] database: {why} while saving. Asked again, it does not say whether this is saved, so it may be");
                Err(Stop::Refused(500, UNSURE))
            }
        }
    }
}

/// Anything that is not an explicit commit (error, panic, timeout, client gone)
/// rolls back.
impl Drop for Tx {
    fn drop(&mut self) {
        if self.open {
            let (conn, pool, permit, aside) = (self.conn.clone(), self.pool.clone(), self.permit.take(), self.aside.take());
            let wrote = std::mem::take(&mut self.wrote);
            tokio::task::spawn_local(async move {
                if conn.client.batch_execute("ROLLBACK").await.is_ok() {
                    pool.put_back(conn, permit.is_some());
                }
                // By now, whatever came before this is saved, or never will be. Unless the
                // connection is gone: then nobody knows, and this is as good a guess as any.
                crate::live::changed(&wrote);
                drop((permit, aside));
            });
        }
    }
}

/// The column of a value that the database refused. The rules that `migrate`
/// makes are called `op_ck_<hash>_<table>_<column>`, unless that was too long.
fn column_of(e: &tokio_postgres::Error) -> Option<&str> {
    let d = e.as_db_error()?;
    let rule = d.constraint().filter(|n| n.len() < 63 && n.starts_with("op_ck_"))?;
    rule.get(23..)?.strip_prefix(d.table()?)?.strip_prefix('_')
}

impl From<tokio_postgres::Error> for Stop {
    fn from(e: tokio_postgres::Error) -> Stop {
        if e.source().is_some_and(|e| e.is::<Unlike>()) {
            return Stop::Invalid("A value is not allowed.".into());
        }
        if e.source().is_some_and(|e| e.is::<Outside>()) {
            return Stop::Invalid(OUTSIDE.into());
        }
        match e.code().map(|c| c.code()) {
            Some("23505" | "40001" | "40P01") => Stop::Conflict,
            // What the row has now is nothing that the new choice may follow. `step` in
            // the compiler makes this.
            Some("22P02") if e.as_db_error().is_some_and(|d| d.message().contains("\"op_step ")) => Stop::Conflict,
            Some("23514" | "22003") => Stop::Invalid(match column_of(&e) {
                Some(column) => format!("The value for {column} is too large or not allowed."),
                None => "A value is too large or not allowed.".into(),
            }),
            Some("23503") => Stop::Invalid("This refers to something that does not exist or is still in use.".into()),
            // An index has little room for a text, and a column of another program
            // can have its own limit.
            Some("54000" | "22001") => Stop::Invalid("A value is too long.".into()),
            // In such a table, this looks after the limits. `kept` in the compiler
            // makes it. Or the text is not one that the type there knows.
            Some("22P02") => Stop::Invalid(match e.as_db_error().and_then(|d| d.message().split_once("\"op_limit ")) {
                Some((_, rest)) => format!("The value for {} is too large or not allowed.", rest.split(' ').next().unwrap_or("")),
                None => "A value is not allowed.".into(),
            }),
            // Too many connections, or it is just starting. Or it ended a wait for
            // what someone else holds, or a query that took too long.
            Some("53300" | "57P03" | "57014" | "55P03") => {
                log!("[busy] database: {}", why(&e).escape_debug());
                Stop::Busy
            }
            _ => internal(&e),
        }
    }
}
fn internal(e: &tokio_postgres::Error) -> Stop {
    Stop::Internal(format!("database: {}", why(e)))
}
/// What went wrong, for the log. By itself the error only says `db error`. Its
/// detail can quote what is in a row, so that is left out.
pub(crate) fn why(e: &tokio_postgres::Error) -> String {
    match (e.as_db_error(), e.source()) {
        (Some(d), _) => format!("{} {}", d.code().code(), crate::one_line(d.message())),
        (None, Some(cause)) => format!("{e}: {cause}"),
        (None, None) => e.to_string(),
    }
}
impl Query {
    /// Why it failed. A number that is too large for its column comes from a
    /// visitor. In a total or a condition it is the calculation that went wrong.
    fn failed(&self, conn: &Conn, e: tokio_postgres::Error) -> Stop {
        match e.code().map(|c| c.code()) {
            Some("22003") if self.sql.starts_with("SELECT") => return internal(&e),
            // Someone changed a column. Prepared again, the query works.
            Some("0A000") => conn.prepared.borrow_mut()[self.id] = None,
            _ => {}
        }
        e.into()
    }
}

impl<'a> Ctx<'a> {
    async fn conn(&self) -> Result<Lease, Stop> {
        if *self.method() == hyper::Method::GET {
            return self.pool.reader().await;
        }
        let open = self.tx.borrow().as_ref().map(|t| t.conn.clone());
        let conn = match open {
            Some(c) => c,
            None => {
                let until = if self.sure() { self.until.get() } else { tokio::time::Instant::now() + PATIENCE };
                let tx = loop {
                    match self.pool.begin(until).await {
                        // The database may only be full, or starting again.
                        Err(_) if self.sure() => tokio::time::sleep(Duration::from_secs(1)).await,
                        tx => break tx?,
                    }
                };
                let conn = tx.conn.clone();
                *self.tx.borrow_mut() = Some(tx);
                if self.sure() {
                    // It may have to wait long for a row that someone else has.
                    // If it can, it leaves its place to others for that.
                    let _ = self.step_aside();
                    self.insist().await?;
                }
                conn
            }
        };
        Ok(Lease { conn, shared: None, done: false })
    }

    /// Before this request waits for something else. If it has begun to save, it
    /// has a connection that everyone else on this thread needs too. So from now
    /// on it counts as one of the spare ones, or it may be one of the few that
    /// keep theirs. It cannot wait for that, because it would keep it meanwhile.
    pub(crate) fn step_aside(&self) -> Result<(), Stop> {
        if self.at_work() {
            return Ok(());
        }
        #[cfg(feature = "mysql")]
        self.step_aside_there()?;
        let mut tx = self.tx.borrow_mut();
        let Some(tx) = tx.as_mut().filter(|t| t.aside.is_none()) else { return Ok(()) };
        let place = Place::take(&WAITING, self.req.visitor(), 1, MAY_WAIT.load(Relaxed)).ok_or(Stop::Busy)?;
        let turn = match ASIDE.clone().try_acquire_owned() {
            Ok(spare) => {
                tx.permit = None;
                spare
            }
            Err(_) => self.pool.patience.clone().try_acquire_owned().map_err(|_| Stop::Busy)?,
        };
        tx.aside = Some((place, turn));
        Ok(())
    }

    /// Postgres ends a statement that waits long for others, and a transaction
    /// in which nothing happens for a while. A request that has to go on gets more
    /// time than it can use, so only its own limit counts.
    pub(crate) async fn insist(&self) -> Result<(), Stop> {
        if self.at_work() {
            return Ok(());
        }
        #[cfg(feature = "mysql")]
        self.insist_there().await?;
        let Some(conn) = self.tx.borrow().as_ref().map(|t| t.conn.clone()) else { return Ok(()) };
        Ok(conn.client.batch_execute("SET LOCAL statement_timeout TO '90s'; SET LOCAL idle_in_transaction_session_timeout TO '90s'").await?)
    }

    /// Ends what this request did, and saves it if all went `well`. The databases of
    /// other programs come first, because only ours can say afterwards what became
    /// of it.
    pub(crate) async fn end(&self, well: bool, limit: Duration) -> Result<(), Stop> {
        let tx = self.tx.borrow_mut().take();
        #[cfg(feature = "mysql")]
        let there = if well { self.save_there(tx.as_ref(), limit).await? } else { vec![] };
        let wrote = self.wrote.borrow().clone();
        let done = match tx {
            Some(tx) if well => tx.commit(self.steady.get().is_some(), limit, wrote).await,
            _ => Ok(()),
        };
        // Whoever only looked there kept others from changing that until now.
        #[cfg(feature = "mysql")]
        self.away.take();
        #[cfg(feature = "mysql")]
        if done.is_err() && !there.is_empty() {
            log!("[error] {} has its part of this request, but nobody knows whether the rest is saved here: {done:?}", there.join(" and "));
            return Err(Stop::Refused(500, UNSURE));
        }
        done
    }

    /// Sends something large piece by piece, among the rest that this request
    /// saves, and then asks for its number. The driver would copy a parameter
    /// twice, and keep that memory for as long as the connection lasts.
    pub(crate) async fn pour(&self, copy: &str, pieces: impl Iterator<Item = Bytes>, number: &str) -> Result<i64, Stop> {
        let c = self.conn().await?;
        let db = &c.conn.client;
        // Unlike for other queries, this counts the time on the way there too. See
        // `insist` for who has more already.
        let sure = self.sure();
        if !sure {
            db.batch_execute("SET LOCAL statement_timeout TO '30s'").await?;
        }
        let mut to = std::pin::pin!(db.copy_in::<_, Bytes>(copy).await?);
        for p in pieces {
            to.send(p).await?;
        }
        to.finish().await?;
        if !sure {
            db.batch_execute("SET LOCAL statement_timeout TO DEFAULT").await?;
        }
        Ok(db.query_one(number, &[]).await?.get(0))
    }

    /// Before a query, or nobody would hear of what changes in between.
    fn looks(&self, q: &Query, p: &[Param<'_>]) {
        if let Some(making) = self.making.borrow().as_ref() {
            making.reads(q.reads, p);
        }
        if let Some(seen) = self.read.borrow_mut().as_mut() {
            seen.add(q.reads, p);
        }
    }
    /// After a query. `id` is that of a row that it has added.
    fn changes(&self, q: &Query, p: &[Param<'_>], id: Option<i64>) {
        if !q.writes.is_empty() {
            crate::live::more(&mut self.wrote.borrow_mut(), q.writes.iter().map(|w| Change::of(w, p, id)));
        }
    }
    /// A page shows something of who is signed in, and not only what is theirs.
    pub fn shows(&self, q: &Query) {
        self.looks(q, &[]);
    }
    pub async fn rows(&self, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        self.looks(q, p);
        let rows = fetch(self.conn().await?, q, p, self.sure()).await?;
        // It gives back what it adds. Without that, there was one like it already.
        let adds = q.writes.iter().any(Write::gives);
        let id = rows.first().filter(|_| adds).and_then(|r| r.try_get(0).ok());
        if !adds || id.is_some() {
            self.changes(q, p, id);
        }
        Ok(rows)
    }
    /// A read that does not open a transaction. Sign-in uses it, so that slow
    /// password hashing never sits on a write connection.
    pub(crate) async fn lookup(&self, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        let open = self.tx.borrow().is_some();
        let c = if open { self.conn().await? } else { self.pool.reader().await? };
        fetch(c, q, p, self.sure()).await
    }
    /// `read` makes a value of the program from a row.
    pub async fn all<T: Copy + 'a>(&self, q: &Query, p: &[Param<'_>], read: impl FromRow<'a, T>) -> Result<&'a [T], Stop> {
        let rows = self.rows(q, p).await?;
        let mut out = List::with_capacity_in(rows.len(), self.arena);
        for r in &rows {
            out.push(read(self.arena, r)?);
        }
        Ok(out.into_bump_slice())
    }
    pub async fn one<T>(&self, q: &Query, p: &[Param<'_>], read: impl FromRow<'a, T>) -> Result<Option<T>, Stop> {
        self.rows(q, p).await?.first().map(|r| read(self.arena, r)).transpose()
    }
    /// One of our own queries, together with all else that this saves.
    pub(crate) async fn own(&self, sql: &str, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        Ok(self.conn().await?.conn.client.query(sql, p).await?)
    }
    pub async fn count(&self, q: &Query, p: &[Param<'_>]) -> Result<i64, Stop> {
        Ok(self.rows(q, p).await?.first().map_or(0, |r| r.get(0)))
    }
    pub async fn exec(&self, q: &Query, p: &[Param<'_>]) -> Result<i64, Stop> {
        let c = self.conn().await?;
        let s = c.conn.statement(q).await?;
        let n = c.conn.client.execute(&s, p).await? as i64;
        // Nobody has to look again when it found nothing to change.
        if n > 0 {
            self.changes(q, p, None);
        }
        Ok(n)
    }
}

impl Pool {
    /// A read that does not belong to any request.
    pub(crate) async fn read(self: &Rc<Self>, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        fetch(self.reader().await?, q, p, false).await
    }
}

async fn fetch(mut c: Lease, q: &Query, p: &[Param<'_>], sure: bool) -> Result<Vec<Row>, Stop> {
    let s = c.conn.statement(q).await?;
    let mut rows = std::pin::pin!(c.conn.client.query_raw(&s, p.iter().copied()).await.map_err(|e| q.failed(&c.conn, e))?);
    // What each row takes besides its data.
    let more = 128 + 24 * s.columns().len();
    let (mut out, mut size, mut held) = (Vec::new(), 0, Held::default());
    while let Some(r) = rows.try_next().await.map_err(|e| q.failed(&c.conn, e))? {
        if r.raw_size_bytes() > LARGE_ROW {
            c.conn.large.set(true);
        }
        size += r.raw_size_bytes() + more;
        if size > MAX_ROWS_SIZE {
            return Err(Stop::Internal("a query returned more than 64 MB".into()));
        }
        if !held.set(size, sure) {
            return Err(Stop::Busy);
        }
        out.push(r);
    }
    c.done = true;
    Ok(out)
}

/// Makes a value of the program from a row. That only fails for a table of
/// another program, because the database looks after what is in ours.
pub trait FromRow<'a, T>: Fn(&'a Bump, &Row) -> Result<T, Stop> {}
impl<'a, T, F: Fn(&'a Bump, &Row) -> Result<T, Stop>> FromRow<'a, T> for F {}

/// What stands in a row for a column that nothing on the page uses, so the query left
/// it out. The compiler sees to it that nobody looks at that.
pub trait Blank {
    const BLANK: Self;
}
macro_rules! blank {
    ($([$($n:tt)*] $t:ty = $v:expr;)*) => { $(impl<$($n)*> Blank for $t { const BLANK: Self = $v; })* };
}
blank! {
    [] i64 = 0;
    [] f64 = 0.0;
    [] bool = false;
    [] Time = Time(0);
    [] Date = Date(0);
    [] TimeOfDay = TimeOfDay(0);
    [] Zone = Zone::known("UTC");
    [] Language = Language(0);
    [] Uuid = Uuid([0; 16]);
    [] FileId = FileId::NONE;
    [] Password<'_> = Password("");
    [const N: u32] Decimal<N> = Decimal(0);
    ['a] &'a str = "";
    ['a, T] &'a [T] = &[];
    [T] Option<T> = None;
}

/// A value that a column can hold. `Raw` and `Out` are what the driver reads
/// and writes.
pub trait Col<'a>: Copy {
    type Raw<'r>: FromSql<'r>;
    type Out: ToSql + Sync + 'a;
    /// `None` for what a column of its type can hold, and the program cannot.
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Option<Self>;
    fn write(self, arena: &'a Bump) -> Self::Out;
}
pub fn col<'a, T: Col<'a>>(arena: &'a Bump, r: &Row, i: usize) -> T {
    match r.try_get(i) {
        Ok(raw) => T::read(arena, raw).expect("the database has a value that the program does not know"),
        Err(e) => unreadable(r, i, &e),
    }
}
#[cold]
fn unreadable(r: &Row, i: usize, e: &tokio_postgres::Error) -> ! {
    let why = std::error::Error::source(e).map_or(e.to_string(), |e| e.to_string());
    panic!("the program cannot read what a row has in the column {:?}: {why}. `migrate` says more", r.columns()[i].name())
}
pub fn bind<'a, T: Col<'a>>(cx: &Ctx<'a>, v: T) -> T::Out {
    v.write(cx.arena)
}

macro_rules! as_it_is {
    ($([$($n:tt)*] $t:ty, $fine:expr;)*) => { $(impl<'a, $($n)*> Col<'a> for $t {
        type Raw<'r> = Self;
        type Out = Self;
        fn read(_: &'a Bump, raw: Self) -> Option<Self> {
            let fine: fn(&Self) -> bool = $fine;
            Some(raw).filter(fine)
        }
        fn write(self, _: &'a Bump) -> Self { self }
    })* };
}
/// A day in the years 1 to 9999.
pub(crate) const DAYS: std::ops::Range<i64> = parse::days(1, 1, 1)..parse::days(10_000, 1, 1);
const DAY: i64 = 86_400_000_000;
as_it_is! {
    [] i64, |_| true;
    [] bool, |_| true;
    [] Uuid, |_| true;
    [const N: u32] Decimal<N>, |_| true;
    [] f64, |n| n.is_finite();
    [] Time, |t| DAYS.contains(&t.0.div_euclid(DAY));
    [] Date, |d| DAYS.contains(&d.0);
    [] TimeOfDay, |t| t.0 < DAY;
}
impl<'a> Col<'a> for &'a str {
    type Raw<'r> = &'r str;
    type Out = &'a str;
    fn read(arena: &'a Bump, raw: &str) -> Option<Self> {
        Some(arena.alloc_str(raw))
    }
    fn write(self, _: &'a Bump) -> &'a str {
        self
    }
}
impl<'a> Col<'a> for Zone {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Option<Self> {
        parse_zone(raw)
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.name()
    }
}
impl<'a> Col<'a> for Language {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Option<Self> {
        parse_language(raw)
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.tag()
    }
}
impl<'a, T: Choice> Col<'a> for T {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Option<Self> {
        T::parse(raw)
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.name()
    }
}
impl<'a, T: Col<'a>> Col<'a> for Option<T> {
    type Raw<'r> = Option<T::Raw<'r>>;
    type Out = Option<T::Out>;
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Option<Self> {
        match raw {
            Some(r) => T::read(arena, r).map(Some),
            None => Some(None),
        }
    }
    fn write(self, arena: &'a Bump) -> Self::Out {
        self.map(|v| v.write(arena))
    }
}
impl<'a, T: Col<'a>> Col<'a> for &'a [T] {
    type Raw<'r> = Vec<T::Raw<'r>>;
    type Out = &'a [T::Out];
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Option<Self> {
        each(arena, raw)
    }
    fn write(self, arena: &'a Bump) -> Self::Out {
        arena.alloc_slice_fill_iter(self.iter().map(|v| v.write(arena)))
    }
}

/// A day or a moment that no program can read is none that it saves or looks
/// for. A table of another program would keep it, and then no page could list
/// that table any more.
#[derive(Debug)]
struct Outside;
pub(crate) const OUTSIDE: &str = "A date is outside the years 1 to 9999.";
impl std::fmt::Display for Outside {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(OUTSIDE)
    }
}
impl Error for Outside {}

/// Numbers that Postgres counts from another moment than we do.
macro_rules! counted {
    ($t:ident, $raw:ty, $start:expr, $type:ident, $fine:expr) => {
        impl ToSql for $t {
            fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
                let fine: fn(&Self) -> bool = $fine;
                if !fine(self) {
                    return Err(Box::new(Outside));
                }
                out.put_slice(&<$raw>::try_from(self.0 - $start)?.to_be_bytes());
                Ok(IsNull::No)
            }
            fn accepts(t: &Type) -> bool {
                *t == Type::$type
            }
            to_sql_checked!();
        }
        impl<'r> FromSql<'r> for $t {
            fn from_sql(_: &Type, raw: &'r [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
                Ok($t(i64::from(<$raw>::from_be_bytes(raw.try_into()?)).saturating_add($start)))
            }
            fn accepts(t: &Type) -> bool {
                *t == Type::$type
            }
        }
    };
}
// Microseconds and days from 2000-01-01, and microseconds from midnight.
counted!(Time, i64, 946_684_800_000_000, TIMESTAMPTZ, |t| DAYS.contains(&t.0.div_euclid(DAY)));
counted!(Date, i32, 10_957, DATE, |d| DAYS.contains(&d.0));
counted!(TimeOfDay, i64, 0, TIME, |_| true);

// ---- outside of requests ------------------------------------------------------

/// How long the database gets to let us in. One that accepts a connection and
/// then says nothing would keep us waiting forever.
const CONNECT_TIME: Duration = Duration::from_secs(10);
/// How long to go on when it has too many connections.
const FREE_TIME: Duration = Duration::from_secs(3);

/// When the computer of the database is gone, nobody says so. Someone who only
/// waits for an answer would wait for two hours, so this asks after a minute. What
/// DATABASE_URL says about it wins.
pub(crate) fn notice_silence(config: &mut Config) {
    if config.get_keepalives_idle() == Config::new().get_keepalives_idle() {
        config.keepalives_idle(Duration::from_secs(30));
    }
    if config.get_keepalives_interval().is_none() {
        config.keepalives_interval(Duration::from_secs(10));
    }
    if config.get_keepalives_retries().is_none() {
        config.keepalives_retries(3);
    }
    if config.get_tcp_user_timeout().is_none() {
        config.tcp_user_timeout(Duration::from_secs(30));
    }
}

/// The same for a connection that we make ourselves.
#[cfg(feature = "mysql")]
pub(crate) fn notice_silence_of(line: &tokio::net::TcpStream) -> std::io::Result<()> {
    let line = socket2::SockRef::from(line);
    let ask = socket2::TcpKeepalive::new().with_time(Duration::from_secs(30)).with_interval(Duration::from_secs(10)).with_retries(3);
    line.set_tcp_keepalive(&ask)?;
    line.set_tcp_user_timeout(Some(Duration::from_secs(30)))
}

/// How often `migrate` looks whether the database is still there, and how long
/// that gets to say something.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_secs(30);

/// Waits for `work`, which can take hours in a large table. But not for a database
/// that has stopped answering anyone: that would be forever.
pub(crate) async fn while_there<T>(to: &Database, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let gone = async {
        loop {
            sleep(LOOK_AGAIN).await;
            // Whatever it says is an answer, also that it has no room for more.
            if timeout(SILENCE, to.reach()).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        done = work => done,
        _ = gone => Err(format!("the database stopped answering: for {} seconds it said nothing, also not to someone new. When it is back, run `migrate` again, which goes on from there", SILENCE.as_secs())),
    }
}

pub(crate) async fn connect(to: &Database) -> Result<Client, String> {
    let silent = |_| format!("cannot reach the database: it did not answer within {} seconds", CONNECT_TIME.as_secs());
    let start = Instant::now();
    let (client, connection) = loop {
        match timeout(CONNECT_TIME, to.reach()).await.map_err(silent)? {
            Ok(new) => break new,
            // The database still counts one for a moment after it was closed.
            Err(e) if e.code().is_some_and(|c| c.code() == "53300") && start.elapsed() < FREE_TIME => sleep(Duration::from_millis(100)).await,
            Err(e) => return Err(format!("cannot reach the database: {}", to.trouble(&e))),
        }
    };
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// How many connections the database gives this program, over all its servers.
pub(crate) async fn allowed(client: &Client) -> Option<usize> {
    let sql = "SELECT least(current_setting('max_connections')::int - current_setting('superuser_reserved_connections')::int \
               - coalesce(current_setting('reserved_connections', true)::int, 0), nullif(r.rolconnlimit, -1), nullif(d.datconnlimit, -1)) \
               FROM pg_roles r, pg_database d WHERE r.rolname = session_user AND d.datname = current_database()";
    client.query_one(sql, &[]).await.ok()?.try_get::<_, i32>(0).ok()?.try_into().ok()
}

/// Time zones that the program knows and the database does not. It has a list of
/// its own, which can be older.
pub(crate) async fn unknown_zones(client: &Client) -> Vec<String> {
    let ours: Vec<&str> = crate::parse::zones().map(|z| z.1).collect();
    let sql = "SELECT DISTINCT z FROM unnest($1::text[]) z WHERE z NOT IN (SELECT name FROM pg_timezone_names) ORDER BY z";
    client.query(sql, &[&ours]).await.map_or(vec![], |all| all.iter().map(|r| r.get(0)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of another program would keep any day, so these never get there.
    #[test]
    fn days_outside_the_years_are_not_sent() {
        let (first, last) = (parse::days(1, 1, 1), parse::days(9999, 12, 31));
        let sent = |v: &dyn ToSql, t: Type| v.to_sql_checked(&t, &mut BytesMut::new()).map(|_| ()).map_err(|e| e.is::<Outside>());
        for (day, fine) in [(first, Ok(())), (last, Ok(())), (first - 1, Err(true)), (last + 1, Err(true)), (i64::MAX, Err(true))] {
            assert_eq!(sent(&Date(day), Type::DATE), fine, "{day}");
            assert_eq!(sent(&[Some(Date(0)), Some(Date(day))].as_slice(), Type::DATE_ARRAY), fine, "{day}");
        }
        for (moment, fine) in [(first * DAY, Ok(())), (last * DAY + DAY - 1, Ok(())), (first * DAY - 1, Err(true)), (last * DAY + DAY, Err(true)), (i64::MIN, Err(true))] {
            assert_eq!(sent(&Time(moment), Type::TIMESTAMPTZ), fine, "{moment}");
        }
    }

    /// What the database says of a number, a while after its answer got lost.
    #[test]
    fn what_became_of_it() {
        let year = Some(3e7);
        for (status, crashed, fate) in [
            (Some("committed"), year, Fate::Saved),
            (Some("aborted"), year, Fate::Gone),
            (Some("in progress"), year, Fate::Running),
            // Since then the database crashed, so the number may be of someone else by now.
            (Some("committed"), Some(2.0), Fate::Unknown),
            (Some("aborted"), Some(2.0), Fate::Gone),
            (Some("in progress"), Some(2.0), Fate::Gone),
            // It has forgotten the number, or does not say when it crashed.
            (None, year, Fate::Unknown),
            (Some("committed"), None, Fate::Unknown),
            (Some("in progress"), None, Fate::Unknown),
        ] {
            assert_eq!(Fate::of(status, crashed, Duration::from_secs(5)), fate, "{status:?} {crashed:?}");
        }
    }
}
