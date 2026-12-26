//! Postgres. SQL text is always a constant from the compiler; values are always
//! bound parameters.
use crate::limits::{Held, Place, Places};
use crate::{parse_language, parse_zone, Choice, Ctx, Date, Decimal, Language, List, Stop, Time, TimeOfDay, Zone};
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
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Client, Config, NoTls, Row, SimpleQueryMessage, Statement, Transaction};

pub type Param<'p> = &'p (dyn ToSql + Sync);

pub struct Query {
    pub id: usize,
    pub sql: &'static str,
}

pub trait FromRow<'a>: Copy {
    fn from_row(arena: &'a Bump, row: &Row) -> Self;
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

/// A connection in use for one query.
struct Lease {
    conn: Rc<Conn>,
    shared: bool,
    done: bool,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if !self.shared {
            return;
        }
        let conn = self.conn.clone();
        if self.done {
            return conn.release();
        }
        // The request went away but Postgres is still working. An empty query
        // is answered after it, which is when the connection is free again.
        tokio::task::spawn_local(async move {
            let _ = conn.client.simple_query("").await;
            conn.release();
        });
    }
}

impl Conn {
    fn lease(self: Rc<Self>) -> Lease {
        if self.busy.get() == 0 {
            self.since.set(Instant::now());
        }
        self.busy.set(self.busy.get() + 1);
        Lease { conn: self, shared: true, done: false }
    }
    fn release(&self) {
        self.busy.set(self.busy.get() - 1);
        self.since.set(Instant::now());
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
    config: Config,
    readers: RefCell<Vec<Rc<Conn>>>,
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
}

pub struct Tx {
    conn: Rc<Conn>,
    pool: Rc<Pool>,
    /// The place of a writer. `None` once it is left to someone else.
    permit: Option<OwnedSemaphorePermit>,
    /// What lets it wait for something else, from the first time until the end.
    aside: Option<(Place, OwnedSemaphorePermit)>,
    open: bool,
    /// The number that the database gave it, and when it had not begun yet. To
    /// ask what became of it, in case the answer gets lost.
    number: Option<i64>,
    before: Instant,
}

impl Pool {
    pub fn new(config: Config, readers: usize, extra: usize, writers: usize, patient: usize) -> Rc<Pool> {
        Rc::new(Pool {
            config,
            readers: RefCell::new(Vec::new()),
            base: readers,
            extra,
            connecting: Mutex::new(()),
            retry: Cell::new(Instant::now()),
            idle: RefCell::new(Vec::new()),
            writers: Arc::new(Semaphore::new(writers)),
            patience: Arc::new(Semaphore::new(patient)),
        })
    }

