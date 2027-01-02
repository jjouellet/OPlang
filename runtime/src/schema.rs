//! The tables of a program, and what the database has of them. `migrate` makes ours
//! the way the program needs them, and `verify` looks whether they are. Those of
//! another program are only looked at.
use crate::db::{why, Query};
use crate::parse;
use crate::password::Kept;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::time::Duration;
use tokio::time::sleep;
use tokio_postgres::{Client, GenericClient, Row, Transaction};

pub struct Column {
    /// What the database calls it.
    pub name: &'static str,
    /// Its type in the program, like `Text?`.
    pub says: &'static str,
    /// Its type, written the way Postgres does.
    pub sql: &'static str,
    /// Whether that is a mail address, or a list of them.
    pub email: bool,
    pub null: bool,
    pub unique: bool,
    pub default: Option<&'static str>,
    /// What has to be true for its values. In a table of another program, what this
    /// one can read.
    pub check: Option<&'static str>,
    /// What an enum can be.
    pub choices: &'static [&'static str],
    pub refs: Option<Refs>,
    /// Whether the program writes something there. It only says so for a table in
    /// another database.
    pub writes: bool,
}
/// The row that a column points to.
#[derive(Clone, Copy)]
pub struct Refs {
    pub table: &'static str,
    pub id: &'static str,
    /// Whether that is a table of another program.
    pub theirs: bool,
    /// Whether deleting it deletes this row.
    pub cascade: bool,
}
pub struct Ids {
    /// What the database calls the column.
    pub name: &'static str,
    /// Its type, or nothing if the rows have no id.
    pub sql: &'static str,
    pub check: Option<&'static str>,
}
pub struct Table {
    /// What the database calls it. One of another program can have a schema before that.
    pub name: &'static str,
    /// Whether another program takes care of it.
    pub theirs: bool,
    pub key: Ids,
    pub columns: &'static [Column],
    /// What comes after the table's name, as SQL.
    pub indexes: &'static [&'static str],
    /// Column lists, as SQL.
    pub uniques: &'static [&'static str],
    /// Columns that go, with all that is in them.
    pub gone: &'static [&'static str],
    /// Whether the program adds rows.
    pub inserts: bool,
    /// For the people who can sign in: how new passwords are made.
    pub user: Option<Kept>,
}
/// What a program needs from its database.
pub struct Needs {
    pub tables: &'static [Table],
    /// Tables that go, with all that is in them.
    pub gone: &'static [&'static str],
    /// What it asks. Only for a program with tables of others: nothing else says
    /// whether those go with it.
    pub queries: &'static [&'static Query],
}
/// What the tables of the runtime itself start from.
pub const PLAIN: Column = Column { name: "", says: "", sql: "text", email: false, null: false, unique: false, default: None, check: None, choices: &[], refs: None, writes: false };
pub const OURS: Table = Table { name: "", theirs: false, key: Ids { name: "id", sql: "bigint", check: None }, columns: &[], indexes: &[], uniques: &[], gone: &[], inserts: true, user: None };
/// A file, in the table that the runtime keeps them in.
pub const OWN_FILE: Refs = Refs { table: "op_file", id: "id", theirs: false, cascade: false };

/// The name of a table as SQL. One of others can have its schema before it.
pub(crate) fn sql_name(name: &str) -> String {
    format!("\"{}\"", name.replace('.', "\".\""))
}
/// A name that the database gave us, which can have anything in it.
fn exact(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
/// The names of columns in such a text.
pub(crate) fn names_in(sql: &str) -> impl Iterator<Item = &str> {
    sql.split('"').skip(1).step_by(2)
}
fn password(t: &Table) -> Option<&'static Column> {
    t.columns.iter().find(|c| t.user.is_some() && c.says.starts_with("Password"))
}
/// Whether people can sign in to this program.
pub(crate) fn signing_in(tables: &[Table]) -> bool {
    tables.iter().any(|t| password(t).is_some())
}

// ---- what the program needs --------------------------------------------------

/// An index or constraint the program needs. The name contains a hash of the
/// definition, so names cannot clash and a change gets a new name.
struct Rule {
    table: &'static str,
    name: String,
    /// What adds it, without the semicolon.
    sql: String,
    about: Option<About>,
}
/// For a rule about what is in a column.
struct About {
    column: &'static str,
    to: Option<Refs>,
    /// Finds a row that breaks it.
    wrong: String,
    /// Whether it is about mail addresses.
    email: bool,
}

/// Makes the name of a rule from what adds it, and that from its name.
fn named(kind: &str, table: &str, on: &str, make: &dyn Fn(&str) -> String) -> (String, String) {
    let id = format!("{table}\n{on}\n{};", make(""));
    let h = id.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let mut name = format!("op_{kind}_{h:016x}_{table}_{on}");
    // Postgres would cut it here anyway.
    name.truncate((0..=63).rev().find(|n| name.is_char_boundary(*n)).unwrap_or(0));
    let sql = make(&name);
    (name, sql)
}

fn rules(tables: &[Table]) -> Vec<Rule> {
    let mut out = Vec::new();
    for t in tables.iter().filter(|t| !t.theirs) {
        let table = t.name;
        let mut add = |kind: &str, on: &str, about: Option<About>, make: &dyn Fn(&str) -> String| {
            let (name, sql) = named(kind, table, on, make);
            // `index .owner` asks for what every Id column gets anyway.
            if !out.iter().any(|r: &Rule| r.name == name) {
                out.push(Rule { table, sql, name, about });
            }
        };
        let id = Column { name: t.key.name, check: t.key.check, ..PLAIN };
        for c in [&id].into_iter().chain(t.columns) {
            let n = c.name;
            if let Some(check) = c.check {
                let wrong = format!("SELECT id::text FROM \"{table}\" WHERE NOT ({check}) LIMIT 1");
                add("ck", n, Some(About { column: n, to: None, wrong, email: c.email }), &|name| format!("ALTER TABLE \"{table}\" ADD CONSTRAINT \"{name}\" CHECK ({check})"));
            }
            if c.unique {
                add("uq", n, None, &|name| format!("CREATE UNIQUE INDEX \"{name}\" ON \"{table}\" (\"{n}\")"));
            }
            let Some(to) = c.refs else { continue };
            // Without `cascade`, another program could not delete its own row any
            // more once one of ours points to it. So then there is no such rule.
            if !to.theirs || to.cascade {
                let del = if to.cascade { " ON DELETE CASCADE" } else { "" };
                let (other, id) = (sql_name(to.table), if to.theirs { sql_name(to.id) } else { to.id.into() });
                let wrong = format!("SELECT t.id::text FROM \"{table}\" t WHERE t.\"{n}\" IS NOT NULL AND NOT EXISTS (SELECT FROM {other} o WHERE o.{id} = t.\"{n}\") LIMIT 1");
                add("fk", n, Some(About { column: n, to: Some(to), wrong, email: false }), &|name| {
                    format!("ALTER TABLE \"{table}\" ADD CONSTRAINT \"{name}\" FOREIGN KEY (\"{n}\") REFERENCES {other}({id}){del}")
                });
            }
            add("ix", n, None, &|name| format!("CREATE INDEX \"{name}\" ON \"{table}\" (\"{n}\")"));
        }
        // The columns that a definition names.
        let on = |sql: &str| names_in(sql).collect::<Vec<_>>().join("_");
        for i in t.indexes {
            add("ix", &on(i), None, &|name| format!("CREATE INDEX \"{name}\" ON \"{table}\" {i}"));
        }
        for cols in t.uniques {
            add("uq", &on(cols), None, &|name| format!("CREATE UNIQUE INDEX \"{name}\" ON \"{table}\" ({cols})"));
        }
    }
    out
}

// ---- what the database has ---------------------------------------------------

/// The tables that a question is about. Ours are all in the first schema that the
/// database looks in, and others in any of those, or in one that they name.
const ABOUT: &str = "WITH w AS (SELECT u.name, to_regclass(CASE WHEN u.theirs THEN u.sql ELSE quote_ident(current_schema()) || '.' || u.sql END) AS oid \
     FROM unnest($1::text[], $2::text[], $3::boolean[]) AS u(name, sql, theirs))";
async fn ask(client: &impl GenericClient, tables: &[Table], question: &str) -> Result<Vec<Row>, tokio_postgres::Error> {
    let all: Vec<(&str, bool)> = tables.iter().map(|t| (t.name, t.theirs)).chain([(SESSIONS, false)]).collect();
    let (names, theirs): (Vec<&str>, Vec<bool>) = all.into_iter().unzip();
    let sql: Vec<String> = names.iter().map(|n| sql_name(n)).collect();
    client.query(&format!("{ABOUT} {question}"), &[&names, &sql, &theirs]).await
}
/// Who is signed in, and since which password.
const SESSIONS: &str = "op_session";

/// A column that the database has.
struct Found {
    table: String,
    name: String,
    /// For a domain, the type that it is made of. Only for exact numbers does the
    /// size matter. An enum is just that.
    sql: String,
    null: bool,
    /// Whether the database fills it in when an insert leaves it out.
    filled: bool,
    /// The letter that Postgres has for what this is a column of: `r` is a plain table.
    kind: String,
    labels: Vec<String>,
    readable: bool,
    fillable: bool,
    /// What someone has written about it in the database.
    note: Option<String>,
    /// How it takes different texts for the same, like `A` and `a`, if it does.
    loose: Option<String>,
}
/// Every column that we may use.
const COLUMNS: &str = "SELECT w.name, a.attname::text, \
     CASE WHEN b.typtype = 'e' THEN 'enum' WHEN m.typtype = 'e' THEN 'enum[]' WHEN b.typname = 'citext' THEN 'citext' WHEN m.typname = 'citext' THEN 'citext[]' \
     ELSE format_type(b.oid, CASE WHEN b.oid IN ('numeric'::regtype, 'numeric[]'::regtype) THEN CASE y.typtype WHEN 'd' THEN y.typtypmod ELSE a.atttypmod END END) END, \
     NOT (a.attnotnull OR y.typtype = 'd' AND y.typnotnull), a.atthasdef OR a.attidentity <> '' OR y.typdefault IS NOT NULL, t.relkind::text, \
     ARRAY(SELECT e.enumlabel::text FROM pg_enum e WHERE e.enumtypid IN (b.oid, m.oid) ORDER BY e.enumsortorder), \
     has_column_privilege(t.oid, a.attnum, 'SELECT'), has_column_privilege(t.oid, a.attnum, 'INSERT'), col_description(t.oid, a.attnum), \
     CASE WHEN b.typname = 'citext' THEN 'citext' WHEN NOT l.collisdeterministic THEN 'the collation ' || l.collname END \
     FROM w JOIN pg_class t ON t.oid = w.oid JOIN pg_attribute a ON a.attrelid = t.oid LEFT JOIN pg_collation l ON l.oid = a.attcollation \
     JOIN pg_type y ON y.oid = a.atttypid JOIN pg_type b ON b.oid = CASE y.typtype WHEN 'd' THEN y.typbasetype ELSE y.oid END \
     LEFT JOIN pg_type m ON m.oid = b.typelem AND b.typcategory = 'A' \
     WHERE t.relkind IN ('r', 'p', 'v', 'f', 'm') AND a.attnum > 0 AND NOT a.attisdropped \
     AND has_column_privilege(t.oid, a.attnum, 'SELECT, INSERT, UPDATE, REFERENCES') ORDER BY w.name, a.attnum";
