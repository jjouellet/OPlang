//! What `oplang tables` says: the tables that another program has in a database, written
//! down as OPlang. It only looks at how they are made, and at none of the rows.
//! Only `oplang run` and its relatives build this in, and nothing that goes online has it.
use crate::db::why;
use crate::schema::Table;
use std::collections::BTreeSet;
use std::fmt::Write;
use tokio_postgres::Client;

/// A table that the database has.
#[derive(Default)]
pub(crate) struct There {
    pub name: String,
    /// Whether it keeps rows itself, unlike a view.
    pub kept: bool,
    pub columns: Vec<Col>,
    /// What says which row it is.
    pub key: Vec<String>,
    pub uniques: Vec<Vec<String>>,
    pub indexes: Vec<Vec<String>>,
    /// A column, and the table and column that it points to.
    pub links: Vec<(String, String, String)>,
}
#[derive(Default, Clone)]
pub(crate) struct Col {
    pub name: String,
    /// What the database calls its type.
    pub sql: String,
    /// The type that a program can give it, if there is one.
    pub says: Option<String>,
    pub null: bool,
    /// The longest text that fits.
    pub max: Option<i64>,
    /// What an enum can be.
    pub labels: Vec<String>,
    /// Which texts are the same there, as `A` and `a` can be. Empty if only those that are.
    pub loose: String,
    pub readable: bool,
}

/// Names that a type cannot have, because OPlang has them. `User` is the people who sign in.
const TAKEN: [&str; 27] = [
    "Int", "Float", "Decimal", "Bool", "Text", "Email", "Time", "Date", "TimeOfDay", "Zone", "Language", "Url", "Html", "Xml", "Reply",
    "Secret", "SecretKey", "Password", "SignedIn", "Id", "Map", "PageInfo", "Upload", "Image", "File", "HttpAnswer", "User",
];
const WORDS: [&str; 24] = [
    "let", "var", "if", "else", "for", "in", "return", "match", "true", "false", "none", "and", "or", "not", "contains", "table", "type",
    "enum", "fn", "route", "where", "index", "unique", "drop",
];
/// Parts of a name that say that nobody should see what is in there.
const SECRETS: [&str; 13] = ["pass", "password", "passwd", "pwd", "passphrase", "secret", "token", "salt", "hash", "otp", "apikey", "credential", "credentials"];

/// The words in a name: `customerNo`, `customer_no` and `Customer-No` have the same.
fn words(name: &str) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut before = ' ';
    for c in name.chars() {
        let new = !c.is_ascii_alphanumeric() || c.is_ascii_uppercase() && (before.is_ascii_lowercase() || before.is_ascii_digit());
        if new && all.last().is_some_and(|w| !w.is_empty()) {
            all.push(String::new());
        }
        if let (true, Some(w)) = (c.is_ascii_alphanumeric(), all.last_mut()) {
            w.push(c.to_ascii_lowercase());
        }
        before = c;
    }
    all.retain(|w| !w.is_empty());
    all
}
/// A name for one of its columns.
fn small(name: &str) -> String {
    let n = words(name).join("_");
    match n.as_str() {
        "" => "unnamed".into(),
        n if n.starts_with(|c: char| c.is_ascii_digit()) => format!("n{n}"),
        n if n == "id" || n.starts_with("op_") || WORDS.contains(&n) => format!("{n}_"),
        _ => n,
    }
}
/// A name for a type, or a choice.
fn large(words: &[String]) -> String {
    let n: String = words.iter().map(|w| w[..1].to_uppercase() + &w[1..]).collect();
    if n.starts_with(|c: char| c.is_ascii_digit()) || n.is_empty() { format!("N{n}") } else { n }
}
/// `invoices` has many of what a program calls an `Invoice`.
fn one_of(word: &str) -> String {
    let same = ["news", "series", "status", "address", "species"].contains(&word) || ["ss", "us", "is"].iter().any(|e| word.ends_with(e));
    match word {
        w if same || w.len() < 4 => w.into(),
        w if w.ends_with("ies") => format!("{}y", &w[..w.len() - 3]),
        w if ["sses", "xes", "ches", "shes"].iter().any(|e| w.ends_with(e)) => w[..w.len() - 2].into(),
        w => w.strip_suffix('s').unwrap_or(w).into(),
    }
}
/// One that nothing else has yet.
fn free(name: String, had: &mut BTreeSet<String>) -> String {
    let name = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name}{n}") }).find(|n| !had.contains(n)).unwrap_or(name);
    had.insert(name.clone());
    name
}
/// Whether a program can say it. The rest would end the text that it is in, or begin code.
fn sayable(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.chars().any(|c| c.is_control() || crate::parse::unseen(c) || "\"'\\${}".contains(c))
}
/// Something that someone else has chosen, for a line that nothing reads.
fn quoted(name: &str) -> String {
    let short: String = name.chars().take(80).map(|c| if c.is_control() || crate::parse::unseen(c) { '?' } else { c }).collect();
    format!("`{short}`")
}
fn secret(name: &str) -> bool {
    let all = words(name);
    all.iter().any(|w| SECRETS.contains(&w.as_str()) || ["password", "passwd", "secret", "token"].iter().any(|s| w.contains(s))) || all.windows(2).any(|w| w[1] == "key" && ["api", "private", "access", "auth", "encryption", "signing"].contains(&w[0].as_str()))
}

