//! Postgres. SQL text is always a constant from the compiler; values are always
//! bound parameters.
use crate::{Buf, Ctx, List, Stop, Time};
use bumpalo::Bump;
use bytes::{BufMut, BytesMut};
use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};
use tokio_postgres::{Client, Config, NoTls, Row, Statement};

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
}

impl Conn {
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

type Slot = (RefCell<Option<Rc<Conn>>>, Mutex<()>);

/// One pool per thread. Reads share a few pipelined connections. Each request
/// that writes gets a connection to itself, because it runs in a transaction.
pub struct Pool {
    config: Config,
    readers: Vec<Slot>,
    next: Cell<usize>,
    idle: RefCell<Vec<Rc<Conn>>>,
    writers: Arc<Semaphore>,
}

pub struct Tx {
    conn: Rc<Conn>,
    pool: Rc<Pool>,
    permit: Option<OwnedSemaphorePermit>,
    open: bool,
}

impl Pool {
    pub fn new(config: Config, readers: usize, writers: usize) -> Rc<Pool> {
        Rc::new(Pool {
            config,
            readers: (0..readers).map(|_| Default::default()).collect(),
            next: Cell::new(0),
            idle: RefCell::new(Vec::new()),
            writers: Arc::new(Semaphore::new(writers)),
        })
    }

    async fn connect(&self) -> Result<Rc<Conn>, Stop> {
        let (client, connection) = self.config.connect(NoTls).await?;
        tokio::task::spawn_local(async move {
            let _ = connection.await;
        });
        Ok(Rc::new(Conn { client, prepared: RefCell::new(Vec::new()) }))
    }

    async fn reader(&self) -> Result<Rc<Conn>, Stop> {
        let n = self.next.get();
        self.next.set((n + 1) % self.readers.len());
        let (slot, connecting) = &self.readers[n];
        let live = || slot.borrow().as_ref().filter(|c| !c.client.is_closed()).cloned();
        if let Some(c) = live() {
            return Ok(c);
        }
        let _one_at_a_time = connecting.lock().await;
        if let Some(c) = live() {
            return Ok(c);
        }
        let c = self.connect().await?;
        *slot.borrow_mut() = Some(c.clone());
        Ok(c)
    }

    async fn begin(self: &Rc<Self>) -> Result<Tx, Stop> {
        let wait = tokio::time::timeout(Duration::from_secs(5), self.writers.clone().acquire_owned());
        let permit = wait.await.ok().and_then(Result::ok).ok_or(Stop::Busy)?;
        let idle = self.idle.borrow_mut().pop().filter(|c| !c.client.is_closed());
        let conn = match idle {
            Some(c) => c,
            None => self.connect().await?,
        };
        let tx = Tx { conn, pool: self.clone(), permit: Some(permit), open: true };
        tx.conn.client.batch_execute("BEGIN").await?;
        Ok(tx)
    }
}

impl Tx {
    pub(crate) async fn commit(mut self) -> Result<(), Stop> {
        self.conn.client.batch_execute("COMMIT").await?;
        self.open = false;
        self.pool.idle.borrow_mut().push(self.conn.clone());
        Ok(())
    }
}

/// Anything that is not an explicit commit (error, panic, timeout, client gone)
/// rolls back.
impl Drop for Tx {
    fn drop(&mut self) {
        if self.open {
            let (conn, pool, permit) = (self.conn.clone(), self.pool.clone(), self.permit.take());
            tokio::task::spawn_local(async move {
                if conn.client.batch_execute("ROLLBACK").await.is_ok() {
                    pool.idle.borrow_mut().push(conn);
                }
                drop(permit);
            });
        }
    }
}

impl From<tokio_postgres::Error> for Stop {
    fn from(e: tokio_postgres::Error) -> Stop {
        match e.code().map(|c| c.code()) {
            Some("23505" | "40001" | "40P01") => Stop::Conflict,
            Some("23514" | "23502" | "22003") => Stop::Invalid("A value is not allowed.".into()),
            Some("23503") => Stop::Invalid("This refers to something that does not exist or is still in use.".into()),
            _ => {
                // The error's detail can quote row values, so leave it out of the log.
                let what = match e.as_db_error() {
                    Some(d) => format!("{} {}", d.code().code(), d.message()),
                    None => e.to_string(),
                };
                Stop::Internal(format!("database: {what}"))
            }
        }
    }
}

impl<'a> Ctx<'a> {
    async fn conn(&self) -> Result<Rc<Conn>, Stop> {
        if *self.method() == hyper::Method::GET {
            return self.pool.reader().await;
        }
        if let Some(t) = &*self.tx.borrow() {
            return Ok(t.conn.clone());
        }
        let tx = self.pool.begin().await?;
        let conn = tx.conn.clone();
        *self.tx.borrow_mut() = Some(tx);
        Ok(conn)
    }

    pub async fn rows(&self, q: &Query, p: &[Param<'_>]) -> Result<Vec<Row>, Stop> {
        let c = self.conn().await?;
        let s = c.statement(q).await?;
        Ok(c.client.query(&s, p).await?)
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
        let s = c.statement(q).await?;
        Ok(c.client.execute(&s, p).await? as i64)
    }
}

pub fn col_text<'a>(arena: &'a Bump, r: &Row, i: usize) -> &'a str {
    arena.alloc_str(r.get::<_, &str>(i))
}
pub fn col_opt_text<'a>(arena: &'a Bump, r: &Row, i: usize) -> Option<&'a str> {
    r.get::<_, Option<&str>>(i).map(|s| &*arena.alloc_str(s))
}