async fn look(client: &impl GenericClient, tables: &[Table]) -> Result<Vec<Found>, tokio_postgres::Error> {
    let found = |r: &Row| Found {
        table: r.get(0), name: r.get(1), sql: r.get(2), null: r.get(3), filled: r.get(4), kind: r.get(5),
        labels: r.get(6), readable: r.get(7), fillable: r.get(8), note: r.get(9), loose: r.get(10),
    };
    Ok(ask(client, tables, COLUMNS).await?.iter().map(found).collect())
}
/// Tables of the runtime, which no program can name.
const RUNTIME: [&str; 7] = [SESSIONS, "op_token", "op_file", "op_mail", "op_job", "op_program", FIRST_TABLE.name];
/// Says with one row that the program has put in its first rows, or that it does not have
/// to. So they do not come back when someone removes all of them.
pub const FIRST_TABLE: Table = Table {
    name: "op_first",
    columns: &[Column { name: "what", unique: true, ..PLAIN }, Column { name: "since", sql: "timestamp with time zone", default: Some("now()"), ..PLAIN }],
    ..OURS
};
/// Two names for one table would get around what the program says about it: with
/// `existing "public.user"`, everyone could be allowed to read its own accounts.
async fn twice(client: &impl GenericClient, tables: &[Table], gone: &[&str]) -> Result<Option<String>, tokio_postgres::Error> {
    if !tables.iter().any(|t| t.theirs) {
        return Ok(None);
    }
    let ours = gone.iter().chain(RUNTIME.iter().filter(|n| !tables.iter().any(|t| t.name == **n)));
    let (names, theirs): (Vec<&str>, Vec<bool>) = tables.iter().map(|t| (t.name, t.theirs)).chain(ours.map(|n| (*n, false))).unzip();
    let sql: Vec<String> = names.iter().map(|n| sql_name(n)).collect();
    let same = "SELECT a.name, b.name FROM w a JOIN w b ON a.oid = b.oid AND a.name < b.name ORDER BY 1, 2 LIMIT 1";
    let two = client.query_opt(&format!("{ABOUT} {same}"), &[&names, &sql, &theirs]).await?;
    Ok(two.map(|r| format!("{} and {} are two names for the same table of the database, so what the program says about one of them would not hold. Leave out one of the two.", r.get::<_, &str>(0), r.get::<_, &str>(1))))
}
fn find<'f>(all: &'f [Found], table: &str, column: &str) -> Option<&'f Found> {
    all.iter().find(|f| f.table == table && f.name == column)
}
impl Found {
    /// Whether it is in something that keeps rows itself, unlike a view.
    fn kept(&self) -> bool {
        self.kind == "r" || self.kind == "p"
    }
}

/// Our indexes and constraints that exist: (table, name, is a constraint, holds
/// for every row, the column whose files it keeps). The whole pattern has to fit,
/// because other people's names can start with `op_`.
const EXISTING: &str = "SELECT t.relname::text, k.conname::text, true, k.convalidated, \
     CASE WHEN k.confrelid = to_regclass(quote_ident(current_schema()) || '.op_file') THEN (SELECT attname::text FROM pg_attribute WHERE attrelid = t.oid AND attnum = k.conkey[1]) END \
     FROM pg_constraint k JOIN pg_class t ON t.oid = k.conrelid JOIN pg_namespace n ON n.oid = t.relnamespace \
     WHERE n.nspname = current_schema() AND k.contype IN ('c', 'f') AND k.conname ~ '^op_(ck|fk)_[0-9a-f]{16}_' \
     UNION ALL SELECT t.relname::text, i.relname::text, false, x.indisvalid, \
     CASE WHEN x.indnatts = 1 AND NOT x.indisunique THEN (SELECT attname::text FROM pg_attribute WHERE attrelid = t.oid AND attnum = x.indkey[0]) END \
     FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid JOIN pg_class t ON t.oid = x.indrelid \
     JOIN pg_namespace n ON n.oid = t.relnamespace \
     WHERE n.nspname = current_schema() AND NOT x.indisprimary AND i.relname ~ '^op_(uq|ix)_[0-9a-f]{16}_'";
/// One of those.
struct Made {
    table: String,
    name: String,
    constraint: bool,
    sure: bool,
    /// The column that it is about, if that is one with files, or an index of only that.
    files: Option<String>,
}
async fn made(client: &impl GenericClient) -> Result<Vec<Made>, tokio_postgres::Error> {
    let rows = client.query(EXISTING, &[]).await?;
    Ok(rows.iter().map(|r| Made { table: r.get(0), name: r.get(1), constraint: r.get(2), sure: r.get(3), files: r.get(4) }).collect())
}
impl Made {
    fn is(&self, r: &Rule) -> bool {
        self.table == r.table && self.name == r.name
    }
    /// Whether it says that files are in use that are in a column which the program
    /// does not mention. What is in there stays, so its files do too, and the program can
    /// have the column back. See `tidy`, which asks these rules what is in use.
    fn keeps_files(&self, all: &[Made], tables: &[Table]) -> bool {
        let Some(column) = &self.files else { return false };
        let forgotten = |t: &Table| !t.columns.iter().any(|c| c.name == column) && !t.gone.contains(&column.as_str());
        all.iter().any(|m| m.constraint && m.table == self.table && m.files == self.files) && tables.iter().any(|t| !t.theirs && t.name == self.table && forgotten(t))
    }
}

/// Columns that whoever adds a row has to fill in: (table, column). A trigger
/// may do that, so tables with one that runs before inserts are left out.
const REQUIRED: &str = "SELECT w.name, a.attname::text FROM w JOIN pg_class t ON t.oid = w.oid \
     JOIN pg_attribute a ON a.attrelid = t.oid JOIN pg_type y ON y.oid = a.atttypid \
     WHERE t.relkind IN ('r', 'p') AND a.attnum > 0 AND NOT a.attisdropped \
     AND a.attnotnull AND NOT a.atthasdef AND a.attidentity = '' AND y.typdefault IS NULL \
     AND NOT EXISTS (SELECT FROM pg_trigger g WHERE g.tgrelid = t.oid AND NOT g.tgisinternal AND (g.tgtype & 7) = 7 AND g.tgname !~ '^op_fill_')";
/// Those that the program leaves out when it adds a row.
async fn left_out<'t>(client: &impl GenericClient, tables: &'t [Table]) -> Result<Vec<(&'t Table, String)>, tokio_postgres::Error> {
    let mut out = vec![];
    for r in ask(client, tables, REQUIRED).await? {
        let (table, column): (&str, String) = (r.get(0), r.get(1));
        let fills = |t: &Table| t.columns.iter().any(|c| c.name == column) || t.key.name == column && (t.key.sql == "text" || t.key.sql == "uuid" && t.theirs);
        out.extend(tables.iter().find(|t| t.inserts && t.name == table && !fills(t)).map(|t| (t, column)));
    }
    Ok(out)
}

/// Whether we can use a column of ours of the type `found`. Exact numbers may
/// have fewer digits than the program asks for, like the `numeric(10,2)` of many
/// existing tables, because the database refuses what does not fit. The decimals
/// have to be the same: it would round silently.
fn usable(found: &str, wanted: &str) -> bool {
    let parts = |t: &str| {
        let (digits, rest) = t.strip_prefix("numeric(")?.split_once(',')?;
        Some((digits.parse::<u32>().ok()?, rest.to_string()))
    };
    found == wanted || matches!((parts(found), parts(wanted)), (Some((n, a)), Some((most, b))) if a == b && n <= most)
}

/// What is wrong with the type of columns of ours that are there, which `migrate`
/// cannot change.
fn unfit(all: &[Found], tables: &[Table]) -> Vec<String> {
    let mut problems = Vec::new();
    for t in tables.iter().filter(|t| !t.theirs) {
        let (table, key) = (t.name, &t.key);
        let Some(first) = all.iter().find(|f| f.table == t.name) else { continue };
        match find(all, table, key.name) {
            // Those of other programs are often a `serial`, which is an integer.
            Some(f) if key.sql == "bigint" && ["integer", "smallint"].contains(&f.sql.as_str()) && f.kind == "r" => {
                problems.push(format!("{table}.id is {}, but the program needs bigint: ALTER TABLE \"{table}\" ALTER COLUMN \"id\" TYPE bigint", f.sql));
            }
            Some(f) if f.sql != key.sql => problems.push(format!("{table}.id is {}, but the program needs {}", f.sql, key.sql)),
            Some(_) => {}
            None if first.kind == "r" && key.sql == "bigint" => problems.push(format!("{table} has no id, which every table needs: ALTER TABLE \"{table}\" ADD COLUMN \"id\" bigint GENERATED BY DEFAULT AS IDENTITY UNIQUE")),
            None => problems.push(format!("{table} has no id, which every table needs")),
        }
        for c in t.columns {
            if let Some(f) = find(all, table, c.name).filter(|f| !usable(&f.sql, c.sql)) {
                problems.push(format!("{table}.{} is {}, but the program needs {}", c.name, f.sql, c.sql));
            }
        }
    }
    problems
}
/// A column of ours that can be empty in the database and not in the program, or
/// the other way around.
struct Emptier {
    table: &'static str,
    column: String,
    /// The one of the program, if it has that.
    is: Option<&'static Column>,
    /// Whether it can no longer be empty.
    never: bool,
    /// Whether the database fills it in when an insert leaves it out.
    filled: bool,
}
fn emptiness(all: &[Found], tables: &[Table], left_out: &[(&Table, String)]) -> Vec<Emptier> {
    let mut out = vec![];
    for t in tables.iter().filter(|t| !t.theirs) {
        for f in all.iter().filter(|f| f.table == t.name && f.kept()) {
            let is = t.columns.iter().find(|c| c.name == f.name);
            let never = match is {
                Some(c) if c.null != f.null => !c.null,
                None if f.name != t.key.name && left_out.iter().any(|(of, c)| of.name == t.name && *c == f.name) => false,
                _ => continue,
            };
            out.push(Emptier { table: t.name, column: f.name.clone(), is, never, filled: f.filled });
        }
    }
    out
}
fn mismatch(problems: &[String], other: bool) -> String {
    let what = match other {
        true => "`migrate` never changes the type of a column that is there, so change it yourself, or change the program. For a table that another program takes care of, write `table ... existing \"its name\"`, and then it stays as it is",
        false => "Run the `migrate` command",
    };
    format!("the database does not match the program: {}. {what}.", problems.join(", "))
}