/// Writes them down. `place` is what the program calls their database, unless that is its own.
pub(crate) fn write(all: &[There], place: Option<&str>) -> String {
    let mut had: BTreeSet<String> = TAKEN.iter().map(|t| t.to_string()).collect();
    let names: Vec<String> = all.iter().map(|t| {
        let mut words = words(t.name.rsplit('.').next().unwrap_or(&t.name));
        if let Some(last) = words.last_mut() {
            *last = one_of(last);
        }
        let name = large(&words);
        // `Op` and `Pg` are for the runtime and for Postgres.
        let name = if name.starts_with("Op") || name.starts_with("Pg") { format!("The{name}") } else { name };
        free(if had.contains(&name) { format!("{name}Row") } else { name }, &mut had)
    }).collect();
    // A program can only point to a row by one whole number, uuid or text.
    let keys: Vec<Option<(&Col, &str)>> = all.iter().map(|t| {
        let [key] = t.key.as_slice() else { return None };
        let c = t.columns.iter().find(|c| c.name == *key && c.readable && c.labels.is_empty() && sayable(&c.name))?;
        let kind = match (c.says.as_deref()?, c.sql.as_str()) {
            ("Int", _) => "Int",
            (_, "uuid" | "char(36)") => "Uuid",
            // In Postgres, one row would have many ids then. In the other ones, the program looks at that.
            ("Text", _) if c.loose.is_empty() || place.is_some() => "Text",
            _ => return None,
        };
        (t.kept && !c.null).then_some((c, kind))
    }).collect();
    let mut out = String::new();
    for ((t, name), key) in all.iter().zip(&names).zip(&keys) {
        if !t.name.split('.').all(sayable) {
            _ = writeln!(out, "// Left out, because a program cannot say its name: {}\n", quoted(&t.name));
            continue;
        }
        if t.columns.is_empty() {
            _ = writeln!(out, "// Left out, because there is no column in it: {}\n", quoted(&t.name));
            continue;
        }
        let mut enums = String::new();
        let mut fields: BTreeSet<String> = BTreeSet::new();
        // What the database calls a column, and what it is called here.
        let mut called: Vec<(&str, String, bool)> = vec![];
        let long = |c: &Col| c.max.map_or(String::new(), |n| format!(" max {}", n.max(1)));
        let (mut lines, mut left) = (vec![], vec![]);
        lines.push(match key {
            Some((c, kind)) => format!("id: {kind}{}{}", if *kind == "Text" { long(c) } else { String::new() }, if c.name == "id" { String::new() } else { format!(" as \"{}\"", c.name) }),
            None => "id: none".into(),
        });
        // An index can go by the id as well, like `index .name, .id`.
        called.extend(key.iter().map(|k| (k.0.name.as_str(), "id".to_owned(), false)));
        for c in &t.columns {
            if key.is_some_and(|k| k.0.name == c.name) {
                continue;
            }
            let mut leave = |why: &str| left.push(format!("// Left out: {}, {why}", quoted(&c.name)));
            let Some(says) = &c.says else {
                leave(&match c.sql.as_str() {
                    s if s.starts_with("json") => format!("which is {s}. To use it, write a `type` for what is in there"),
                    s => format!("because a program cannot use {}", quoted(s)),
                });
                continue;
            };
            let why = match () {
                () if !sayable(&c.name) => "because a program cannot say its name",
                () if !c.readable => "because this user of the database may not read it",
                () if secret(&c.name) => "which sounds like a secret",
                () if c.null && says.starts_with('[') => "because a list in a table is never `none`, and this can be",
                () => "",
            };
            if !why.is_empty() {
                leave(why);
                continue;
            }
            let to = t.links.iter().find(|l| l.0 == c.name).and_then(|l| {
                let at = all.iter().position(|o| o.name == l.1)?;
                let (id, _) = keys[at]?;
                (id.name == l.2 && id.says == c.says && id.loose == c.loose).then(|| names[at].as_str())
            });
            let mut field = small(&c.name);
            if let (Some(_), Some(short)) = (to, field.strip_suffix("_id")) {
                if !short.is_empty() && !WORDS.contains(&short) && !fields.contains(short) {
                    field = short.into();
                }
            }
            let field = free(field, &mut fields);
            let unique = !says.starts_with('[') && t.uniques.iter().any(|u| *u == [c.name.as_str()]);
            let ty = match to {
                Some(to) => format!("Id<{to}>"),
                None if says == "Text" && !c.labels.is_empty() && c.labels.iter().all(|l| sayable(&l.replace('\'', ""))) => {
                    let of = free(format!("{name}{}", large(&words(&c.name))), &mut had);
                    let mut choices = BTreeSet::new();
                    let each: Vec<String> = c.labels.iter().map(|l| {
                        let n = free(large(&words(&l.replace('\'', ""))), &mut choices);
                        if n == *l { n } else { format!("{n} as \"{l}\"") }
                    }).collect();
                    _ = writeln!(enums, "enum {of} {{ {} }}", each.join(", "));
                    of
                }
                None => says.clone(),
            };
            let long = if ty == "Text" { long(c) } else { String::new() };
            lines.push(format!("{field}: {ty}{}{long}{}{}", if c.null { "?" } else { "" }, if unique { " unique" } else { "" }, if field == c.name { String::new() } else { format!(" as \"{}\"", c.name) }));
            called.push((&c.name, field, says.starts_with('[')));
        }
        // Those of which all columns are here. A list has no order.
        let of = |on: &[String]| on.iter().map(|c| called.iter().find(|n| n.0 == c && !n.2).map(|n| format!(".{}", n.1))).collect::<Option<Vec<_>>>().map(|c| c.join(", "));
        let mut said = BTreeSet::new();
        let with_id = |on: &&Vec<String>| key.is_some_and(|k| on.contains(&k.0.name));
        for on in t.uniques.iter().chain(key.is_none().then_some(&t.key)).filter(|u| u.len() > 1 && !with_id(u)) {
            lines.extend(of(on).filter(|o| said.insert(o.clone())).map(|o| format!("unique {o}")));
        }
        // With the id in it, something unique says no more than an index.
        let covers = |i: &Vec<String>| t.uniques.iter().filter(|u| !with_id(u)).chain([&t.key]).any(|u| u.starts_with(i));
        for on in t.indexes.iter().chain(t.uniques.iter().filter(with_id)).filter(|i| !i.is_empty() && !covers(i)) {
            lines.extend(of(on).filter(|o| said.insert(o.clone())).map(|o| format!("index {o}")));
        }
        out.push_str(&enums);
        let inside = place.map_or(String::new(), |p| format!(" in {p}"));
        if words(&t.name).last().is_some_and(|w| w == "users" || w == "user") {
            out.push_str("// If these are the people who can sign in, this table has to be called `User`: see \"Accounts of another program\" in the guide.\n");
        }
        _ = writeln!(out, "table {name} existing \"{}\"{inside} {{", t.name);
        lines.iter().chain(&left).for_each(|l| _ = writeln!(out, "  {l}"));
        out.push_str("}\n\n");
    }
    out
}