/// Postgres counts microseconds from 2000-01-01.
const PG_EPOCH: i64 = 946_684_800_000_000;

impl std::fmt::Debug for Time {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}us", self.0)
    }
}
impl ToSql for Time {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        out.put_i64(self.0 - PG_EPOCH);
        Ok(IsNull::No)
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::TIMESTAMPTZ
    }
    to_sql_checked!();
}
impl<'r> FromSql<'r> for Time {
    fn from_sql(_: &Type, raw: &'r [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Time(i64::from_be_bytes(raw.try_into()?).saturating_add(PG_EPOCH)))
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::TIMESTAMPTZ
    }
}

// ---- schema -----------------------------------------------------------------

pub struct Column {
    pub name: &'static str,
    /// Postgres type as information_schema reports it.
    pub sql: &'static str,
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
}

pub async fn connect(config: &Config) -> Result<Client, String> {
    let (client, connection) = config.connect(NoTls).await.map_err(|e| format!("cannot reach the database: {e}"))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// Adds what is missing. Never drops a table or a column.
pub async fn migrate(client: &mut Client, tables: &[Table]) -> Result<(), String> {
    use std::fmt::Write;
    let mut sql = String::new();
    for t in tables {
        let _ = writeln!(sql, "CREATE TABLE IF NOT EXISTS \"{}\" (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);", t.name);
    }
    for t in tables {
        for c in t.columns {
            let (tn, cn) = (t.name, c.name);
            let null = if c.null { "" } else { " NOT NULL" };
            let default = c.default.map(|d| format!(" DEFAULT {d}")).unwrap_or_default();
            let _ = writeln!(sql, "ALTER TABLE \"{tn}\" ADD COLUMN IF NOT EXISTS \"{cn}\" {}{null}{default};", c.sql);
            let _ = writeln!(sql, "ALTER TABLE \"{tn}\" DROP CONSTRAINT IF EXISTS \"op_{tn}_{cn}_ck\";");
            if let Some(check) = c.check {
                let _ = writeln!(sql, "ALTER TABLE \"{tn}\" ADD CONSTRAINT \"op_{tn}_{cn}_ck\" CHECK ({check});");
            }
            if c.unique {
                let _ = writeln!(sql, "CREATE UNIQUE INDEX IF NOT EXISTS \"op_{tn}_{cn}_uq\" ON \"{tn}\" (\"{cn}\");");
            }
            if let Some((to, cascade)) = c.refs {
                let del = if cascade { " ON DELETE CASCADE" } else { "" };
                let _ = writeln!(sql, "ALTER TABLE \"{tn}\" DROP CONSTRAINT IF EXISTS \"op_{tn}_{cn}_fk\";");
                let _ = writeln!(sql, "ALTER TABLE \"{tn}\" ADD CONSTRAINT \"op_{tn}_{cn}_fk\" FOREIGN KEY (\"{cn}\") REFERENCES \"{to}\"(id){del};");
                let _ = writeln!(sql, "CREATE INDEX IF NOT EXISTS \"op_{tn}_{cn}_ix\" ON \"{tn}\" (\"{cn}\");");
            }
        }
    }
    if tables.iter().any(|t| t.name == "user") {
        sql.push_str(
            "CREATE TABLE IF NOT EXISTS op_session (token bytea PRIMARY KEY, user_id bigint NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE, expires timestamptz NOT NULL);\n\
             CREATE INDEX IF NOT EXISTS op_session_user_ix ON op_session (user_id);\n",
        );
    }
    let tx = client.transaction().await.map_err(|e| e.to_string())?;
    tx.batch_execute(&sql).await.map_err(|e| match e.as_db_error() {
        Some(d) => format!("migration refused: {}", d.message()),
        None => e.to_string(),
    })?;
    tx.commit().await.map_err(|e| e.to_string())
}

/// Compares the real database with the program, so a mismatch stops the server
/// at startup instead of failing on someone's request.
pub async fn verify(client: &Client, tables: &[Table]) -> Result<(), String> {
    let sql = "SELECT table_name::text, column_name::text, data_type::text, is_nullable = 'YES' \
               FROM information_schema.columns WHERE table_schema = current_schema()";
    let rows = client.query(sql, &[]).await.map_err(|e| e.to_string())?;
    let mut problems = Vec::new();
    for t in tables {
        for c in t.columns {
            let found = rows.iter().find(|r| r.get::<_, &str>(0) == t.name && r.get::<_, &str>(1) == c.name);
            match found {
                None => problems.push(format!("{}.{} is missing", t.name, c.name)),
                Some(r) => {
                    let (sql, null): (&str, bool) = (r.get(2), r.get(3));
                    if sql != c.sql || null != c.null {
                        problems.push(format!("{}.{} has a different type", t.name, c.name));
                    }
                }
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(format!("the database does not match the program: {}. Run the `migrate` command.", problems.join(", ")))
}

pub fn text<'a>(cx: &Ctx<'a>, f: impl FnOnce(&mut Buf<'a>)) -> &'a str {
    let mut o = cx.buf();
    f(&mut o);
    o.into_bump_str()
}