// ---- tables of other programs --------------------------------------------------

/// Whether a column of another program can hold what the program has as `wanted`.
fn alike(found: &str, wanted: &str) -> bool {
    match (found.strip_suffix("[]"), wanted.strip_suffix("[]")) {
        (Some(f), Some(w)) => alike(f, w),
        (None, None) => match wanted {
            "text" => ["text", "character varying", "character", "name", "citext", "uuid", "enum"].contains(&found),
            "bigint" => ["bigint", "integer", "smallint"].contains(&found),
            "double precision" => ["double precision", "real"].contains(&found),
            "timestamp with time zone" => found.starts_with("timestamp "),
            "jsonb" => ["jsonb", "json"].contains(&found),
            w => found == "numeric" && w.starts_with("numeric") || usable(found, w),
        },
        _ => false,
    }
}
/// How a program writes the type of such a column.
fn written(f: &Found) -> Option<String> {
    Some(type_of(&f.sql)? + if f.null { "?" } else { "" })
}
/// The same for what Postgres calls it.
pub(crate) fn type_of(sql: &str) -> Option<String> {
    let (one, many) = sql.strip_suffix("[]").map_or((sql, false), |t| (t, true));
    let decimals = || one.strip_prefix("numeric(")?.strip_suffix(')')?.split_once(',').and_then(|d| d.1.parse::<u32>().ok());
    let one = match one {
        "text" | "character varying" | "character" | "name" | "citext" | "enum" | "uuid" => "Text".into(),
        "bigint" | "integer" | "smallint" => "Int".into(),
        "double precision" | "real" => "Float".into(),
        "boolean" => "Bool".into(),
        "date" => "Date".into(),
        "time without time zone" => "TimeOfDay".into(),
        t if t.starts_with("timestamp ") => "Time".into(),
        "numeric" => "Decimal<2>".into(),
        _ => format!("Decimal<{}>", decimals().filter(|n| *n <= 12)?),
    };
    Some(if many { format!("[{one}]") } else { one })
}
/// Indexes of other programs: (table, whether it keeps each value apart, what it is
/// made of, and its name if Postgres may only look at it when a transaction ends).
const INDEXES: &str = "SELECT w.name, x.indisunique AND x.indpred IS NULL, ARRAY(SELECT coalesce(a.attname::text, pg_get_indexdef(x.indexrelid, k, true)) \
     FROM generate_series(1, x.indnkeyatts) k LEFT JOIN pg_attribute a ON a.attrelid = x.indrelid AND a.attnum = x.indkey[k - 1] ORDER BY k), \
     CASE WHEN NOT x.indimmediate THEN i.relname::text END \
     FROM w JOIN pg_index x ON x.indrelid = w.oid JOIN pg_class i ON i.oid = x.indexrelid WHERE x.indisvalid";

/// What another program has made in another way than this one says, and what would
/// only be better in another way.
async fn strangers(client: &impl GenericClient, all: &[Found], tables: &[Table]) -> Result<(Vec<String>, Vec<String>), tokio_postgres::Error> {
    let (mut problems, mut notes) = (vec![], vec![]);
    if !tables.iter().any(|t| t.theirs) {
        return Ok((problems, notes));
    }
    let rows = ask(client, tables, INDEXES).await?;
    let indexes: Vec<(String, bool, Vec<String>)> = rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    let deferred: Vec<(&str, &str)> = rows.iter().filter_map(|r| Some((r.get(0), r.get::<_, Option<&str>>(3)?))).collect();
    let left_out = left_out(client, tables).await?;
    for t in tables.iter().filter(|t| t.theirs) {
        let (table, sql) = (t.name, sql_name(t.name));
        let of: Vec<&Found> = all.iter().filter(|f| f.table == t.name).collect();
        let Some(kept) = of.first().map(|f| f.kept()) else {
            problems.push(format!("there is no table {table}, or this user of the database may not use any of its columns"));
            continue;
        };
        // An insert asks whether there is a row like it already, which Postgres refuses then.
        let own = t.columns.iter().any(|c| c.unique) || !t.uniques.is_empty();
        if let Some((_, rule)) = deferred.iter().find(|d| t.inserts && (own || t.key.sql == "text") && d.0 == t.name) {
            let instead = match t.key.sql {
                "text" => "Make that rule again without DEFERRABLE",
                _ => "Leave out `unique` in this table of the program. When there is one already, the visitor gets 409 then",
            };
            problems.push(format!("{table} has the rule {rule}, which is DEFERRABLE, so an insert cannot find out whether there is such a row already. {instead}"));
        }
        let missing = |name: &str| format!("{table} has no column {name}. It has {}", of.iter().take(60).map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "));
        // One that takes `Ann` and `ann` for the same is stricter than we need.
        let plain = |c: &str| c.strip_prefix("lower(").and_then(|c| c.strip_suffix(')')).map_or(c.to_string(), |c| c.trim_start_matches('(').trim_end_matches("::text").trim_end_matches(')').replace('"', ""));
        let unique = |names: BTreeSet<&str>| indexes.iter().any(|(of, unique, on)| *of == t.name && *unique && on.iter().all(|c| names.contains(plain(c).as_str())));
        if !t.key.sql.is_empty() {
            match find(all, table, t.key.name) {
                None => problems.push(missing(t.key.name) + ". If another one says which row it is, write `id: Int as \"...\"`. If none does, write `id: none`"),
                Some(f) => {
                    let fits = match t.key.sql {
                        "text" => ["text", "character varying"].contains(&f.sql.as_str()),
                        k => alike(&f.sql, k),
                    };
                    let how = match f.sql.as_str() {
                        "uuid" => "write `id: Uuid`",
                        "bigint" | "integer" | "smallint" => "write `id: Int`",
                        "text" | "character varying" => "write `id: Text`",
                        _ => "a program can only use a whole number, a uuid or a text for that. Write `id: none`",
                    };
                    if !fits {
                        problems.push(format!("{table}.{} is {}, so {how}", f.name, f.sql));
                    } else if let (Some(loose), "text") = (&f.loose, t.key.sql) {
                        problems.push(format!("{table}.{} takes different texts for the same, like `A` and `a` ({loose}), so for the program, one row would have many ids. Write `id: none`", f.name));
                    } else if f.kind == "r" && !unique([t.key.name].into()) {
                        problems.push(format!("two rows of {table} can have the same {}, so it is no id. Write `id: none`", f.name));
                    }
                }
            }
        }
        for c in t.columns {
            let Some(f) = find(all, table, c.name) else {
                problems.push(missing(c.name));
                continue;
            };
            // A password that is missing is one that nothing fits.
            let secret = c.says.starts_with("Password");
            let says = c.says.trim_end_matches('?');
            if !alike(&f.sql, c.sql) || secret && !["text", "character varying", "character"].contains(&f.sql.as_str()) {
                problems.push(match written(f) {
                    Some(w) => format!("{table}.{} is {}, so its type is `{w}` and not `{}`", c.name, f.sql, c.says),
                    None => format!("{table}.{} is {}, which a program cannot use. Leave it out", c.name, f.sql),
                });
            } else if kept && f.null && !c.null && !secret {
                problems.push(format!("{table}.{} can be empty, so its type is `{says}?`", c.name));
            } else if kept && !f.null && c.null {
                problems.push(format!("{table}.{} is never empty, so its type is `{says}`", c.name));
            }
            // It would lead to a row of someone else, and the right to see that one.
            let id = c.refs.and_then(|to| find(all, to.table, to.id));
            if let Some(loose) = f.loose.as_ref().filter(|l| c.refs.is_some() && c.sql == "text" && id.is_none_or(|id| id.loose.as_ref() != Some(*l))) {
                problems.push(looser(table, c, loose));
            } else if let Some(loose) = f.loose.as_ref().filter(|_| c.refs.is_none() && c.sql == "text" && !c.email && !secret) {
                notes.push(format!("{table}.{} takes different texts for the same, like `A` and `a` ({loose}), and there, `==` does too. So to keep which one it was, take that from the row, and not from what someone typed", c.name));
            }
            if !f.labels.is_empty() && !c.choices.is_empty() {
                let more: Vec<_> = f.labels.iter().filter(|l| !c.choices.contains(&l.as_str())).map(|l| format!("`{l}`")).collect();
                let fewer: Vec<_> = c.choices.iter().filter(|l| !f.labels.iter().any(|f| f == *l)).map(|l| format!("`{l}`")).collect();
                if !more.is_empty() {
                    problems.push(format!("{table}.{} can also be {} there. Add that to the enum", c.name, more.join(", ")));
                }
                if !fewer.is_empty() {
                    problems.push(format!("{table}.{} cannot be {} there. Take that out of the enum, or say what it is called: `Paid as \"paid\"`", c.name, fewer.join(", ")));
                }
            }
            if !f.readable || t.inserts && !f.fillable {
                let what = if f.readable { "fill in" } else { "read" };
                problems.push(format!("this user of the database may not {what} {table}.{}: GRANT {} ON {sql} TO ...", c.name, if f.readable { "INSERT" } else { "SELECT" }));
            }
            if kept && c.unique && !unique([c.name].into()) {
                problems.push(format!("two rows of {table} can have the same {}, so it is not `unique`", c.name));
            }
        }
        // The other program could not read what this one makes, or the other way around.
        let ways: Vec<Kept> = passwords(client, all, t).await?.iter().filter_map(|p| Kept::of(p)).collect();
        if let Some((c, first)) = password(t).zip(ways.first()).filter(|(c, _)| !ways.iter().any(|w| w.says() == c.says)) {
            problems.push(format!("the passwords in {table}.{} are not kept the way that this program keeps them, so its type is `{}`", c.name, first.says()));
        } else if let Some(other) = ways.iter().find(|w| !w.known()) {
            notes.push(format!("some passwords in {table} are kept in another way (`{}`). Nobody can sign in with those, until they get a new one", other.says()));
        } else if ways.is_empty() && t.user == Some(Kept::Bcrypt) {
            notes.push(format!("there is no password in {table} yet, so nobody can tell how the other program writes them. This one writes `$2b$`, and PHP only takes `$2y$`. Make the first account with the other program, and start this one again after that"));
        }
        for u in t.uniques.iter().filter(|u| kept && !unique(names_in(u).collect())) {
            problems.push(format!("two rows of {table} can have the same {} together, so that is not `unique`", names_in(u).collect::<Vec<_>>().join(", ")));
        }
        for (_, c) in left_out.iter().filter(|l| l.0.name == t.name) {
            let f = find(all, table, c);
            problems.push(match f.and_then(written) {
                _ if *c == t.key.name => format!("the program adds rows to {table}, but the database does not give them a {c}. Whoever takes care of that table has to change that"),
                Some(w) => format!("the program adds rows to {table} without {c}, which the database requires. Add it to the table in the program: `{c}: {w}`"),
                None => format!("the program adds rows to {table} without {c}, which the database requires, and a program cannot fill that in"),
            });
        }
        // Not wrong, only slow.
        let links = t.columns.iter().filter(|c| c.refs.is_some()).map(|c| format!("({})", sql_name(c.name)));
        for on in links.chain(t.indexes.iter().map(|i| i.to_string())) {
            let want: Vec<&str> = names_in(&on).collect();
            if of[0].kind != "v" && of[0].kind != "f" && !indexes.iter().any(|(of, _, on)| *of == t.name && on.starts_with(&want.iter().map(|w| w.to_string()).collect::<Vec<_>>())) {
                notes.push(format!("{table} has no index on {}, so pages that go by it get slower with every row: CREATE INDEX CONCURRENTLY ON {sql} {on}", want.join(", ")));
            }
        }
    }
    Ok((problems, notes))
}
/// What is wrong with a link that takes `A` and `a` for the same, to an id that does
/// not.
pub(crate) fn looser(table: &str, c: &Column, how: &str) -> String {
    let to = c.refs.map_or(String::new(), |to| format!("{}.{}", to.table, to.id));
    format!("{table}.{} takes different texts for the same, like `A` and `a` ({how}), and {to} does not. So one of its rows could belong to two of there. If it only has to be shown, give it the type `Text`", c.name)
}
/// Some of the passwords that are there, of the first accounts and of the last.
async fn passwords(client: &impl GenericClient, all: &[Found], t: &Table) -> Result<Vec<String>, tokio_postgres::Error> {
    let Some(f) = password(t).and_then(|c| find(all, t.name, c.name)).filter(|f| f.readable) else { return Ok(vec![]) };
    let (p, table) = (exact(&f.name), sql_name(t.name));
    // What a view would have to sort can be anything.
    let last = if f.kept() { format!(" UNION ALL (SELECT {p}::text FROM {table} ORDER BY {} DESC LIMIT 500)", exact(t.key.name)) } else { String::new() };
    let some = format!("SELECT p FROM ((SELECT {p}::text AS p FROM {table} LIMIT 500){last}) AS stored WHERE p <> ''");
    Ok(client.query(&some, &[]).await?.iter().map(|r| r.get(0)).collect())
}
/// What does not go with tables of others, for a server that starts. It starts all
/// the same: whoever changed them did not ask us, and most pages may still work.
/// Also gives some of the passwords that are there.
pub(crate) async fn elsewhere(client: &Client, needs: &Needs) -> Result<(Vec<String>, Vec<String>), String> {
    let all = look(client, needs.tables).await.map_err(|e| why(&e))?;
    let mut problems = strangers(client, &all, needs.tables).await.map_err(|e| why(&e))?.0;
    problems.extend(unheard(client, needs).await);
    let mut some = vec![];
    for t in needs.tables.iter().filter(|t| t.user.is_some()) {
        some = passwords(client, &all, t).await.map_err(|e| why(&e))?;
    }
    Ok((problems, some))
}
/// Has the database read every query, which only it can say something about when
/// somebody else picked the types of the columns. Gives what is wrong with one.
async fn unheard(client: &Client, needs: &Needs) -> Option<String> {
    for q in needs.queries.iter().filter(|_| needs.tables.iter().any(|t| t.theirs)) {
        if let Err(e) = client.prepare(q.sql).await {
            return Some(format!("the database does not take a query of the program: {}, in {}", why(&e), q.sql.chars().take(400).collect::<String>()));
        }
    }
    None
}
/// Most rows of such a table that `migrate` looks at.
const LOOKED_AT: usize = 1_000_000;
/// Says how many rows have something that the program cannot read. Nothing keeps
/// that out, so there can be more of them later.
async fn unreadable(client: &Client, all: &[Found], tables: &[Table]) -> Vec<String> {
    let mut notes = vec![];
    for t in tables.iter().filter(|t| t.theirs) {
        let mut tests: Vec<(&str, String, &str)> = vec![];
        for c in t.columns {
            let (n, f) = (sql_name(c.name), find(all, t.name, c.name));
            if let Some(check) = c.check {
                tests.push((c.name, format!("NOT ({check})"), "something there that the program has no value for, so a page that needs that fails"));
            }
            if !c.null && !c.says.starts_with("Password") && f.is_some_and(|f| !f.kept()) {
                tests.push((c.name, format!("{n} IS NULL"), "nothing there, so its type has to end with a `?`"));
            }
            if t.user.is_some() && c.says.starts_with("Email") && f.is_some_and(|f| f.sql != "citext") {
                tests.push((c.name, format!("{n} <> lower({n})"), "capitals there. These people cannot sign in, because the program looks for small letters. Whoever takes care of that table has to change them"));
            }
        }
        if tests.is_empty() {
            continue;
        }
        let counts: Vec<_> = tests.iter().map(|t| format!("count(*) FILTER (WHERE {})", t.1)).collect();
        let columns: BTreeSet<_> = tests.iter().map(|t| sql_name(t.0)).collect();
        let few = format!("SELECT {} FROM {} LIMIT {LOOKED_AT}", columns.into_iter().collect::<Vec<_>>().join(", "), sql_name(t.name));
        match client.query_one(&format!("SELECT {} FROM ({few}) AS few", counts.join(", ")), &[]).await {
            Ok(r) => notes.extend(tests.iter().enumerate().map(|(i, t)| (r.get::<_, i64>(i), t)).filter(|(n, _)| *n > 0).map(|(n, (column, _, what))| {
                format!("{}.{column}: {n} {} {what}", t.name, if n == 1 { "row has" } else { "rows have" })
            })),
            Err(e) => notes.push(format!("nobody knows whether the program can read all rows of {}: {}", t.name, why(&e))),
        }
    }
    notes
}

// ---- migrate -------------------------------------------------------------------

/// What `migrate` says when it did not get to a table in time.
const BUSY: &str = "migration refused: other programs kept a table busy. Try again.";

fn refused(e: tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(d) if d.code().code() == "55P03" => BUSY.into(),
        // Something else needs what should go, and only the details say what.
        Some(d) if d.code().code() == "2BP01" => format!("migration refused: {}: {}", d.message(), d.detail().unwrap_or("").replace('\n', ", ")),
        Some(d) => format!("migration refused: {}", d.message()),
        None => why(&e),
    }
}