/// What is in Postgres, except for what this program has already, what belongs to
/// Postgres or an extension, and the parts of a table that is divided.
const TABLES: &str = "SELECT t.oid, CASE WHEN n.nspname = current_schema() THEN t.relname::text ELSE n.nspname || '.' || t.relname END, t.relkind IN ('r', 'p') \
     FROM pg_class t JOIN pg_namespace n ON n.oid = t.relnamespace \
     WHERE t.relkind IN ('r', 'p', 'v', 'f', 'm') AND NOT t.relispartition AND n.nspname <> 'information_schema' AND n.nspname NOT LIKE 'pg\\_%' \
     AND NOT EXISTS (SELECT FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = t.oid AND d.deptype = 'e') \
     AND NOT (n.nspname = current_schema() AND t.relname LIKE 'op\\_%') AND has_schema_privilege(n.oid, 'USAGE') \
     AND NOT t.oid = ANY(ARRAY(SELECT to_regclass(u) FROM unnest($1::text[]) u WHERE to_regclass(u) IS NOT NULL)) ORDER BY 2 LIMIT 2000";
const COLUMNS: &str = "SELECT a.attrelid, a.attname::text, a.attnotnull OR y.typtype = 'd' AND y.typnotnull, \
     CASE WHEN b.typtype = 'e' THEN 'enum' WHEN m.typtype = 'e' THEN 'enum[]' WHEN b.typname = 'citext' THEN 'citext' WHEN m.typname = 'citext' THEN 'citext[]' \
     ELSE format_type(b.oid, CASE WHEN b.oid IN ('numeric'::regtype, 'numeric[]'::regtype) THEN z.mod END) END, \
     CASE WHEN b.oid IN ('varchar'::regtype, 'bpchar'::regtype) AND z.mod > 4 THEN (z.mod - 4)::bigint END, \
     ARRAY(SELECT e.enumlabel::text FROM pg_enum e WHERE e.enumtypid = b.oid ORDER BY e.enumsortorder), \
     CASE WHEN b.typname = 'citext' THEN 'citext' WHEN NOT l.collisdeterministic THEN l.collname::text ELSE '' END, has_column_privilege(a.attrelid, a.attnum, 'SELECT') \
     FROM pg_attribute a JOIN pg_type y ON y.oid = a.atttypid JOIN pg_type b ON b.oid = CASE y.typtype WHEN 'd' THEN y.typbasetype ELSE y.oid END \
     LEFT JOIN pg_type m ON m.oid = b.typelem AND b.typcategory = 'A' LEFT JOIN pg_collation l ON l.oid = a.attcollation \
     CROSS JOIN LATERAL (SELECT CASE y.typtype WHEN 'd' THEN y.typtypmod ELSE a.atttypmod END AS mod) z \
     WHERE a.attrelid = ANY($1) AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attrelid, a.attnum";