    async fn connect(&self, extra: bool) -> Result<Rc<Conn>, Stop> {
        let (client, connection) = self.config.connect(NoTls).await?;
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

    async fn reader(&self) -> Result<Lease, Stop> {
        if let Some(c) = self.pick(false) {
            return Ok(c.lease());
        }
        let _one_at_a_time = self.connecting.lock().await;
        if let Some(c) = self.pick(false) {
            return Ok(c.lease());
        }
        let extra = self.readers.borrow().len() >= self.base;
        if extra && EXTRA.fetch_add(1, Relaxed) >= self.extra {
            EXTRA.fetch_sub(1, Relaxed);
            return self.pick(true).map(Conn::lease).ok_or(Stop::Busy);
        }
        // Gives the spare's place back if connecting fails or is cancelled.
        let mut place = Spare(extra);
        match self.connect(extra).await {
            Ok(c) => {
                place.0 = false;
                self.readers.borrow_mut().push(c.clone());
                Ok(c.lease())
            }
            Err(e) => {
                self.retry.set(Instant::now() + Duration::from_secs(1));
                self.pick(true).map(Conn::lease).ok_or(e)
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
        let mut tx = Tx { conn, pool: self.clone(), permit: Some(permit), aside: None, open: true, number: None, before: Instant::now() };
        let said = tx.conn.client.simple_query("BEGIN; SELECT txid_current()").await?;
        tx.number = said.iter().find_map(|m| if let SimpleQueryMessage::Row(r) = m { r.get(0)?.parse().ok() } else { None });
        Ok(tx)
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
    /// Postgres only waits for the disk when there is something to keep. How long
    /// that takes would tell that something was saved, so for a `steady` answer
    /// there always is. After `limit`, it is asked again in another way.
    pub(crate) async fn commit(mut self, steady: bool, limit: Duration) -> Result<(), Stop> {
        let sql = if steady { "SELECT pg_logical_emit_message(true, 'op', ''); COMMIT" } else { "COMMIT" };
        let why = match timeout(limit, self.conn.client.batch_execute(sql)).await {
            Ok(Ok(())) => {
                self.open = false;
                self.pool.put_back(self.conn.clone(), self.permit.is_some());
                return Ok(());
            }
            // It says so itself.
            Ok(Err(e)) if e.as_db_error().is_some() => return Err(e.into()),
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
            tokio::task::spawn_local(async move {
                if conn.client.batch_execute("ROLLBACK").await.is_ok() {
                    pool.put_back(conn, permit.is_some());
                }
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
        match e.code().map(|c| c.code()) {
            Some("23505" | "40001" | "40P01") => Stop::Conflict,
            Some("23514" | "22003") => Stop::Invalid(match column_of(&e) {
                Some(column) => format!("The value for {column} is too large or not allowed."),
                None => "A value is too large or not allowed.".into(),
            }),
            Some("23503") => Stop::Invalid("This refers to something that does not exist or is still in use.".into()),
            // An index has little room for a text.
            Some("54000") => Stop::Invalid("A value is too long.".into()),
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
        (Some(d), _) => format!("{} {}", d.code().code(), d.message()),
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
        Ok(Lease { conn, shared: false, done: false })
    }

    /// Before this request waits for something else. If it has begun to save, it
    /// has a connection that everyone else on this thread needs too. So from now
    /// on it counts as one of the spare ones, or it may be one of the few that
    /// keep theirs. It cannot wait for that, because it would keep it meanwhile.
    pub(crate) fn step_aside(&self) -> Result<(), Stop> {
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
        let Some(conn) = self.tx.borrow().as_ref().map(|t| t.conn.clone()) else { return Ok(()) };
        Ok(conn.client.batch_execute("SET LOCAL statement_timeout TO '90s'; SET LOCAL idle_in_transaction_session_timeout TO '90s'").await?)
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

    pub async fn rows(&self, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        fetch(self.conn().await?, q, p, self.sure()).await
    }
    /// A read that does not open a transaction. Sign-in uses it, so that slow
    /// password hashing never sits on a write connection.
    pub(crate) async fn lookup(&self, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        let open = self.tx.borrow().is_some();
        let c = if open { self.conn().await? } else { self.pool.reader().await? };
        fetch(c, q, p, self.sure()).await
    }
    pub async fn all<T: FromRow<'a> + 'a>(&self, q: &Query, p: &[Param<'_>]) -> Result<&'a [T], Stop> {
        let rows = self.rows(q, p).await?;
        let mut out = List::with_capacity_in(rows.len(), self.arena);
        out.extend(rows.iter().map(|r| T::from_row(self.arena, r)));
        Ok(out.into_bump_slice())
    }
    pub async fn one<T: FromRow<'a>>(&self, q: &Query, p: &[Param<'_>]) -> Result<Option<T>, Stop> {
        let rows = self.rows(q, p).await?;
        Ok(rows.first().map(|r| T::from_row(self.arena, r)))
    }
    pub async fn count(&self, q: &Query, p: &[Param<'_>]) -> Result<i64, Stop> {
        Ok(self.rows(q, p).await?.first().map_or(0, |r| r.get(0)))
    }
    pub async fn exec(&self, q: &Query, p: &[Param<'_>]) -> Result<i64, Stop> {
        let c = self.conn().await?;
        let s = c.conn.statement(q).await?;
        Ok(c.conn.client.execute(&s, p).await? as i64)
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

/// A value that a column can hold. `Raw` and `Out` are what the driver reads
/// and writes.
pub trait Col<'a>: Copy {
    type Raw<'r>: FromSql<'r>;
    type Out: ToSql + Sync + 'a;
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Self;
    fn write(self, arena: &'a Bump) -> Self::Out;
}
pub fn col<'a, T: Col<'a>>(arena: &'a Bump, r: &Row, i: usize) -> T {
    T::read(arena, r.get(i))
}
pub fn bind<'a, T: Col<'a>>(cx: &Ctx<'a>, v: T) -> T::Out {
    v.write(cx.arena)
}

macro_rules! as_it_is {
    ($([$($n:tt)*] $t:ty),*) => { $(impl<'a, $($n)*> Col<'a> for $t {
        type Raw<'r> = Self;
        type Out = Self;
        fn read(_: &'a Bump, raw: Self) -> Self { raw }
        fn write(self, _: &'a Bump) -> Self { self }
    })* };
}
as_it_is!([] i64, [] f64, [] bool, [] Time, [] Date, [] TimeOfDay, [const N: u32] Decimal<N>);
impl<'a> Col<'a> for &'a str {
    type Raw<'r> = &'r str;
    type Out = &'a str;
    fn read(arena: &'a Bump, raw: &str) -> Self {
        arena.alloc_str(raw)
    }
    fn write(self, _: &'a Bump) -> &'a str {
        self
    }
}
impl<'a> Col<'a> for Zone {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Self {
        parse_zone(raw).expect("unknown time zone in the database")
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.name()
    }
}
impl<'a> Col<'a> for Language {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Self {
        parse_language(raw).expect("unknown language in the database")
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.tag()
    }
}
impl<'a, T: Choice> Col<'a> for T {
    type Raw<'r> = &'r str;
    type Out = &'static str;
    fn read(_: &'a Bump, raw: &str) -> Self {
        T::parse(raw).expect("unknown choice in the database")
    }
    fn write(self, _: &'a Bump) -> &'static str {
        self.name()
    }
}
impl<'a, T: Col<'a>> Col<'a> for Option<T> {
    type Raw<'r> = Option<T::Raw<'r>>;
    type Out = Option<T::Out>;
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Self {
        raw.map(|r| T::read(arena, r))
    }
    fn write(self, arena: &'a Bump) -> Self::Out {
        self.map(|v| v.write(arena))
    }
}
impl<'a, T: Col<'a>> Col<'a> for &'a [T] {
    type Raw<'r> = Vec<T::Raw<'r>>;
    type Out = &'a [T::Out];
    fn read(arena: &'a Bump, raw: Self::Raw<'_>) -> Self {
        arena.alloc_slice_fill_iter(raw.into_iter().map(|r| T::read(arena, r)))
    }
    fn write(self, arena: &'a Bump) -> Self::Out {
        arena.alloc_slice_fill_iter(self.iter().map(|v| v.write(arena)))
    }
}

/// Numbers that Postgres counts from another moment than we do.
macro_rules! counted {
    ($t:ident, $raw:ty, $start:expr, $type:ident) => {
        impl ToSql for $t {
            fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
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
counted!(Time, i64, 946_684_800_000_000, TIMESTAMPTZ);
counted!(Date, i32, 10_957, DATE);
counted!(TimeOfDay, i64, 0, TIME);

// ---- schema -----------------------------------------------------------------

pub struct Column {
    pub name: &'static str,
    /// Its type, written the way Postgres does.
    pub sql: &'static str,
    /// Whether that is a mail address, or a list of them.
    pub email: bool,
    pub null: bool,
    pub unique: bool,
    pub default: Option<&'static str>,
    pub check: Option<&'static str>,
    /// Referenced table, and whether deleting it deletes this row.
    pub refs: Option<(&'static str, bool)>,
}
pub struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
    /// What comes after the table's name, as SQL.
    pub indexes: &'static [&'static str],
    /// Column lists, as SQL.
    pub uniques: &'static [&'static str],
    /// Whether the program adds rows.
    pub inserts: bool,
}

/// An index or constraint the program needs. The name contains a hash of the
/// definition, so names cannot clash and a change gets a new name.
struct Rule {
    table: &'static str,
    name: String,
    /// What adds it, without the semicolon.
    sql: String,
    /// For a rule about what is in a column: which one, the table it refers to,
    /// and a query that tells whether some row breaks the rule.
    about: Option<(&'static str, Option<&'static str>, String)>,
}

fn rules(tables: &[Table]) -> Vec<Rule> {
    let mut out = Vec::new();
    for t in tables {
        let table = t.name;
        // The columns that a definition names.
        let named = |sql: &str| sql.split('"').skip(1).step_by(2).collect::<Vec<_>>().join("_");
        let mut add = |kind: &str, on: &str, about: Option<(&'static str, Option<&'static str>, String)>, make: &dyn Fn(&str) -> String| {
            let id = format!("{table}\n{on}\n{};", make(""));
            let h = id.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            let mut name = format!("op_{kind}_{h:016x}_{table}_{on}");
            // Postgres would cut it here anyway.
            name.truncate(63);
            // `index .owner` asks for what every Id column gets anyway.
            if !out.iter().any(|r: &Rule| r.name == name) {
                out.push(Rule { table, sql: make(&name), name, about });
            }
        };
        for c in t.columns {
            let n = c.name;
            if let Some(check) = c.check {
                let wrong = format!("SELECT EXISTS (SELECT FROM \"{table}\" WHERE NOT ({check}))");
                add("ck", n, Some((n, None, wrong)), &|name| format!("ALTER TABLE \"{table}\" ADD CONSTRAINT \"{name}\" CHECK ({check})"));
            }
            if c.unique {
                add("uq", n, None, &|name| format!("CREATE UNIQUE INDEX \"{name}\" ON \"{table}\" (\"{n}\")"));
            }
            if let Some((to, cascade)) = c.refs {
                let del = if cascade { " ON DELETE CASCADE" } else { "" };
                let wrong = format!("SELECT EXISTS (SELECT FROM \"{table}\" t WHERE t.\"{n}\" IS NOT NULL AND NOT EXISTS (SELECT FROM \"{to}\" o WHERE o.id = t.\"{n}\"))");
                add("fk", n, Some((n, Some(to), wrong)), &|name| {
                    format!("ALTER TABLE \"{table}\" ADD CONSTRAINT \"{name}\" FOREIGN KEY (\"{n}\") REFERENCES \"{to}\"(id){del}")
                });
                add("ix", n, None, &|name| format!("CREATE INDEX \"{name}\" ON \"{table}\" (\"{n}\")"));
            }
        }
        for on in t.indexes {
            add("ix", &named(on), None, &|name| format!("CREATE INDEX \"{name}\" ON \"{table}\" {on}"));
        }
        for cols in t.uniques {
            add("uq", &named(cols), None, &|name| format!("CREATE UNIQUE INDEX \"{name}\" ON \"{table}\" ({cols})"));
        }
    }
    out
}

/// Our indexes and constraints that exist: (table, name, is a constraint, holds
/// for every row). The whole pattern has to fit, because other people's names can
/// start with `op_`.
const EXISTING: &str = "SELECT t.relname::text, k.conname::text, true, k.convalidated FROM pg_constraint k \
     JOIN pg_class t ON t.oid = k.conrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
     WHERE n.nspname = current_schema() AND k.contype IN ('c', 'f') AND k.conname ~ '^op_(ck|fk)_[0-9a-f]{16}_' \
     UNION ALL SELECT t.relname::text, i.relname::text, false, true FROM pg_index x \
     JOIN pg_class i ON i.oid = x.indexrelid JOIN pg_class t ON t.oid = x.indrelid \
     JOIN pg_namespace n ON n.oid = t.relnamespace \
     WHERE n.nspname = current_schema() AND NOT x.indisprimary AND i.relname ~ '^op_(uq|ix)_[0-9a-f]{16}_'";

/// Every column we may use: (table, column, type, can be empty, is in a plain
/// table). For a domain, the type that it is made of. Only for exact numbers does
/// the size matter.
const COLUMNS: &str = "SELECT t.relname::text, a.attname::text, format_type(b.oid, CASE WHEN b.oid IN ('numeric'::regtype, 'numeric[]'::regtype) \
     THEN CASE y.typtype WHEN 'd' THEN y.typtypmod ELSE a.atttypmod END END), NOT (a.attnotnull OR y.typtype = 'd' AND y.typnotnull), t.relkind = 'r' \
     FROM pg_attribute a JOIN pg_class t ON t.oid = a.attrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
     JOIN pg_type y ON y.oid = a.atttypid JOIN pg_type b ON b.oid = CASE y.typtype WHEN 'd' THEN y.typbasetype ELSE y.oid END \
     WHERE n.nspname = current_schema() AND t.relkind IN ('r', 'p', 'v', 'f') AND a.attnum > 0 AND NOT a.attisdropped \
     AND has_column_privilege(t.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES')";

/// Columns that whoever adds a row has to fill in: (table, column). A trigger
/// may do that, so tables with one that runs before inserts are left out.
const REQUIRED: &str = "SELECT t.relname::text, a.attname::text FROM pg_attribute a \
     JOIN pg_class t ON t.oid = a.attrelid JOIN pg_namespace n ON n.oid = t.relnamespace JOIN pg_type y ON y.oid = a.atttypid \
     WHERE n.nspname = current_schema() AND t.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped \
     AND a.attnotnull AND NOT a.atthasdef AND a.attidentity = '' AND y.typdefault IS NULL \
     AND NOT EXISTS (SELECT FROM pg_trigger g WHERE g.tgrelid = t.oid AND NOT g.tgisinternal AND (g.tgtype & 7) = 7)";

/// How long the database gets to let us in. One that accepts a connection and
/// then says nothing would keep us waiting forever.
const CONNECT_TIME: Duration = Duration::from_secs(10);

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

/// How often `migrate` looks whether the database is still there, and how long
/// that gets to say something.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_secs(30);

/// Waits for `work`, which can take hours in a large table. But not for a database
/// that has stopped answering anyone: that would be forever.
pub(crate) async fn while_there<T>(config: &Config, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let gone = async {
        loop {
            sleep(LOOK_AGAIN).await;
            // Whatever it says is an answer, also that it has no room for more.
            if timeout(SILENCE, config.connect(NoTls)).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        done = work => done,
        _ = gone => Err(format!("the database stopped answering: for {} seconds it said nothing, also not to someone new. When it is back, run `migrate` again, which goes on from there", SILENCE.as_secs())),
    }
}

pub async fn connect(config: &Config) -> Result<Client, String> {
    let silent = |_| format!("cannot reach the database: it did not answer within {} seconds", CONNECT_TIME.as_secs());
    let (client, connection) = timeout(CONNECT_TIME, config.connect(NoTls)).await.map_err(silent)?.map_err(|e| format!("cannot reach the database: {}", why(&e)))?;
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

/// What `migrate` says when it did not get to a table in time.
const BUSY: &str = "migration refused: other programs kept a table busy. Try again.";

fn refused(e: tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(d) if d.code().code() == "55P03" => BUSY.into(),
        Some(d) => format!("migration refused: {}", d.message()),
        None => why(&e),
    }
}

/// Two servers starting at once take turns. After that, do not wait long for a
/// table: everyone else who wants to use it has to wait behind us.
async fn turn(client: &mut Client) -> Result<Transaction<'_>, String> {
    let tx = client.transaction().await.map_err(refused)?;
    tx.batch_execute("SELECT pg_advisory_xact_lock(7310577101); SET LOCAL lock_timeout = '5s'").await.map_err(refused)?;
    Ok(tx)
}

/// Makes the functions that rules look up names with. Only names from our list
/// pass: alone, all of a list, or all of a list in JSON.
async fn add_functions(client: &mut Client, tables: &[Table]) -> Result<(), String> {
    let used = |name: &str| tables.iter().flat_map(|t| t.columns).any(|c| c.check.is_some_and(|c| c.contains(name)));
    for (name, keys) in [crate::parse::known(true), crate::parse::known(false)].into_iter().filter(|(name, _)| used(name)) {
        let tx = turn(client).await?;
        let there = "SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = current_schema() AND p.proname = $1";
        let kinds = [("text", "? v"), ("text[]", "?& v"), ("jsonb", "?& ARRAY(SELECT jsonb_array_elements_text(v))")];
        if tx.query_one(there, &[&name]).await.map_err(refused)?.get::<_, i64>(0) < kinds.len() as i64 {
            // Postgres keeps the list ready for as long as a connection lasts,
            // which it only does in this language.
            let all = kinds.map(|(of, test)| format!(
                "CREATE OR REPLACE FUNCTION {name}(v {of}) RETURNS boolean LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$ BEGIN RETURN '{keys}'::jsonb {test}; END $$;\n\
                 GRANT EXECUTE ON FUNCTION {name}({of}) TO PUBLIC;\n"
            ));
            tx.batch_execute(&all.concat()).await.map_err(refused)?;
        }
        tx.commit().await.map_err(refused)?;
    }
    Ok(())
}

/// Adds what is missing, and replaces our own indexes and constraints that
/// changed. Never drops a table or a column. `migrate add` only adds: during an
/// update, the version that still has the visitors needs its own rules until the
/// new one has shown that it works. A plain `migrate` after that takes them out.
pub async fn migrate(client: &mut Client, tables: &[Table], how: Option<&str>) -> Result<(), String> {
    let only_add = match how {
        None => false,
        Some("add") => true,
        Some(other) => return Err(format!("there is no `migrate {other}`. Use `migrate`, or `migrate add`, which leaves what an older version of the program needs.")),
    };
    let rules = rules(tables);
    let (columns, found) = (client.query(COLUMNS, &[]).await.map_err(refused)?, client.query(EXISTING, &[]).await.map_err(refused)?);
    let unfit = unfit(&columns, tables);
    if !unfit.is_empty() {
        return Err(mismatch(&unfit, true));
    }
    add_functions(client, tables).await?;
    // Adding a rule keeps everyone out of the table while Postgres looks at all
    // of its rows. So look for one that breaks it first, which bothers nobody.
    let there = |table: &str, column: &str| columns.iter().any(|r| r.get::<_, &str>(0) == table && r.get::<_, &str>(1) == column);
    for r in rules.iter().filter(|r| !found.iter().any(|f| f.get::<_, &str>(0) == r.table && f.get::<_, &str>(1) == r.name)) {
        let Some((column, to, wrong)) = &r.about else { continue };
        if !there(r.table, column) || to.is_some_and(|to| !there(to, "id")) {
            continue;
        }
        if client.query_one(wrong, &[]).await.map_err(refused)?.get(0) {
            return Err(format!("migration refused: what the program needs in {}.{column} is violated by some row. Nothing was changed. Correct those rows, or change the program.", r.table));
        }
    }

    // An index on columns that are there comes first, in a step of its own. On a
    // large table that takes long, and meanwhile others can still read it. In
    // one step with a new column they could not: that keeps everyone out.
    let tx = turn(client).await?;
    let (columns, found) = (tx.query(COLUMNS, &[]).await.map_err(refused)?, tx.query(EXISTING, &[]).await.map_err(refused)?);
    let ready = |r: &&Rule| {
        // The names in quotes after the table.
        let mut on = r.sql.split('"').skip(5).step_by(2).peekable();
        r.about.is_none() && on.peek().is_some() && on.all(|c| columns.iter().any(|f| f.get::<_, &str>(0) == r.table && f.get::<_, &str>(1) == c))
    };
    let early: Vec<&Rule> = rules.iter().filter(|r| !found.iter().any(|f| f.get::<_, &str>(0) == r.table && f.get::<_, &str>(1) == r.name)).filter(ready).collect();
    if !early.is_empty() {
        tx.batch_execute(&early.iter().map(|r| format!("{};\n", r.sql)).collect::<String>()).await.map_err(refused)?;
        tx.commit().await.map_err(refused)?;
    } else {
        drop(tx);
    }

    let files = tables.iter().any(|t| t.name == crate::FILES_TABLE.name);
    if let Err(e) = change(client, tables, &rules, only_add, files).await {
        // After a busy table, whoever tries again finds these indexes made. After
        // anything else, the version of the program that runs goes on as it is,
        // and a new `unique` would refuse what it saves. So they go again.
        if e != BUSY && !early.is_empty() {
            let undo: String = early.iter().map(|r| format!("DROP INDEX IF EXISTS \"{}\";\n", r.name)).collect();
            // In a turn of its own, which does not wait long for a table either.
            let undone = async {
                let tx = turn(client).await?;
                tx.batch_execute(&undo).await.map_err(refused)?;
                tx.commit().await.map_err(refused)
            };
            if undone.await.is_err() {
                return Err(format!("{}. The indexes that were made before it are still there. `migrate` of the version that runs now takes them out.", e.trim_end_matches('.')));
            }
        }
        return Err(e);
    }
    // Every time, because an earlier run may have been interrupted.
    if signing_in(tables) {
        client.batch_execute("UPDATE op_session s SET password = sha256(convert_to(u.\"password\", 'UTF8')) FROM \"user\" u WHERE u.id = s.user_id AND s.password = '\\x00'").await.map_err(refused)?;
    }
    // Files from before still are.
    if files {
        client.batch_execute("UPDATE op_file SET data = data || '' WHERE pg_column_size(data) < octet_length(data)").await.map_err(refused)?;
    }
    for t in tables {
        for c in t.columns.iter().filter(|c| c.email) {
            // Without this, only the few who have such an address notice.
            if let Err(e) = known_addresses(client, t.name, c).await {
                log!("[note] Mail addresses in {}.{} with letters outside of English after the `@` stay as they are: {}", t.name, c.name, why(&e));
            }
        }
    }

    // Others can read and save while this looks at all rows. It also finishes
    // what an earlier run did not get to.
    loop {
        let tx = turn(client).await?;
        let found = tx.query(EXISTING, &[]).await.map_err(refused)?;
        let unsure = |r: &&Rule| found.iter().any(|f| f.get::<_, &str>(0) == r.table && f.get::<_, &str>(1) == r.name && !f.get::<_, bool>(3));
        let Some(r) = rules.iter().find(unsure) else { break };
        tx.batch_execute(&format!("ALTER TABLE \"{}\" VALIDATE CONSTRAINT \"{}\"", r.table, r.name)).await.map_err(refused)?;
        tx.commit().await.map_err(refused)?;
    }
    verify(client, tables).await
}

/// Earlier versions kept `ann@bücher.example` as it was typed. A form gives the
/// name that mail servers know now, and with that Ann would not be found.
async fn known_addresses(client: &Client, table: &str, c: &Column) -> Result<(), tokio_postgres::Error> {
    let (n, many) = (c.name, c.sql.ends_with("[]"));
    let (all, text) = if many { (format!("\"{n}\""), format!("array_to_string(\"{n}\", ' ')")) } else { (format!("ARRAY[\"{n}\"]"), format!("\"{n}\"")) };
    // Only what is not English takes more than one byte for a letter.
    let find = format!("SELECT id::bigint, {all}::text[] FROM \"{table}\" WHERE id > $1 AND octet_length({text}) <> char_length({text}) ORDER BY id LIMIT 1000");
    let change = format!("UPDATE \"{table}\" SET \"{n}\" = {} WHERE id = $1 AND {all}::text[] = $3::text[]", if many { "$2::text[]" } else { "($2::text[])[1]" });
    let mut last = 0i64;
    loop {
        let rows = client.query(&find, &[&last]).await?;
        for r in &rows {
            let old: Vec<&str> = r.get(1);
            last = r.get(0);
            let new: Vec<String> = old.iter().map(|a| crate::address::known(a).unwrap_or(a.to_string())).collect();
            if new == old {
                continue;
            }
            match client.execute(&change, &[&last, &new, &old]).await {
                Err(e) if e.code().is_some_and(|c| c.code() == "23505") => log!("[note] {table}.{n} of row {last} stays as it is, because another row has the same mail address, written the way mail servers do."),
                done => _ = done?,
            }
        }
        if rows.len() < 1000 {
            return Ok(());
        }
    }
}

/// The step of `migrate` that changes tables: new ones, new columns, and the
/// rules. All of it happens, or none.
async fn change(client: &mut Client, tables: &[Table], rules: &[Rule], only_add: bool, files: bool) -> Result<(), String> {
    use std::fmt::Write;
    let tx = turn(client).await?;
    let found = tx.query(COLUMNS, &[]).await.map_err(refused)?;
    let exists = |t: &Table, c: &Column| found.iter().any(|r| r.get::<_, &str>(0) == t.name && r.get::<_, &str>(1) == c.name);
    let mut sql = String::new();
    for t in tables {
        let _ = writeln!(sql, "CREATE TABLE IF NOT EXISTS \"{}\" (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);", t.name);
    }
    for t in tables {
        // Even asking for a column that exists would lock the table.
        for c in t.columns.iter().filter(|c| !exists(t, c)) {
            let null = if c.null { "" } else { " NOT NULL" };
            // Without this, text sorts differently on every server. The program
            // itself compares it like this too.
            let order = if c.sql == "text" { " COLLATE \"C\"" } else { "" };
            // For the rows that are there, and for others who add some. The
            // program writes its defaults itself, because they can change.
            let default = c.default.map(|d| format!(" DEFAULT {d}")).unwrap_or_default();
            let _ = writeln!(sql, "ALTER TABLE \"{}\" ADD COLUMN \"{}\" {}{order}{null}{default};", t.name, c.name, c.sql);
            // An insert leaves this column out once the program has no default
            // for it, and then it has to stay empty.
            if c.null && c.default.is_some() {
                let _ = writeln!(sql, "ALTER TABLE \"{}\" ALTER COLUMN \"{}\" DROP DEFAULT;", t.name, c.name);
            }
        }
    }
    let has = |table: &str, column: &str| found.iter().any(|r| r.get::<_, &str>(0) == table && r.get::<_, &str>(1) == column);
    let sessions = has("op_session", "token");
    if tables.iter().any(|t| t.name == "user") && !sessions {
        sql.push_str(
            "CREATE TABLE op_session (token bytea PRIMARY KEY, user_id bigint NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE, expires timestamptz NOT NULL, password bytea);\n\
             CREATE INDEX op_session_user_ix ON op_session (user_id);\n\
             CREATE INDEX op_session_expires_ix ON op_session (expires);\n",
        );
    }
    let old_sessions = sessions && signing_in(tables) && !has("op_session", "password");
    let old_tokens = tables.iter().any(|t| t.name == "op_token") && has("op_token", "hash") && !has("op_token", "account");
    // Whoever is signed in can stay, and links in mail still work. There can be
    // many sessions, and every signed-in page needs one. So here they only get a
    // mark that says that they are from before, which Postgres does all at once.
    if old_sessions {
        sql.push_str("ALTER TABLE op_session ADD COLUMN password bytea DEFAULT '\\x00';\nALTER TABLE op_session ALTER COLUMN password DROP DEFAULT;\n");
    }
    if old_tokens {
        sql.push_str("UPDATE op_token t SET account = sha256(convert_to(u.\"password\" || ' ' || u.\"email\", 'UTF8')) FROM \"user\" u WHERE u.id = t.user_id;\n");
    }
    // Compressed, Postgres would have to unpack a file from its start for every
    // piece that someone asks for.
    if files {
        let packed = "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid = to_regclass('op_file') AND attname = 'data' AND attstorage = 'e')";
        if !tx.query_one(packed, &[]).await.map_err(refused)?.get::<_, bool>(0) {
            sql.push_str("ALTER TABLE op_file ALTER COLUMN data SET STORAGE EXTERNAL;\n");
        }
    }
    tx.batch_execute(&sql).await.map_err(refused)?;

    let filled = |table: &str| found.iter().any(|r| r.get::<_, &str>(0) == table && r.get(4));
    let found = tx.query(EXISTING, &[]).await.map_err(refused)?;
    let found: Vec<(&str, &str, bool)> = found.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    // Indexes come first. While one is made, others can still read the table.
    let missing = rules.iter().filter(|r| !found.iter().any(|f| f.0 == r.table && f.1 == r.name));
    let (rest, indexes): (Vec<_>, Vec<_>) = missing.partition(|r| r.about.is_some());
    let mut sql: String = indexes.iter().map(|r| format!("{};\n", r.sql)).collect();
    for r in rest {
        // From here on it holds for what is saved. The rows that are there follow
        // below.
        let _ = writeln!(sql, "{}{};", r.sql, if filled(r.table) { " NOT VALID" } else { "" });
    }
    for (table, name, constraint) in &found {
        if !only_add && tables.iter().any(|t| t.name == *table) && !rules.iter().any(|r| r.name == *name) {
            let _ = match constraint {
                true => writeln!(sql, "ALTER TABLE \"{table}\" DROP CONSTRAINT \"{name}\";"),
                false => writeln!(sql, "DROP INDEX \"{name}\";"),
            };
        }
    }
    tx.batch_execute(&sql).await.map_err(refused)?;
    tx.commit().await.map_err(refused)
}

/// Whether people can sign in to this program.
pub(crate) fn signing_in(tables: &[Table]) -> bool {
    tables.iter().any(|t| t.name == "user" && t.columns.iter().any(|c| c.name == "password"))
}

/// Whether the program can use a column of the type `found`. Exact numbers may
/// have fewer digits than it asks for, like the `numeric(10,2)` of many existing
/// tables, because the database refuses what does not fit. The decimals have to
/// be the same: it would round silently.
fn usable(found: &str, wanted: &str) -> bool {
    let parts = |t: &str| {
        let (digits, rest) = t.strip_prefix("numeric(")?.split_once(',')?;
        Some((digits.parse::<u32>().ok()?, rest.to_string()))
    };
    found == wanted || matches!((parts(found), parts(wanted)), (Some((n, a)), Some((most, b))) if a == b && n <= most)
}

/// What is wrong with columns that are there, which `migrate` cannot change.
fn unfit(rows: &[Row], tables: &[Table]) -> Vec<String> {
    let mut problems = Vec::new();
    for t in tables {
        let of: Vec<&Row> = rows.iter().filter(|r| r.get::<_, &str>(0) == t.name).collect();
        let find = |name: &str| of.iter().find(|r| r.get::<_, &str>(1) == name);
        // Every table has one. Those of other programs are often a `serial`, which
        // is an integer.
        let table = t.name;
        match find("id").map(|r| (r.get::<_, &str>(2), r.get(4))) {
            Some(("bigint", _)) => {}
            Some((sql @ ("integer" | "smallint"), true)) => problems.push(format!("{table}.id is {sql}, but the program needs bigint: ALTER TABLE \"{table}\" ALTER COLUMN \"id\" TYPE bigint")),
            Some((sql, _)) => problems.push(format!("{table}.id is {sql}, but the program needs bigint")),
            None if of.is_empty() => continue,
            None if of[0].get(4) => problems.push(format!("{table} has no id, which every table needs: ALTER TABLE \"{table}\" ADD COLUMN \"id\" bigint GENERATED BY DEFAULT AS IDENTITY UNIQUE")),
            None => problems.push(format!("{table} has no id, which every table needs")),
        }
        for c in t.columns {
            let Some(r) = find(c.name) else { continue };
            let (sql, null): (&str, bool) = (r.get(2), r.get(3));
            let why = match (usable(sql, c.sql), null, c.null) {
                (false, ..) => format!("is {sql}, but the program needs {}", c.sql),
                (_, true, false) => "can be empty in the database, but not in the program".into(),
                (_, false, true) => "can be empty in the program, but not in the database".into(),
                _ => continue,
            };
            problems.push(format!("{table}.{} {why}", c.name));
        }
    }
    problems
}
fn mismatch(problems: &[String], other: bool) -> String {
    let what = match other {
        true => "`migrate` never changes a column that is there, so change it yourself, or change the program",
        false => "Run the `migrate` command",
    };
    format!("the database does not match the program: {}. {what}.", problems.join(", "))
}

/// Compares the real database with the program, so a mismatch stops the server
/// at startup instead of failing on someone's request.
pub async fn verify(client: &Client, tables: &[Table]) -> Result<(), String> {
    let rows = client.query(COLUMNS, &[]).await.map_err(|e| why(&e))?;
    let mut problems = unfit(&rows, tables);
    let other = !problems.is_empty();
    for t in tables {
        let missing = t.columns.iter().filter(|c| !rows.iter().any(|r| r.get::<_, &str>(0) == t.name && r.get::<_, &str>(1) == c.name));
        problems.extend(missing.map(|c| format!("{}.{} is missing", t.name, c.name)));
    }
    if signing_in(tables) {
        let there = rows.iter().any(|r| r.get::<_, &str>(0) == "op_session" && r.get::<_, &str>(1) == "password");
        // Or `migrate` was interrupted, and nobody would be signed in any more.
        let unfilled = "SELECT EXISTS (SELECT FROM op_session WHERE password = '\\x00')";
        if !there || client.query_one(unfilled, &[]).await.map_err(|e| why(&e))?.get(0) {
            problems.push("op_session.password is missing".into());
        }
    }
    let found = client.query(EXISTING, &[]).await.map_err(|e| why(&e))?;
    for r in rules(tables) {
        if !found.iter().any(|f| f.get::<_, &str>(0) == r.table && f.get::<_, &str>(1) == r.name && f.get(3)) {
            problems.push(format!("{} on {} is missing", r.name, r.table));
        }
    }
    if !problems.is_empty() {
        return Err(mismatch(&problems, other));
    }
    // For example a column that an older version of the program had.
    for r in client.query(REQUIRED, &[]).await.map_err(|e| why(&e))? {
        let (table, column): (&str, &str) = (r.get(0), r.get(1));
        if tables.iter().any(|t| t.inserts && t.name == table && t.columns.iter().all(|c| c.name != column)) {
            if column == "id" {
                return Err(format!(
                    "the program adds rows to \"{table}\", but the database does not number them. Let it do that: ALTER TABLE \"{table}\" ALTER COLUMN \"id\" ADD GENERATED BY DEFAULT AS IDENTITY; SELECT setval(pg_get_serial_sequence('\"{table}\"', 'id'), (SELECT coalesce(max(id), 0) + 1 FROM \"{table}\"), false)"
                ));
            }
            return Err(format!(
                "the program adds rows to \"{table}\" without \"{column}\", but the database requires it. Give that column a default, drop it, or let it be empty: ALTER TABLE \"{table}\" ALTER COLUMN \"{column}\" DROP NOT NULL"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn smaller_numbers_are_usable() {
        for (found, wanted, ok) in [
            ("numeric(38,2)", "numeric(38,2)", true),
            ("numeric(10,2)", "numeric(38,2)", true),
            ("numeric(10,2)[]", "numeric(38,2)[]", true),
            ("numeric(10,2)", "numeric(38,2)[]", false),
            ("numeric(10,4)", "numeric(38,2)", false),
            ("numeric(10,1)", "numeric(38,2)", false),
            ("numeric(50,2)", "numeric(38,2)", false),
            ("numeric", "numeric(38,2)", false),
            ("text", "text", true),
            ("bigint", "integer", false),
        ] {
            assert_eq!(usable(found, wanted), ok, "{found} for {wanted}");
        }
    }

    /// `migrate` builds an index again when its name changes, so moving a line
    /// must not do that.
    #[test]
    fn names_of_indexes() {
        const fn column(name: &'static str, refs: Option<(&'static str, bool)>) -> Column {
            Column { name, sql: "bigint", email: false, null: false, unique: false, default: None, check: None, refs }
        }
        static COLUMNS: [Column; 2] = [column("owner", Some(("user", true))), column("at", None)];
        let names = |indexes, uniques| {
            let all = rules(&[Table { name: "note", columns: &COLUMNS, indexes, uniques, inserts: true }]);
            all.into_iter().map(|r| r.name).collect::<std::collections::BTreeSet<_>>()
        };
        let one = names(&["(\"owner\", \"at\" DESC)", "(\"at\")"], &[]);
        assert_eq!(one, names(&["(\"at\")", "(\"owner\", \"at\" DESC)", "(\"at\")", "(\"owner\")"], &[]));
        assert_eq!(one.len(), 4);
        assert_ne!(one, names(&["(\"owner\", \"at\")", "(\"at\")"], &[]));
        assert_eq!(names(&[], &["\"owner\", \"at\"", "\"owner\", \"at\"", "\"at\", \"owner\""]).len(), 4);
    }
}