/// Two servers starting at once take turns. Nobody waits inside of the database for
/// that: whoever makes an index there waits until all others are done with what they
/// ask at that moment, and then both would wait for each other.
const TURN: &str = "SELECT pg_try_advisory_lock(7310577101)";
async fn wait_turn(client: &Client) -> Result<(), String> {
    // What the server itself may take for a page says nothing about this. And a time
    // without a zone in a table of others is one in UTC. Nothing is special about a
    // backslash, whatever this database was told.
    client.batch_execute("SET statement_timeout = 0; SET timezone = 'UTC'; SET standard_conforming_strings = on").await.map_err(refused)?;
    let mut waited = 0;
    while !yes(client, TURN).await? {
        waited += 1;
        if waited == 50 {
            log!("[note] Another `migrate` is at work on this database. This one waits until that is done.");
        }
        sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}
/// A step that happens as a whole or not at all. It does not wait long for a
/// table: everyone else who wants to use it has to wait behind us.
async fn step(client: &mut Client) -> Result<Transaction<'_>, String> {
    let tx = client.transaction().await.map_err(refused)?;
    tx.batch_execute("SET LOCAL lock_timeout = '5s'").await.map_err(refused)?;
    Ok(tx)
}
async fn run(client: &mut Client, sql: &str) -> Result<(), String> {
    if sql.is_empty() {
        return Ok(());
    }
    let tx = step(client).await?;
    tx.batch_execute(sql).await.map_err(refused)?;
    tx.commit().await.map_err(refused)
}
async fn yes(client: &Client, question: &str) -> Result<bool, String> {
    Ok(client.query_one(question, &[]).await.map_err(refused)?.get(0))
}

/// Functions that rules use: what they look up names with, and what they look into
/// lists with. They only use what every database has, or a backup could not be
/// read again.
async fn add_functions(client: &mut Client, tables: &[Table]) -> Result<(), String> {
    let used = |name: &str| tables.iter().filter(|t| !t.theirs).flat_map(|t| t.columns).any(|c| c.check.is_some_and(|c| c.contains(name)));
    let mut all: Vec<(String, Vec<(&str, String)>)> = vec![];
    // Only names from our list pass: alone, all of a list, or all of a list in JSON.
    // Postgres keeps the list ready for as long as a connection lasts, which it only
    // does in this language.
    for (name, keys) in [parse::known(true), parse::known(false)] {
        let kinds = [("text", "? v"), ("text[]", "?& v"), ("jsonb", "?& ARRAY(SELECT jsonb_array_elements_text(v))")];
        all.push((name, kinds.map(|(of, test)| (of, format!("'{keys}'::jsonb {test}"))).into()));
    }
    // How long the texts in a list may be, how large exact numbers in JSON, and
    // whether all in a list are addresses.
    let (list, json) = ("unnest(v)", "jsonb_array_elements_text(v)");
    let none = |of: &str, test: &str| format!("NOT EXISTS (SELECT FROM {of} AS x WHERE {test})");
    let long = "char_length(x) NOT BETWEEN low AND high";
    let address = format!("x !~ '{}' OR char_length(x) > {}", parse::small_address(), parse::LONGEST_ADDRESS);
    all.push((parse::LENGTHS.into(), vec![("text[], low bigint, high bigint", none(list, long)), ("jsonb, low bigint, high bigint", none(json, long))]));
    all.push((parse::ADDRESSES.into(), vec![("text[]", none(list, &address))]));
    all.push((parse::AMOUNTS.into(), vec![("jsonb, low numeric, high numeric", none(json, "x::numeric NOT BETWEEN low AND high"))]));
    for (name, kinds) in all.into_iter().filter(|(name, _)| used(name)) {
        let there = "SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE n.nspname = current_schema() AND p.proname = $1";
        if client.query_one(there, &[&name]).await.map_err(refused)?.get::<_, i64>(0) >= kinds.len() as i64 {
            continue;
        }
        let make = |(of, test): &(&str, String)| {
            let types: Vec<&str> = of.split(", ").map(|p| p.rsplit(' ').next().unwrap_or(p)).collect();
            format!(
                "CREATE OR REPLACE FUNCTION {name}(v {of}) RETURNS boolean LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$ BEGIN RETURN {test}; END $$;\n\
                 GRANT EXECUTE ON FUNCTION {name}({}) TO PUBLIC;\n",
                types.join(", ")
            )
        };
        run(client, &kinds.iter().map(make).collect::<String>()).await?;
    }
    Ok(())
}