/// Each index that goes by plain columns and has all rows in it.
const INDEXES: &str = "SELECT x.indrelid, x.indisprimary, x.indisunique, ARRAY(SELECT a.attname::text FROM generate_series(1, x.indnkeyatts) k \
     JOIN pg_attribute a ON a.attrelid = x.indrelid AND a.attnum = x.indkey[k - 1] ORDER BY k) \
     FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid JOIN pg_am m ON m.oid = i.relam \
     WHERE x.indrelid = ANY($1) AND x.indisvalid AND x.indpred IS NULL AND x.indexprs IS NULL AND x.indimmediate AND m.amname = 'btree' ORDER BY i.relname";
const LINKS: &str = "SELECT c.conrelid, a.attname::text, c.confrelid, b.attname::text FROM pg_constraint c JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1] \
     JOIN pg_attribute b ON b.attrelid = c.confrelid AND b.attnum = c.confkey[1] WHERE c.contype = 'f' AND cardinality(c.conkey) = 1 AND c.conrelid = ANY($1) ORDER BY c.oid";

/// The tables that are next to those of this program.
pub(crate) async fn postgres(client: &Client, ours: &[Table]) -> Result<Vec<There>, String> {
    let wrong = |e: tokio_postgres::Error| why(&e);
    let mine: Vec<String> = ours.iter().map(|t| crate::schema::sql_name(t.name)).collect();
    let rows = client.query(TABLES, &[&mine]).await.map_err(wrong)?;
    let oids: Vec<u32> = rows.iter().map(|r| r.get(0)).collect();
    let mut all: Vec<There> = rows.iter().map(|r| There { name: r.get(1), kept: r.get(2), ..There::default() }).collect();
    let at = |oid: u32| oids.iter().position(|o| *o == oid);
    for r in client.query(COLUMNS, &[&oids]).await.map_err(wrong)? {
        let (sql, null): (String, bool) = (r.get(3), !r.get::<_, bool>(2));
        let c = Col { name: r.get(1), says: crate::schema::type_of(&sql), sql, null, max: r.get(4), labels: r.get(5), loose: r.get(6), readable: r.get(7) };
        if let Some(i) = at(r.get(0)) {
            // Nothing says that the columns of a view are never empty.
            all[i].columns.push(c);
        }
    }
    for r in client.query(INDEXES, &[&oids]).await.map_err(wrong)? {
        let Some(t) = at(r.get(0)).map(|i| &mut all[i]) else { continue };
        let on: Vec<String> = r.get(3);
        match (r.get(1), r.get(2)) {
            (true, _) => t.key = on,
            (_, true) => t.uniques.push(on),
            _ => t.indexes.push(on),
        }
    }
    for r in client.query(LINKS, &[&oids]).await.map_err(wrong)? {
        if let (Some(from), Some(to)) = (at(r.get(0)), at(r.get(2))) {
            let to = all[to].name.clone();
            all[from].links.push((r.get(1), to, r.get(3)));
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (theirs, ours) in [("customer_no", "customer_no"), ("customerNo", "customer_no"), ("Created At", "created_at"), ("type", "type_"), ("ID", "id_"), ("2fa", "n2fa"), ("größe", "gr_e"), ("名", "unnamed"), ("op_x", "op_x_"), ("HTMLText", "htmltext")] {
            assert_eq!(small(theirs), ours);
        }
        for (many, one) in [("customers", "customer"), ("categories", "category"), ("boxes", "box"), ("status", "status"), ("address", "address"), ("addresses", "address"), ("news", "news"), ("bus", "bus"), ("people", "people"), ("invoices", "invoice")] {
            assert_eq!(one_of(many), one);
        }
        for s in ["password", "user_pass", "passwordHash", "api_key", "resetToken", "client_secret", "SALT"] {
            assert!(secret(s), "{s}");
        }
        for s in ["passport", "compass", "key", "monkey", "author"] {
            assert!(!secret(s), "{s}");
        }
    }
    #[test]
    fn what_someone_else_wrote_stays_a_name() {
        let col = |name: &str, says: &str| Col { name: name.into(), sql: "text".into(), says: Some(says.into()), readable: true, ..Col::default() };
        let mut state = col("state", "Text");
        state.labels = ["paid", "it's off"].map(String::from).to_vec();
        let mut mood = col("mood", "Text");
        mood.labels = ["good", "so\"so"].map(String::from).to_vec();
        let mut bad = col("x\"\n} route GET \"/\" access public {", "Text");
        bad.null = true;
        let t = There { name: "users".into(), kept: true, columns: vec![col("id", "Int"), bad, col("{x}", "Text"), state, mood], key: vec!["id".into()], ..There::default() };
        let evil = There { name: "a\"b".into(), kept: true, columns: vec![col("id", "Int")], ..There::default() };
        let said = write(&[t, evil], Some("shop"));
        let lines: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.starts_with("//")).collect();
        // One with a double quote in it stays a text, with all that it can be.
        let want = ["enum UserRowState { Paid as \"paid\", ItsOff as \"it's off\" }", "table UserRow existing \"users\" in shop {", "id: Int", "state: UserRowState", "mood: Text", "}", "", ""];
        assert_eq!(lines, want, "{said}");
    }
    #[test]
    fn an_index_can_go_by_the_id() {
        let col = |name: &str, says: &str| Col { name: name.into(), sql: "text".into(), says: Some(says.into()), readable: true, ..Col::default() };
        let on = |all: &[&[&str]]| all.iter().map(|i| i.iter().map(|c| c.to_string()).collect()).collect::<Vec<Vec<String>>>();
        let t = There { name: "notes".into(), kept: true, columns: vec![col("no", "Int"), col("name", "Text"), col("day", "Date")], key: vec!["no".into()], uniques: on(&[&["day", "no"]]), indexes: on(&[&["name", "no"], &["no", "day"], &["no"], &["day"]]), ..There::default() };
        let said = write(&[t], None);
        let lines: Vec<&str> = said.lines().map(str::trim).filter(|l| l.starts_with("index") || l.starts_with("unique") || l.starts_with("id")).collect();
        // An index by the id alone is there anyway, and what is unique with the id is an index.
        assert_eq!(lines, ["id: Int as \"no\"", "index .name, .id", "index .id, .day", "index .day", "index .day, .id"], "{said}");
    }
}