/// What the database says about a column or a table of ours that the program does not
/// use. Next to one of those, a new one is not taken for the same.
const UNUSED: &str = "The OPlang program does not use this.";
fn marked(note: &Option<String>) -> bool {
    note.as_ref().is_some_and(|n| n.ends_with(UNUSED))
}
/// What to write there now, if that changes. What someone else wrote stays.
fn remark(note: &Option<String>, used: bool) -> Option<String> {
    let old = note.as_deref().unwrap_or("");
    match old.strip_suffix(UNUSED) {
        Some(before) if used => Some(before.trim_end().into()),
        None if !used => Some(format!("{old} {UNUSED}").trim_start().into()),
        _ => None,
    }
}
/// Columns of a table of ours that the program neither uses nor takes out. Those
/// that the database has marked as such are known already.
fn unused<'a>(all: &'a [Found], t: &'a Table) -> impl Iterator<Item = &'a Found> {
    all.iter().filter(|f| f.table == t.name && f.kept() && !marked(&f.note) && f.name != t.key.name)
        .filter(|f| !t.gone.contains(&f.name.as_str()) && !t.columns.iter().any(|c| c.name == f.name))
}
/// A table of ours that the program does not have, or one that could be: it is in the
/// same place, and we may change it.
struct Other {
    name: String,
    note: Option<String>,
    /// Whether it has rules like those that `migrate` makes.
    made: bool,
    /// The name and the type of each.
    columns: Vec<(String, String)>,
}
const OTHERS: &str = "SELECT t.relname::text, obj_description(t.oid, 'pg_class'), \
     EXISTS (SELECT FROM pg_constraint k WHERE k.conrelid = t.oid AND k.conname ~ '^op_(ck|fk)_[0-9a-f]{16}_') \
     OR EXISTS (SELECT FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid WHERE x.indrelid = t.oid AND i.relname ~ '^op_(uq|ix)_[0-9a-f]{16}_'), \
     array_agg(a.attname::text ORDER BY a.attnum), array_agg(format_type(a.atttypid, a.atttypmod) ORDER BY a.attnum) \
     FROM pg_class t JOIN pg_attribute a ON a.attrelid = t.oid \
     WHERE t.relnamespace = quote_ident(current_schema())::regnamespace AND t.relkind = 'r' AND t.relname !~ '^op_' AND a.attnum > 0 AND NOT a.attisdropped \
     AND pg_has_role(t.relowner, 'USAGE') GROUP BY t.oid, t.relname ORDER BY t.relname";
async fn others(client: &Client, needs: &Needs) -> Result<Vec<Other>, String> {
    let one = |r: &Row| Other { name: r.get(0), note: r.get(1), made: r.get(2), columns: r.get::<_, Vec<String>>(3).into_iter().zip(r.get::<_, Vec<String>>(4)).collect() };
    let all = client.query(OTHERS, &[]).await.map_err(refused)?;
    // One of another program has the name of its schema before it, or not.
    let known = |name: &str| needs.gone.contains(&name) || needs.tables.iter().any(|t| t.name == name || t.theirs && t.name.rsplit('.').next() == Some(name));
    Ok(all.iter().map(one).filter(|o| !known(&o.name)).collect())
}
impl Other {
    /// How many columns this has in common with a table of the program, if that is so
    /// many that one of them could be the other with a new name.
    fn like(&self, t: &Table) -> Option<usize> {
        let both = t.columns.iter().filter(|c| self.columns.iter().any(|(n, ty)| *n == c.name && usable(ty, c.sql))).count();
        let most = t.columns.len().max(self.columns.iter().filter(|c| c.0 != t.key.name).count());
        (both > 1 && both == t.columns.len() || 2 * both > most).then_some(both)
    }
}
/// The line that takes a column out.
fn going(name: &str) -> String {
    match name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && !name.starts_with(|c: char| c.is_ascii_digit()) {
        true => format!("drop .{name}"),
        false => format!("drop .old as \"{name}\""),
    }
}

/// A name that was changed in the program and not in the database looks like
/// something new, next to something that nobody uses any more. Everything would
/// still be there, but nobody would see it. So this asks what it is.
async fn forgotten(client: &Client, all: &[Found], needs: &Needs, others: &[Other]) -> Result<(), String> {
    let ours = || needs.tables.iter().filter(|t| !t.theirs);
    let some = |table: &str| format!("SELECT EXISTS (SELECT FROM {})", exact(table));
    for t in ours() {
        let there = all.iter().any(|f| f.table == t.name);
        for c in t.columns.iter().filter(|c| there && find(all, t.name, c.name).is_none()) {
            let Some(old) = unused(all, t).find(|f| usable(&f.sql, c.sql)) else { continue };
            if yes(client, &some(t.name)).await? {
                let (table, new, old, go) = (t.name, c.name, &old.name, going(&old.name));
                return Err(format!(
                    "migration refused: {table}.{new} is new, and the program no longer uses {table}.{old}, which has the same type. Nothing was changed. \
                     If that is the same column with another name, say so in the table: `{new}: {} as \"{old}\"`. If it can go, with all that is in it, write `{go}` there. \
                     To keep it without using it, take it out of the program in one update, and add .{new} in the next.",
                    c.says
                ));
            }
        }
    }
    // The same for a whole table.
    let new: Vec<&Table> = ours().filter(|t| !t.name.starts_with("op_") && !all.iter().any(|f| f.table == t.name)).collect();
    for o in others.iter().filter(|o| !marked(&o.note)) {
        let (old, note) = (&o.name, o.note.as_ref().map_or(String::new(), |n| n.clone() + ", "));
        let other = |t: &&&Table| !note.contains(&format!("not {}, ", t.name));
        let Some((both, t)) = new.iter().filter(other).filter_map(|t| Some((o.like(t)?, t))).max_by_key(|x| x.0) else { continue };
        if yes(client, &some(old)).await? {
            let what = if both == t.columns.len() { "all".into() } else { format!("{both}") };
            return Err(format!(
                "migration refused: the table {0} is new, and {old}, which the program does not use, has {what} of its columns. Nothing was changed. \
                 If that is the same table with another name, say so: `table ... as \"{old}\"`. If it can go, with all that is in it, write `drop table ... as \"{old}\"` next to the tables. \
                 If it is something else, write that down in the database: COMMENT ON TABLE {1} IS '{2}not {0}'",
                t.name, exact(old), note.replace('\'', "''")
            ));
        }
    }
    Ok(())
}

/// A table from this size on gets an index while others go on saving. That takes
/// about twice as long, and it cannot be a part of a larger step.
const LARGE: i64 = 16 << 20;
async fn large(client: &Client, tables: &[Table]) -> Result<Vec<String>, String> {
    let rows = ask(client, tables, "SELECT w.name, pg_table_size(w.oid) FROM w JOIN pg_class t ON t.oid = w.oid WHERE t.relkind = 'r'").await.map_err(refused)?;
    Ok(rows.iter().filter(|r| r.get::<_, i64>(1) >= LARGE).map(|r| r.get(0)).collect())
}
async fn build(client: &Client, r: &Rule) -> Result<(), String> {
    log!("[note] {} is a large table, so making the index {} can take a while. Everyone can go on saving meanwhile.", r.table, r.name);
    // It waits until everyone is done who was busy with the table when it began.
    client.batch_execute("SET lock_timeout = '10min'").await.map_err(refused)?;
    let done = client.batch_execute(&r.sql.replacen("INDEX", "INDEX CONCURRENTLY", 1)).await;
    if done.is_err() {
        // What is left of it would be in the way of everyone who saves something.
        let _ = remove(client, &r.name).await;
    }
    client.batch_execute("RESET lock_timeout").await.map_err(refused)?;
    done.map_err(refused)
}
async fn remove(client: &Client, index: &str) -> Result<(), String> {
    // This waits for everyone too, and someone may never be done.
    client.batch_execute("SET lock_timeout = '10min'").await.map_err(refused)?;
    let done = client.batch_execute(&format!("DROP INDEX CONCURRENTLY IF EXISTS {}", exact(index))).await.map_err(refused);
    client.batch_execute("RESET lock_timeout").await.map_err(refused)?;
    done
}

/// Adds what is missing, and replaces our own indexes and constraints that
/// changed. It only drops a column or a table when the program says so. `migrate
/// add` only adds: during an update, the version that still has the visitors needs
/// its own rules until the new one has shown that it works. A plain `migrate` after
/// that takes them out.
pub async fn migrate(client: &mut Client, needs: &Needs, how: Option<&str>) -> Result<(), String> {
    let only_add = match how {
        None | Some("tables") => false,
        Some("add") => true,
        Some(other) => return Err(format!("there is no `migrate {other}`. Use `migrate`, or `migrate add`, which leaves what an older version of the program needs, or `migrate tables`, which leaves out the `first_rows`.")),
    };
    wait_turn(client).await?;
    let done = work(client, needs, only_add).await;
    let _ = client.batch_execute("SELECT pg_advisory_unlock(7310577101)").await;
    done
}
async fn work(client: &mut Client, needs: &Needs, only_add: bool) -> Result<(), String> {
    let tables = needs.tables;
    let ours = || tables.iter().filter(|t| !t.theirs);
    if let Some(problem) = twice(client, tables, needs.gone).await.map_err(refused)? {
        return Err(problem);
    }
    let columns = look(client, tables).await.map_err(refused)?;
    if let Some(problem) = sessions(client, &columns, tables).await? {
        return Err(problem);
    }
    let unfit = unfit(&columns, tables);
    if !unfit.is_empty() {
        return Err(mismatch(&unfit, true));
    }
    let (problems, mut notes) = strangers(client, &columns, tables).await.map_err(refused)?;
    if !problems.is_empty() {
        return Err(format!("the program does not match the tables that another program takes care of: {}.", problems.join(". ")));
    }
    let others = others(client, needs).await?;
    forgotten(client, &columns, needs, &others).await?;
    let old = others.iter().filter(|o| o.made && !marked(&o.note));
    notes.extend(old.map(|o| format!("the program no longer has the table {0}. What is in there stays. To remove it, with all that is in it, write `drop table ... as \"{0}\"` next to the tables", o.name)));
    for t in ours() {
        let names: Vec<&str> = unused(&columns, t).map(|f| f.name.as_str()).collect();
        if let Some(first) = names.first() {
            notes.push(format!("the program does not use {}.{}. What is in there stays. To remove it, write `{}` in the table", t.name, names.join(&format!(" and {}.", t.name)), going(first)));
        }
    }
    for (t, c) in ours().flat_map(|t| t.columns.iter().map(move |c| (t, c))) {
        let new = columns.iter().any(|f| f.table == t.name) && find(&columns, t.name, c.name).is_none();
        if new && !c.null && c.default.is_none() && yes(client, &format!("SELECT EXISTS (SELECT FROM \"{}\")", t.name)).await? {
            return Err(format!("migration refused: {}.{} is new, and the rows that are there have nothing for it. Nothing was changed. Give it a default, or let its type end with a `?`.", t.name, c.name));
        }
    }
    let emptier = emptiness(&columns, tables, &left_out(client, tables).await.map_err(refused)?);
    for e in emptier.iter().filter(|e| e.never && e.is.is_some_and(|c| c.default.is_none())) {
        if yes(client, &e.some()).await? {
            return Err(format!("migration refused: {}.{} is empty in some row, and in the program it never is. Nothing was changed. Fill in those rows, give it a default, or let its type end with a `?`.", e.table, e.column));
        }
    }
    add_functions(client, tables).await?;
    let (rules, there) = (rules(tables), made(client).await.map_err(refused)?);
    unbroken(client, &rules, &there, &columns, false).await?;
    for t in ours().filter(|t| t.key.sql == "bigint") {
        for c in t.columns.iter().filter(|c| c.email && find(&columns, t.name, c.name).is_some()) {
            // Without this, only the few who have such an address notice.
            if let Err(e) = known_addresses(client, t.name, c).await {
                log!("[note] Mail addresses in {}.{} with letters outside of English after the `@` stay as they are: {}", t.name, c.name, why(&e));
            }
        }
    }
    unbroken(client, &rules, &there, &columns, true).await?;

    // An index on columns that are there comes first, in a step of its own. On a
    // large table that takes long, and meanwhile others can still read it. In
    // one step with a new column they could not: that keeps everyone out.
    let large = large(client, tables).await?;
    for m in there.iter().filter(|m| !m.constraint && !m.sure && ours().any(|t| t.name == m.table)) {
        // Something ended the program that made it.
        log!("[note] The index {} on {} was never finished, so it is made again. That waits until everyone is done who is busy with the table.", m.name, m.table);
        remove(client, &m.name).await?;
    }
    let early = rules.iter().filter(|r| r.about.is_none() && !there.iter().any(|m| m.is(r) && m.sure)).filter(|r| {
        // The names in quotes after the table.
        let mut on = names_in(&r.sql).skip(2).peekable();
        on.peek().is_some() && on.all(|c| find(&columns, r.table, c).is_some())
    });
    let (slow, quick): (Vec<&Rule>, Vec<&Rule>) = early.partition(|r| large.iter().any(|t| t == r.table));
    run(client, &quick.iter().map(|r| format!("{};\n", r.sql)).collect::<String>()).await?;
    let mut done = Ok(());
    for r in &slow {
        done = build(client, r).await;
        if done.is_err() {
            break;
        }
    }
    if done.is_ok() {
        done = change(client, tables, &rules, &emptier, &large, only_add).await;
    }
    if let Err(e) = done {
        // After a busy table, whoever tries again finds these indexes made. After
        // anything else, the version of the program that runs goes on as it is,
        // and a new `unique` would refuse what it saves. So they go again.
        if e != BUSY {
            let mut undone = run(client, &quick.iter().map(|r| format!("DROP INDEX IF EXISTS \"{}\";\n", r.name)).collect::<String>()).await;
            for r in &slow {
                undone = undone.and(remove(client, &r.name).await);
            }
            if undone.is_err() {
                return Err(format!("{}. The indexes that were made before it are still there. `migrate` of the version that runs now takes them out.", e.trim_end_matches('.')));
            }
        }
        return Err(e);
    }
    // Those on new columns of a large table.
    let there = made(client).await.map_err(refused)?;
    for r in rules.iter().filter(|r| r.about.is_none() && !there.iter().any(|m| m.is(r))) {
        build(client, r).await?;
    }
    // Every time, because an earlier run may have been interrupted.
    if let Some((user, password)) = ours().find_map(|t| Some((t.name, password(t)?.name))) {
        client.batch_execute(&format!("UPDATE op_session s SET password = sha256(convert_to(u.\"{password}\", 'UTF8')) FROM \"{user}\" u WHERE u.id = s.user_id AND s.password = '\\x00'")).await.map_err(refused)?;
    }
    // Files from before still are.
    if files(tables) {
        client.batch_execute("UPDATE op_file SET data = data || '' WHERE pg_column_size(data) < octet_length(data)").await.map_err(refused)?;
    }

    // Others can read and save while this looks at all rows. It also finishes
    // what an earlier run did not get to.
    for r in rules.iter().filter(|r| there.iter().any(|m| m.is(r) && !m.sure)) {
        run(client, &format!("ALTER TABLE \"{}\" VALIDATE CONSTRAINT \"{}\"", r.table, r.name)).await?;
    }
    for e in emptier.iter().filter(|e| e.never) {
        never_empty(client, e, only_add).await?;
    }
    if !only_add {
        no_filling(client, tables).await?;
        take_out(client, needs, &others).await?;
        notes.extend(in_the_way(client, needs).await?);
    }
    notes.extend(unreadable(client, &columns, tables).await);
    notes.iter().for_each(|n| log!("[note] {n}."));
    if let Some(problem) = unheard(client, needs).await {
        return Err(problem);
    }
    verify(client, tables).await
}
fn files(tables: &[Table]) -> bool {
    tables.iter().any(|t| t.name == OWN_FILE.table)
}

/// Adding a rule keeps everyone out of the table while Postgres looks at all of its
/// rows. So this looks for one that breaks it first, which bothers nobody.
async fn unbroken(client: &Client, rules: &[Rule], there: &[Made], columns: &[Found], email: bool) -> Result<(), String> {
    for r in rules.iter().filter(|r| !there.iter().any(|m| m.is(r))) {
        let Some(about) = r.about.as_ref().filter(|a| a.email == email) else { continue };
        if find(columns, r.table, about.column).is_none() || about.to.is_some_and(|to| find(columns, to.table, to.id).is_none()) {
            continue;
        }
        if let Some(row) = client.query_opt(&about.wrong, &[]).await.map_err(refused)? {
            // Some addresses were just written in another way.
            let nothing = if email { "" } else { " Nothing was changed." };
            return Err(format!(
                "migration refused: what the program needs in {}.{} is violated by some row, like the one with the id {}.{nothing} Correct those rows, or change the program.",
                r.table, about.column, row.get::<_, String>(0).escape_debug()
            ));
        }
    }
    Ok(())
}

impl Emptier {
    /// Asks whether it is empty in some row.
    fn some(&self) -> String {
        format!("SELECT EXISTS (SELECT FROM \"{}\" WHERE {} IS NULL)", self.table, exact(&self.column))
    }
}
/// Has the database fill in a column that the version from before may leave empty,
/// and this one never finds like that. Until the next step, both save something.
/// Gives the name for that, and what makes it.
fn filling(e: &Emptier) -> Option<(String, String)> {
    let default = e.is.filter(|_| e.never)?.default?;
    let (table, column) = (e.table, exact(&e.column));
    let note = format!("INSERT INTO op_filled VALUES ({}, NEW.id::text, NEW.{column}::text);", e.place());
    let body = format!("BEGIN NEW.{column} := {default}; {note} RETURN NEW; END").replace('\'', "''");
    let make = |name: &str| format!(
        "CREATE OR REPLACE FUNCTION \"{name}\"() RETURNS trigger LANGUAGE plpgsql AS '{body}';\n\
         DROP TRIGGER IF EXISTS \"{name}\" ON \"{table}\";\n\
         CREATE TRIGGER \"{name}\" BEFORE INSERT OR UPDATE ON \"{table}\" FOR EACH ROW WHEN (NEW.{column} IS NULL) EXECUTE FUNCTION \"{name}\"();\n"
    );
    Some(named("fill", table, &e.column, &make))
}
/// Which empty places an update has filled in, and with what. When it is given up,
/// the version from before finds them empty again.
const FILLED: &str = "CREATE TABLE IF NOT EXISTS op_filled (place text, name text, row text, was text);\n";
impl Emptier {
    fn place(&self) -> String {
        format!("{}, {}", quoted(self.table), quoted(&self.column))
    }
}
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
/// Functions that are there, from the step before or from one that was given up.
const FILLING: &str = "SELECT p.oid::regprocedure::text FROM pg_proc p WHERE p.pronamespace = quote_ident(current_schema())::regnamespace AND p.proname ~ '^op_fill_[0-9a-f]{16}_'";
async fn no_filling(client: &mut Client, tables: &[Table]) -> Result<(), String> {
    let all = client.query(FILLING, &[]).await.map_err(refused)?;
    // First of all, or they would fill in again what is taken back here.
    run(client, &all.iter().map(|r| format!("DROP FUNCTION {} CASCADE;\n", r.get::<_, &str>(0))).collect::<String>()).await?;
    if !yes(client, "SELECT to_regclass(quote_ident(current_schema()) || '.op_filled') IS NOT NULL").await? {
        return Ok(());
    }
    // Where this version has nothing for some rows, the update that filled them in was
    // given up.
    for r in client.query("SELECT DISTINCT place, name FROM op_filled", &[]).await.map_err(refused)? {
        let (table, column): (&str, &str) = (r.get(0), r.get(1));
        let Some(t) = tables.iter().find(|t| !t.theirs && t.name == table && t.columns.iter().any(|c| c.name == column && c.null)) else { continue };
        let (c, id, of) = (exact(column), t.key.sql, format!("place = {} AND name = {}", quoted(table), quoted(column)));
        in_parts(client, "op_filled", &format!(
            "WITH f AS (DELETE FROM op_filled WHERE {of} AND {PART} RETURNING op_filled.row AS id, was) \
             UPDATE \"{table}\" t SET {c} = NULL FROM f WHERE t.id = f.id::{id} AND t.{c}::text = f.was"
        )).await?;
    }
    run(client, "DROP TABLE op_filled").await
}
/// What takes one part of a table at a time, by where the rows are. Whoever wants to
/// save something in one of them never has to wait for longer than a part takes.
const PART: &str = "ctid = ANY(ARRAY(SELECT format('(%s,%s)', page, line)::tid FROM generate_series($1::bigint, $1 + 63) page, generate_series(1, current_setting('block_size')::int / 28) line))";
/// Does that with all that are there, and says with how many rows. `sql` has `PART` in it.
async fn in_parts(client: &Client, table: &str, sql: &str) -> Result<u64, String> {
    let pages = format!("SELECT pg_relation_size({}::regclass) / current_setting('block_size')::int", quoted(&exact(table)));
    let pages: i64 = client.query_one(&pages, &[]).await.map_err(refused)?.get(0);
    let (sql, mut rows) = (client.prepare(sql).await.map_err(refused)?, 0);
    for page in (0..pages).step_by(64) {
        rows += client.execute(&sql, &[&page]).await.map_err(refused)?;
    }
    Ok(rows)
}
/// A column that could be empty and no longer can. While the version from before
/// still has the visitors, it may leave some empty. So the rule only comes after it.
async fn never_empty(client: &mut Client, e: &Emptier, only_add: bool) -> Result<(), String> {
    let alter = format!("ALTER TABLE \"{}\" ALTER COLUMN {}", e.table, exact(&e.column));
    let default = e.is.and_then(|c| c.default).filter(|_| !only_add);
    if let Some(default) = default {
        run(client, &format!("{alter} SET DEFAULT {default}")).await?;
    }
    let done = fill_in(client, e, only_add).await;
    if done.is_err() && default.is_some() && !e.filled {
        // Then the version from before goes on, and what it leaves out has to be empty.
        let _ = run(client, &format!("{alter} DROP DEFAULT")).await;
    }
    done
}
async fn fill_in(client: &mut Client, e: &Emptier, only_add: bool) -> Result<(), String> {
    let (table, column) = (e.table, &e.column);
    if let Some(default) = e.is.and_then(|c| c.default) {
        let fill = |which: &str| {
            let fill = format!("UPDATE \"{table}\" SET \"{column}\" = {default} WHERE \"{column}\" IS NULL{which}");
            match only_add {
                true => format!("WITH filled AS ({fill} RETURNING id::text, \"{column}\"::text) INSERT INTO op_filled SELECT {}, * FROM filled", e.place()),
                false => fill,
            }
        };
        let mut n = 0;
        if yes(client, &e.some()).await? {
            n = in_parts(client, table, &fill(&format!(" AND {PART}"))).await?;
            // Someone may have changed a row meanwhile, which moves it.
            n += client.execute(&fill(""), &[]).await.map_err(refused)?;
        }
        if n > 0 {
            log!("[note] {table}.{column} was empty in {n} {}. There it has its default now.", if n == 1 { "row" } else { "rows" });
        }
    }
    if only_add {
        return Ok(());
    }
    // Postgres looks at all rows for it, and keeps everyone out meanwhile, unless
    // it knows from another rule that none is empty.
    let (name, sql) = named("ck", table, column, &|name| format!("ALTER TABLE \"{table}\" ADD CONSTRAINT \"{name}\" CHECK (\"{column}\" IS NOT NULL) NOT VALID"));
    run(client, &sql).await?;
    if let Err(e) = run(client, &format!("ALTER TABLE \"{table}\" VALIDATE CONSTRAINT \"{name}\"")).await {
        let _ = run(client, &format!("ALTER TABLE \"{table}\" DROP CONSTRAINT \"{name}\"")).await;
        return Err(if e == BUSY { e } else { format!("migration refused: {table}.{column} is empty in some row, and in the program it never is. Fill in those rows, and run `migrate` again.") });
    }
    run(client, &format!("ALTER TABLE \"{table}\" ALTER COLUMN \"{column}\" SET NOT NULL; ALTER TABLE \"{table}\" DROP CONSTRAINT \"{name}\"")).await
}

/// Takes out what the program says can go, and marks what it only does not use.
async fn take_out(client: &mut Client, needs: &Needs, others: &[Other]) -> Result<(), String> {
    let not = |what: String, e: String| if e == BUSY { e } else { format!("{what} cannot go: {}", e.trim_start_matches("migration refused: ")) };
    let (mut going, mut names) = (vec![], vec![]);
    for t in needs.gone {
        // Only one in our own place, or this could be the table of someone else.
        let own = format!("quote_ident(current_schema()) || '.' || quote_ident('{t}')");
        let r = client.query_one(&format!("SELECT to_regclass({own}) IS NOT NULL, {own}"), &[]).await.map_err(refused)?;
        if r.get(0) {
            going.push(*t);
            names.push(r.get::<_, String>(1));
        }
    }
    if !going.is_empty() {
        // All at once, because they can point to each other.
        let what = format!("the table{} {}", if going.len() > 1 { "s" } else { "" }, going.join(" and "));
        run(client, &format!("DROP TABLE {}", names.join(", "))).await.map_err(|e| not(what, e))?;
        going.iter().for_each(|t| log!("[note] The table {t} is gone, as the program says."));
    }
    let mut marks: Vec<(String, String)> = others.iter().filter(|o| o.made).filter_map(|o| Some((format!("TABLE {}", exact(&o.name)), remark(&o.note, false)?))).collect();
    let known = "SELECT relname::text, obj_description(oid, 'pg_class') FROM pg_class WHERE relnamespace = quote_ident(current_schema())::regnamespace AND relkind = 'r' AND relname = ANY($1)";
    let names: Vec<&str> = needs.tables.iter().filter(|t| !t.theirs).map(|t| t.name).collect();
    for r in client.query(known, &[&names]).await.map_err(refused)? {
        marks.extend(remark(&r.get(1), true).map(|to| (format!("TABLE {}", exact(r.get(0))), to)));
    }
    for f in look(client, needs.tables).await.map_err(refused)?.iter().filter(|f| f.kept()) {
        let Some(t) = needs.tables.iter().find(|t| !t.theirs && t.name == f.table) else { continue };
        let column = format!("\"{}\".{}", t.name, exact(&f.name));
        if t.gone.contains(&f.name.as_str()) {
            run(client, &format!("ALTER TABLE \"{}\" DROP COLUMN {}", t.name, exact(&f.name))).await.map_err(|e| not(format!("{}.{}", t.name, f.name), e))?;
            log!("[note] {}.{} is gone, as the program says.", t.name, f.name);
            continue;
        }
        let used = f.name == t.key.name || t.columns.iter().any(|c| c.name == f.name);
        marks.extend(remark(&f.note, used).map(|to| (format!("COLUMN {column}"), to)));
    }
    let sql: String = marks.iter().map(|(of, to)| format!("COMMENT ON {of} IS {};\n", quoted(to))).collect();
    // That is for the next time, so it is no reason to say that something failed.
    let _ = run(client, &sql).await;
    Ok(())
}
/// A table that the program no longer has can still point to rows of others, and
/// keep them from being deleted. Nobody would think of that one.
async fn in_the_way(client: &Client, needs: &Needs) -> Result<Vec<String>, String> {
    let sql = "SELECT DISTINCT t.relname::text, o.relname::text FROM pg_constraint k JOIN pg_class t ON t.oid = k.conrelid JOIN pg_class o ON o.oid = k.confrelid \
         WHERE t.relnamespace = quote_ident(current_schema())::regnamespace AND o.relnamespace = t.relnamespace \
         AND k.contype = 'f' AND k.confdeltype IN ('a', 'r') AND k.conname ~ '^op_fk_[0-9a-f]{16}_' ORDER BY 1, 2";
    let all = client.query(sql, &[]).await.map_err(refused)?;
    let ours = |name: &str| needs.tables.iter().any(|t| !t.theirs && t.name == name);
    let unknown = all.iter().map(|r| (r.get::<_, &str>(0), r.get::<_, &str>(1))).filter(|(t, o)| !ours(t) && !t.starts_with("op_") && ours(o));
    Ok(unknown.map(|(t, o)| format!("no row of {o} that the old table {t} points to can be deleted, until that table is gone: `drop table ... as \"{t}\"`")).collect())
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

/// Whether the table with sessions is of the same people as before.
async fn sessions(client: &Client, all: &[Found], tables: &[Table]) -> Result<Option<String>, String> {
    let (Some(user), Some(id)) = (tables.iter().find(|t| t.user.is_some()), find(all, SESSIONS, "user_id")) else { return Ok(None) };
    let to = "SELECT c.confrelid = w.oid FROM w CROSS JOIN pg_constraint c JOIN w s ON s.name = 'op_session' AND s.oid = c.conrelid WHERE c.contype = 'f' AND w.name = $4";
    let names = [user.name, SESSIONS];
    let (sql, theirs) = (names.map(sql_name), [user.theirs, false]);
    let to = client.query_opt(&format!("{ABOUT} {to}"), &[&names.as_slice(), &sql.as_slice(), &theirs.as_slice(), &user.name]).await.map_err(refused)?;
    let same = match to {
        Some(r) => !user.theirs && r.get::<_, Option<bool>>(0) == Some(true),
        None => user.theirs,
    };
    Ok((id.sql != user.key.sql || !same).then(|| format!(
        "the people who sign in are now those in {}, and {SESSIONS} is about others. Nothing was changed. These only say who is signed in, so if everyone may sign in again: DROP TABLE {SESSIONS}{}",
        user.name, if find(all, "op_token", "id").is_some() { ", op_token" } else { "" }
    )))
}

/// The step of `migrate` that changes tables: new ones, new columns, and the
/// rules. All of it happens, or none. It leaves out indexes on new columns of a
/// large table.
async fn change(client: &mut Client, tables: &[Table], rules: &[Rule], emptier: &[Emptier], large: &[String], only_add: bool) -> Result<(), String> {
    let tx = step(client).await?;
    let found = look(&tx, tables).await.map_err(refused)?;
    let there = |table: &str, column: &str| find(&found, table, column).is_some();
    let mut sql = String::new();
    let ours = || tables.iter().filter(|t| !t.theirs);
    for t in ours() {
        let id = match t.key.sql {
            "uuid" => "id uuid PRIMARY KEY DEFAULT gen_random_uuid()",
            "text" => "id text COLLATE \"C\" PRIMARY KEY",
            _ => "id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY",
        };
        let _ = writeln!(sql, "CREATE TABLE IF NOT EXISTS \"{}\" ({id});", t.name);
    }
    for t in ours() {
        // Even asking for a column that exists would lock the table.
        for c in t.columns.iter().filter(|c| !there(t.name, c.name)) {
            let null = if c.null { "" } else { " NOT NULL" };
            // Without this, text sorts differently on every server. The program
            // itself compares it like this too. What points to a row of others
            // is like the id there.
            let order = if c.sql == "text" && !c.refs.is_some_and(|r| r.theirs) { " COLLATE \"C\"" } else { "" };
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
    for e in emptier {
        let (alter, n) = (format!("ALTER TABLE \"{}\"", e.table), exact(&e.column));
        let _ = match (e.never, e.is) {
            // That comes later, see `filling` and `never_empty`.
            (true, _) => continue,
            // With a default, what the program leaves out would not be empty.
            (false, Some(_)) => writeln!(sql, "{alter} ALTER COLUMN {n} DROP NOT NULL, ALTER COLUMN {n} DROP DEFAULT;"),
            (false, None) => writeln!(sql, "{alter} ALTER COLUMN {n} DROP NOT NULL;"),
        };
    }
    if only_add {
        let all: String = emptier.iter().filter_map(filling).map(|f| f.1).collect();
        if !all.is_empty() {
            sql.extend([FILLED, &all]);
        }
    } else {
        // From an update that was given up. What the program leaves out has to be empty.
        for f in found.iter().filter(|f| f.null && f.filled && f.kept()) {
            if ours().any(|t| t.name == f.table && t.columns.iter().any(|c| c.null && c.name == f.name)) {
                let _ = writeln!(sql, "ALTER TABLE \"{}\" ALTER COLUMN {} DROP DEFAULT;", f.table, exact(&f.name));
            }
        }
    }
    let sessions = there(SESSIONS, "token");
    if let Some(user) = tables.iter().find(|t| t.user.is_some()).filter(|_| !sessions) {
        let id = match (user.key.sql, user.theirs) {
            ("text", false) => "text COLLATE \"C\"",
            (id, _) => id,
        };
        let to = if user.theirs { String::new() } else { format!(" REFERENCES \"{}\"(id) ON DELETE CASCADE", user.name) };
        let _ = write!(
            sql,
            "CREATE TABLE op_session (token bytea PRIMARY KEY, user_id {id} NOT NULL{to}, expires timestamptz NOT NULL, password bytea);\n\
             CREATE INDEX op_session_user_ix ON op_session (user_id);\n\
             CREATE INDEX op_session_expires_ix ON op_session (expires);\n",
        );
    }
    // Whoever is signed in can stay, and links in mail still work. There can be
    // many sessions, and every signed-in page needs one. So here they only get a
    // mark that says that they are from before, which Postgres does all at once.
    if sessions && signing_in(tables) && !there(SESSIONS, "password") {
        sql.push_str("ALTER TABLE op_session ADD COLUMN password bytea DEFAULT '\\x00';\nALTER TABLE op_session ALTER COLUMN password DROP DEFAULT;\n");
    }
    if ours().any(|t| t.name == "op_token") && there("op_token", "hash") && !there("op_token", "account") {
        for (t, password) in ours().filter_map(|t| Some((t, password(t)?.name))) {
            let email = t.columns.iter().find(|c| c.says == "Email").map_or("email", |c| c.name);
            let _ = writeln!(sql, "UPDATE op_token t SET account = sha256(convert_to(u.\"{password}\" || ' ' || u.\"{email}\", 'UTF8')) FROM \"{}\" u WHERE u.id = t.user_id;", t.name);
        }
    }
    // Compressed, Postgres would have to unpack a file from its start for every
    // piece that someone asks for.
    if files(tables) {
        let packed = "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid = to_regclass('op_file') AND attname = 'data' AND attstorage = 'e')";
        if !tx.query_one(packed, &[]).await.map_err(refused)?.get::<_, bool>(0) {
            sql.push_str("ALTER TABLE op_file ALTER COLUMN data SET STORAGE EXTERNAL;\n");
        }
    }
    tx.batch_execute(&sql).await.map_err(refused)?;

    let filled = |table: &str| found.iter().any(|f| f.table == table && f.kind == "r");
    let old = made(&tx).await.map_err(refused)?;
    // Indexes come first. While one is made, others can still read the table.
    let (rest, indexes): (Vec<_>, Vec<_>) = rules.iter().filter(|r| !old.iter().any(|m| m.is(r))).partition(|r| r.about.is_some());
    let mut sql: String = indexes.iter().filter(|r| !large.iter().any(|t| t == r.table)).map(|r| format!("{};\n", r.sql)).collect();
    for r in rest {
        // From here on it holds for what is saved. The rows that are there follow
        // later.
        let _ = writeln!(sql, "{}{};", r.sql, if filled(r.table) { " NOT VALID" } else { "" });
    }
    if !only_add {
        let of_ours = |m: &&Made| ours().any(|t| t.name == m.table) && !rules.iter().any(|r| r.name == m.name);
        for m in old.iter().filter(of_ours).filter(|m| !m.keeps_files(&old, tables)) {
            let _ = match m.constraint {
                true => writeln!(sql, "ALTER TABLE {} DROP CONSTRAINT {};", exact(&m.table), exact(&m.name)),
                false => writeln!(sql, "DROP INDEX {};", exact(&m.name)),
            };
        }
    }
    tx.batch_execute(&sql).await.map_err(refused)?;
    tx.commit().await.map_err(refused)
}

/// How long a server that starts looks for an empty row. In a table that large, a
/// `migrate` that just ran has looked for it already.
const GLANCE: &str = "SET statement_timeout = '5s'";

/// Compares the real database with the program, so a mismatch stops the server
/// at startup instead of failing on someone's request.
pub async fn verify(client: &Client, tables: &[Table]) -> Result<(), String> {
    let wrong = |e: tokio_postgres::Error| why(&e);
    if let Some(problem) = twice(client, tables, &[]).await.map_err(wrong)? {
        return Err(problem);
    }
    let all = look(client, tables).await.map_err(wrong)?;
    let mut problems = unfit(&all, tables);
    let other = !problems.is_empty();
    for t in tables.iter().filter(|t| !t.theirs) {
        let missing = t.columns.iter().filter(|c| find(&all, t.name, c.name).is_none());
        problems.extend(missing.map(|c| format!("{}.{} is missing", t.name, c.name)));
    }
    let left_out = left_out(client, tables).await.map_err(wrong)?;
    for e in emptiness(&all, tables, &left_out) {
        let (table, column) = (e.table, &e.column);
        match (e.never, e.is) {
            (false, Some(_)) => problems.push(format!("{table}.{column} can be empty in the program, but not in the database")),
            (false, None) => problems.push(format!("the program adds rows to {table} without {column}, but the database requires it")),
            (true, _) => {}
        }
        // Between the two steps of an update, this is how it should be: what the version
        // from before leaves empty is filled in.
        let fills = match filling(&e) {
            Some((name, _)) => client.query_one("SELECT EXISTS (SELECT FROM pg_trigger WHERE tgname = $1)", &[&name]).await.map_err(wrong)?.get(0),
            None => false,
        };
        if !e.never || e.filled || fills {
            continue;
        }
        client.batch_execute(GLANCE).await.map_err(wrong)?;
        let empty = client.query_one(&e.some(), &[]).await;
        client.batch_execute("RESET statement_timeout").await.map_err(wrong)?;
        match empty {
            Err(e) if e.code().is_some_and(|c| c.code() == "57014") => {}
            r => if r.map_err(wrong)?.get(0) {
                problems.push(format!("{table}.{column} is empty in some row, and in the program it never is"));
            },
        }
    }
    if signing_in(tables) {
        let there = find(&all, SESSIONS, "password").is_some();
        // Or `migrate` was interrupted, and nobody would be signed in any more.
        let unfilled = "SELECT EXISTS (SELECT FROM op_session WHERE password = '\\x00')";
        if !there || client.query_one(unfilled, &[]).await.map_err(wrong)?.get(0) {
            problems.push("op_session.password is missing".into());
        }
    }
    let there = made(client).await.map_err(wrong)?;
    for r in rules(tables) {
        if !there.iter().any(|m| m.is(&r) && m.sure) {
            problems.push(format!("{} on {} is missing", r.name, r.table));
        }
    }
    if !problems.is_empty() {
        return Err(mismatch(&problems, other));
    }
    if let Some((t, _)) = left_out.iter().find(|(t, column)| !t.theirs && *column == t.key.name) {
        let (table, sql) = (t.name, t.key.sql);
        let how = match sql {
            "uuid" => format!("ALTER TABLE \"{table}\" ALTER COLUMN \"id\" SET DEFAULT gen_random_uuid()"),
            _ => format!("ALTER TABLE \"{table}\" ALTER COLUMN \"id\" ADD GENERATED BY DEFAULT AS IDENTITY; SELECT setval(pg_get_serial_sequence('\"{table}\"', 'id'), (SELECT coalesce(max(id), 0) + 1 FROM \"{table}\"), false)"),
        };
        return Err(format!("the program adds rows to \"{table}\", but the database does not number them. Let it do that: {how}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn types_of_other_programs() {
        for (found, wanted, ok) in [
            ("character varying", "text", true),
            ("enum[]", "text[]", true),
            ("enum", "text[]", false),
            ("integer", "bigint", true),
            ("integer", "text", false),
            ("numeric", "numeric(38,2)", true),
            ("numeric(10,2)", "numeric(38,2)", true),
            ("numeric(10,4)", "numeric(38,2)", false),
            ("timestamp without time zone", "timestamp with time zone", true),
            ("time without time zone", "timestamp with time zone", false),
            ("bytea", "text", false),
        ] {
            assert_eq!(alike(found, wanted), ok, "{found} for {wanted}");
        }
        let written = |sql: &str, null| written(&Found { table: String::new(), name: String::new(), sql: sql.into(), null, kind: "r".into(), labels: vec![], readable: true, fillable: true, filled: false, note: None, loose: None });
        assert_eq!([written("numeric(10,3)", true), written("citext[]", false), written("bytea", false)], [Some("Decimal<3>?".into()), Some("[Text]".into()), None]);
    }

    /// `migrate` builds an index again when its name changes, so moving a line
    /// must not do that.
    #[test]
    fn names_of_indexes() {
        const USER: Refs = Refs { table: "user", id: "id", theirs: false, cascade: true };
        static COLUMNS: [Column; 2] = [Column { name: "owner", sql: "bigint", refs: Some(USER), ..PLAIN }, Column { name: "at", sql: "bigint", ..PLAIN }];
        let names = |indexes, uniques| {
            let all = rules(&[Table { name: "note", columns: &COLUMNS, indexes, uniques, ..OURS }]);
            all.into_iter().map(|r| r.name).collect::<BTreeSet<_>>()
        };
        let one = names(&["(\"owner\", \"at\" DESC)", "(\"at\")"], &[]);
        assert_eq!(one, names(&["(\"at\")", "(\"owner\", \"at\" DESC)", "(\"at\")", "(\"owner\")"], &[]));
        assert_eq!(one.len(), 4);
        assert_ne!(one, names(&["(\"owner\", \"at\")", "(\"at\")"], &[]));
        assert_eq!(names(&[], &["\"owner\", \"at\"", "\"owner\", \"at\"", "\"at\", \"owner\""]).len(), 4);
        // A database that was made before has these.
        let all: Vec<_> = one.iter().map(String::as_str).collect();
        assert_eq!(all, ["op_fk_2d93d308d89d275b_note_owner", "op_ix_52189d4f1a322f16_note_owner_at", "op_ix_700682b0f1ff93a2_note_owner", "op_ix_cdf74704b825af7a_note_at"]);
    }
}
