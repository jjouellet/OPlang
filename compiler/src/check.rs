//! Checks a program and writes the Rust for it, in one pass. The Rust is only
//! used if there were no problems.

use crate::parse;
use crate::sql;
use crate::syntax::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::rc::Rc;

mod address;
mod asked;
mod drawn;
mod flow;
mod guests;
pub use guests::shown_by;
mod jobs;
mod programs;
mod lines;
mod loads;
mod news;
pub(crate) mod picked;
pub(crate) mod rights;
mod slow;
mod spoken;
pub(crate) mod steps;
pub(crate) use loads::{unmarked, COLUMNS};
pub(crate) use picked::Picks;

pub(crate) const EFFECTS: [&str; 14] =
    ["db.read", "db.write", "auth", "secrets", "clock", "random", "log", "request", "cookies", "http.read", "http.write", "mail", "jobs", "programs"];
/// How long a setting can be: Linux gives a program no longer ones.
const LONGEST_SETTING: f64 = 100_000.0;
/// What a link to a page must not cause.
const CHANGES: [&str; 6] = ["db.write", "auth", "cookies", "http.write", "mail", "jobs"];
const BUILT_IN: [&str; 26] = [
    "Int", "Float", "Decimal", "Bool", "Text", "Email", "Time", "Date", "TimeOfDay", "Zone", "Language", "Url", "Html", "Xml",
    "Reply", "Secret", "SecretKey", "Password", "SignedIn", "Id", "Map", "PageInfo", "Upload", "Image", "File", "HttpAnswer",
];
/// The functions that every program has.
const FUNCTIONS: [&str; 17] = [
    "page", "json", "file", "plain_text", "xml", "redirect", "redirect_outside", "moved", "with_status", "not_found", "forbidden",
    "bad_request", "date", "time_of_day", "zone", "language", "try_later",
];
const NAMESPACES: [&str; 10] = ["url", "time", "log", "password", "auth", "random", "request", "cookie", "mail", "jobs"];

/// A file in the folder `public`, which is part of the program.
#[derive(Clone)]
pub struct Public {
    /// Its address, like `/logo.png`.
    pub path: String,
    pub kind: &'static str,
    /// Changes with the content.
    pub version: String,
    pub size: u64,
}
/// The Rust for a program, and what that needs.
#[derive(Default)]
pub struct Made {
    /// What pages get that is not only for some people.
    pub seen: Vec<Seen>,
    /// See `Program::answers`.
    pub answers: Vec<Option<Result<Vec<String>, String>>>,
    /// See `Program::given`.
    pub given: Vec<Vec<String>>,
    pub rust: String,
    pub patterns: bool,
    /// Whether it signs tokens with a private key.
    pub signs: bool,
    /// Whether it talks to other servers.
    pub outside: bool,
    /// Whether it needs a database.
    pub stores: bool,
    /// How another program keeps the passwords that this one has to check.
    pub kept: Option<Kept>,
    /// Whether some tables are in another database.
    pub away: bool,
    /// Whether it has jobs.
    pub jobs: bool,
    /// Whether its jobs start programs of the server.
    pub programs: bool,
}

#[derive(Clone)]
struct Var {
    ty: Ty,
    code: String,
    var: bool,
    /// Whether a token went into what it stands for.
    token: bool,
    /// The number that it always is.
    number: Option<Number>,
    /// Whether it is a row that this has just added.
    made: bool,
    /// Whether it is an id that comes from a row in the database, or something that
    /// a query filled with such ids.
    known: bool,
    /// For whom this row was loaded, with which code, if it was for someone.
    seen: Option<rights::Seen>,
    /// Whether it only says which rows: `let found = Note for user where ...`.
    rows: bool,
    /// Where it was declared.
    at: usize,
}
/// A number that the program itself has, so that no visitor can change it.
#[derive(Clone, Copy, PartialEq)]
enum Number {
    Whole(i64),
    /// One with a fraction, as a Float has it, and as a Decimal has it: without the
    /// point, and how many decimals. `0.1 + 0.2 - 0.3` is only a zero for a Decimal.
    Part(f64, Option<(i128, u32)>),
}
impl Number {
    fn is_zero(self) -> bool {
        matches!(self, Number::Whole(0)) || matches!(self, Number::Part(n, _) if n == 0.0)
    }
}
/// Routes, by the parts of their paths.
#[derive(Default)]
struct Paths<'p> {
    /// What comes next, where that is written in the program.
    words: HashMap<&'p str, Paths<'p>>,
    /// And where it is a value.
    value: Option<Box<Paths<'p>>>,
    /// The routes that end here.
    ends: Vec<usize>,
}
impl<'p> Paths<'p> {
    fn add(&mut self, segs: &'p [Seg], route: usize) {
        let mut at = self;
        for s in segs {
            at = match s {
                Seg::Lit(word) => at.words.entry(word).or_default(),
                _ => at.value.get_or_insert_default(),
            };
        }
        at.ends.push(route);
    }
    /// Those that an address could lead to, as far as its words say.
    fn along(&self, segs: &[(String, Vec<Ty>)], found: &mut Vec<usize>) {
        let Some(((text, values), rest)) = segs.split_first() else { return found.extend(&self.ends) };
        if let Some(next) = self.words.get(text.as_str()).filter(|_| values.is_empty()) {
            next.along(rest, found);
        }
        if let Some(next) = &self.value {
            next.along(rest, found);
            // A list takes all that is left.
            if !rest.is_empty() {
                found.extend(&next.ends);
            }
        }
    }
}

/// The names in sight with what is known about each, and where the last one of
/// each is. A long function has thousands, and each use of one would look at all
/// of them.
struct Names<'p, T> {
    all: Vec<(&'p str, T)>,
    /// Where each block inside the function begins.
    blocks: Vec<usize>,
    by_name: HashMap<&'p str, Vec<usize>>,
}
impl<T> Default for Names<'_, T> {
    fn default() -> Self {
        Names { all: vec![], blocks: vec![], by_name: HashMap::new() }
    }
}
impl<'p, T> Names<'p, T> {
    fn find(&self, name: &str) -> Option<&T> {
        self.by_name.get(name)?.last().map(|at| &self.all[*at].1)
    }
    fn find_mut(&mut self, name: &str) -> Option<&mut T> {
        let at = *self.by_name.get(name)?.last()?;
        Some(&mut self.all[at].1)
    }
    fn add(&mut self, name: &'p str, v: T) {
        self.by_name.entry(name).or_default().push(self.all.len());
        self.all.push((name, v));
    }
    /// The one that was added last.
    fn newest(&mut self) -> &mut T {
        &mut self.all.last_mut().unwrap().1
    }
    fn enter(&mut self) {
        self.blocks.push(self.all.len());
    }
    fn leave(&mut self) {
        for (name, _) in self.all.drain(self.blocks.pop().unwrap_or(0)..) {
            self.by_name.get_mut(name).and_then(Vec::pop);
        }
    }
}
#[derive(Clone, PartialEq)]
enum Ret {
    Route,
    Func { ty: Ty, awaits: bool },
    Job,
    Test,
}

pub(crate) struct Gen<'p> {
    pub p: &'p Program,
    /// Things by name, columns also by that of their table, and routes by their
    /// method and path. A large program has thousands, and each use of one
    /// would look at all of them.
    by_table: HashMap<&'p str, &'p Table>,
    by_column: HashMap<(&'p str, &'p str), &'p Column>,
    by_func: HashMap<&'p str, &'p Func>,
    /// All functions, each after those that it calls.
    ordered: Vec<&'p Func>,
    by_setting: HashMap<&'p str, usize>,
    by_service: HashMap<&'p str, usize>,
    by_program: HashMap<&'p str, usize>,
    by_path: HashMap<&'p str, Paths<'p>>,
    pub src: &'p str,
    files: &'p [Public],
    pub diags: Vec<Diag>,
    queries: Vec<loads::Asked<'p>>,
    /// Which number each of them has.
    numbers: HashMap<(String, Option<loads::Place>, Option<usize>), usize>,
    /// Where the Rust belongs that is being made, and what each place uses.
    here: Option<loads::Place>,
    bodies: BTreeMap<loads::Place, loads::Body>,
    /// Records that go out as JSON, and those that are compared.
    sent: HashSet<String>,
    compared: HashSet<String>,
    /// Patterns in text, and whether each has to fit the whole text.
    patterns: Vec<(String, bool, u64)>,
    /// Types that a query fills from the database, and those of them that get
    /// something from a table of another program.
    pub grouped: HashSet<String>,
    pub strange: HashSet<String>,
    /// Those that one fills from another database.
    pub far: HashSet<String>,
    /// Types that are read from JSON, and whether that is for a column.
    readable: BTreeSet<(String, From)>,
    /// Types that a route takes, and as what.
    taken: BTreeSet<(String, String, bool)>,
    /// Other sites that a form can end up at.
    leaves: BTreeSet<String>,
    /// Other sites that a page shows in a frame.
    frames: BTreeSet<String>,
    /// Whether an address is written in full.
    full: bool,
    /// Whether elements are XML here.
    xml: bool,
    /// Whether this is in an `<svg>`, and belongs there. What is in something that does
    /// not is no mistake of its own.
    drawn: Option<bool>,
    /// The lists that inputs suggest something from, and those that there are.
    lists: (Vec<(&'p str, Span)>, Vec<spoken::Id<'p>>),
    /// The ids of what buttons copy, and all ids.
    copies: (Vec<(spoken::Id<'p>, Span)>, Vec<spoken::Id<'p>>),
    /// The values in pages that are markup themselves.
    markup: HashSet<Span>,
    /// Where the statement or the part of a page begins that is being made.
    from: usize,
    /// The route that the last `action` leads to.
    action: Option<&'p Route>,
    /// Whether a part of a page changes by itself.
    live: bool,
    /// Whether the server could keep the answer of any route, and for each what is known
    /// about that in the end.
    keeps: bool,
    kept: Vec<Option<Result<Vec<String>, String>>>,
    /// Whether it sends mail.
    mails: bool,
    /// The functions and jobs that do, or that lead to one that does.
    mailing: HashSet<&'p str>,
    /// The same for those that start or stop a program of the server.
    running: HashSet<&'p str>,
    /// The programs that some job starts again, by their place.
    goes_on: HashSet<usize>,
    /// Who may send any number of them. Made when the first route asks.
    picks: Option<Picks<'p>>,
    /// What the program does with columns that have a choice in them. Made when the
    /// first query asks.
    moved: Option<steps::Moves<'p>>,
    /// Enums that should say which choice may follow which, and do not. And columns
    /// that should say whether that counts for them.
    unsaid: HashSet<(&'p str, &'p str)>,
    /// The last place that reads what a service has answered.
    answered: Option<Span>,
    /// Whether it makes tokens that work once.
    pub tokens: bool,
    /// What those are for: the text, its place, and whether it is where one is made.
    purposes: Vec<(String, Span, bool)>,
    /// Whether nothing is done with the result of the query that comes next.
    pub unused: bool,
    /// While checking what goes into a mail or to another service.
    sending: Option<Sending>,
    /// The columns of an account that a service sends tokens to, like `phone`, and what each
    /// of those is for.
    receivers: Vec<(&'p [Part], &'p str)>,
    /// Which of those messages have a token in them that only goes to whom it is for.
    texted: HashSet<Span>,
    names: Names<'p, Var>,
    /// What the queries look for.
    needs: Vec<slow::Need<'p>>,
    /// Who may do what with the rows of each table.
    rights: HashMap<&'p str, Rc<rights::Rights<'p>>>,
    /// And for how many people that is.
    reach: HashMap<&'p str, rights::Reach<'p>>,
    /// What SQL calls the columns, where that is not just their names.
    pub place: Option<rights::At>,
    /// The Rust for an account, while checking what one has to be like.
    account: Option<String>,
    /// Whether the route or function that is being checked may change something. Then
    /// what someone was allowed to do a moment ago can be over.
    writes: bool,
    /// The names of the loops that the database runs here, with their SQL.
    pub turns: Vec<(&'p str, Ty, String)>,
    /// Where the conditions of rows with a name are, in what is being checked.
    copied: Vec<Span>,
    /// Effects used by the function being checked, and where first. Also the
    /// functions that it calls.
    used: BTreeMap<&'static str, Span>,
    /// What a query would need that is not there yet, because of a mistake with the
    /// rows that it is about. Whoever declares that means to repair it.
    meant: BTreeSet<&'static str>,
    called: BTreeSet<&'p str>,
    /// The same for functions that need more than they say, and for those that say
    /// more than they seem to need.
    lacks: HashMap<&'p str, Vec<&'static str>>,
    calls: HashMap<&'p str, BTreeSet<&'p str>>,
    spare: Vec<Spare<'p>>,
    loops: usize,
    count: usize,
    ret: Ret,
    /// Whether this is a line of a test that can add rows.
    adds: bool,
}

/// A function or a route that declares more than it seems to need.
struct Spare<'p> {
    what: String,
    uses: &'p Uses,
    used: BTreeSet<&'static str>,
    called: BTreeSet<&'p str>,
}

type Typed = (Ty, String);
/// Columns, each as its table and its own name.
type Cols<'p> = HashSet<(&'p str, &'p str)>;
/// Only there a token can be written.
#[derive(Default)]
struct Sending {
    token: bool,
    /// Something else in the same place that could keep it, or use it.
    keeps: Option<Span>,
}

pub(crate) fn list(t: Ty) -> Ty {
    Ty::List(Box::new(t))
}
pub(crate) fn opt(t: Ty) -> Ty {
    Ty::Opt(Box::new(t))
}

pub fn show(t: &Ty) -> String {
    match t {
        Ty::Id(n) => format!("Id<{n}>"),
        Ty::Row(n) | Ty::Enum(n) => n.clone(),
        Ty::Decimal(n) => format!("Decimal<{n}>"),
        Ty::List(t) if **t == Ty::Never => "an empty list".into(),
        Ty::List(t) => format!("[{}]", show(t)),
        Ty::Map(k, _) if **k == Ty::Never => "an empty lookup table".into(),
        Ty::Map(k, v) => format!("Map<{}, {}>", show(k), show(v)),
        Ty::Opt(t) if **t == Ty::Never => "none".into(),
        Ty::Opt(t) => format!("{}?", show(t)),
        Ty::Input(_) => "the request input".into(),
        Ty::Token => "a token".into(),
        Ty::Unit => "nothing".into(),
        t => format!("{t:?}"),
    }
}

pub(crate) fn rust(t: &Ty) -> String {
    match t {
        Ty::Int => "i64".into(),
        // What that is, `keys` says for each table.
        Ty::Id(n) => format!("K_{n}<'a>"),
        Ty::Float => "f64".into(),
        Ty::Decimal(n) => format!("Decimal<{n}>"),
        Ty::Bool => "bool".into(),
        Ty::Text | Ty::Email | Ty::Token => "&'a str".into(),
        Ty::Time | Ty::Date | Ty::TimeOfDay | Ty::Zone | Ty::Language => format!("{t:?}"),
        Ty::Url | Ty::Html | Ty::Xml | Ty::Reply | Ty::Secret | Ty::SecretKey | Ty::PrivateKey | Ty::Password | Ty::Upload | Ty::HttpAnswer | Ty::Ended => format!("{t:?}<'a>"),
        Ty::Image => "Upload<'a>".into(),
        Ty::File => "FileId".into(),
        Ty::Row(n) => format!("T_{n}<'a>"),
        Ty::SignedIn => "T_User<'a>".into(),
        Ty::Enum(n) => format!("E_{n}"),
        Ty::Input(i) => format!("In{i}<'a>"),
        Ty::List(t) => format!("&'a [{}]", rust(t)),
        Ty::Map(k, v) => format!("Map<'a, {}, {}>", rust(k), rust(v)),
        Ty::Opt(t) => format!("Option<{}>", rust(t)),
        Ty::Unit | Ty::Never | Ty::Err => "()".into(),
    }
}

/// The type without its `?`.
pub(crate) fn bare(t: &Ty) -> &Ty {
    if let Ty::Opt(t) = t { t } else { t }
}
/// The columns of a table that point to a person, for a message.
pub(crate) fn people(t: &Table) -> String {
    let all: Vec<_> = t.cols.iter().filter(|c| matches!(bare(&c.ty), Ty::Id(of) if of == "User")).map(|c| format!("`{}`", c.name)).collect();
    all.join(" and ")
}
/// What nobody may see.
pub(crate) fn hidden(t: &Ty) -> bool {
    matches!(t, Ty::Secret | Ty::SecretKey | Ty::PrivateKey | Ty::Password | Ty::Token)
}
/// Whether a setting or a header with a name that ends like this is a secret.
fn like_a_key(last: &str) -> bool {
    ["key", "keys", "apikey", "secret", "secrets", "token", "password", "passphrase", "pass", "passwd", "pwd", "credential", "credentials"].contains(&last)
}
/// Whether the name of a setting says that everyone may know it.
fn is_open(name: &str) -> bool {
    let words: Vec<&str> = name.split('_').collect();
    // A site key is what a page shows to a service that keeps robots out.
    words.ends_with(&["site", "key"]) || words.iter().any(|w| ["public", "publishable"].contains(w))
}
fn holds_key(t: &Ty) -> bool {
    match t {
        Ty::Opt(t) | Ty::List(t) | Ty::Map(_, t) => holds_key(t),
        t => matches!(t, Ty::SecretKey | Ty::PrivateKey),
    }
}
/// Types that a column or a form field can hold in one piece.
pub fn plain(t: &Ty) -> bool {
    use Ty::*;
    matches!(t, Int | Float | Decimal(_) | Bool | Text | Email | Date | TimeOfDay | Zone | Language | Id(_) | Enum(_) | Err)
}
/// Whether part of the type is still open, as in `none` or `[]`.
fn unclear(t: &Ty) -> bool {
    match t {
        Ty::Never => true,
        Ty::Opt(t) | Ty::List(t) => unclear(t),
        Ty::Map(k, v) => unclear(k) || unclear(v),
        _ => false,
    }
}
/// How many decimals a number written in code has, if `e` is one.
pub(crate) fn written(e: &Expr) -> Option<u32> {
    match &e.k {
        E::Int(_) => Some(0),
        E::Float(n) => Some(n.split_once('.').map_or(0, |p| p.1.len() as u32)),
        E::Neg(e) => written(e),
        _ => None,
    }
}
/// Whether `e` divides, so that it is `none` when there is nothing to divide by.
fn divides(e: &Expr) -> bool {
    match &e.k {
        E::Bin(Op::Div | Op::Rem, ..) => true,
        E::Call(f, _) => matches!(&f.k, E::Field(_, m, _) if m == "divide"),
        _ => false,
    }
}
/// Whether `e` is the row that an insert gives.
fn adds(e: &Expr) -> bool {
    match &e.k {
        E::Db(op, _) => op == "insert",
        E::Try(e) => adds(e),
        _ => false,
    }
}
/// What to do first with a value that may be `none`.
pub(crate) fn maybe(e: &Expr) -> String {
    match divides(e) {
        true => "Dividing by 0 gives `none`. Say what to use then, like `a / b ?? 0`, or use `if let` or `?`.".into(),
        false => "It may be `none`. Use `if let`, `?` or `?? default` first.".into(),
    }
}
/// Whether `e` only calculates with numbers written in code.
fn constant(e: &Expr) -> bool {
    match &e.k {
        E::Neg(x) => constant(x),
        E::Bin(Op::Add | Op::Sub | Op::Mul, a, b) => constant(a) && constant(b),
        _ => written(e).is_some(),
    }
}
/// Whether every `a` is also a `b`: an Email is a Text, and a list of them is a
/// list of Text. Rust has the same type for both.
pub(crate) fn also(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Email, Ty::Text) | (Ty::Image, Ty::Upload) => true,
        (Ty::SignedIn, Ty::Row(n)) => n == "User",
        (Ty::List(a), Ty::List(b)) | (Ty::Opt(a), Ty::Opt(b)) => also(a, b),
        (Ty::Map(k, v), Ty::Map(l, w)) => also(k, l) && also(v, w),
        _ => a == b,
    }
}
/// The type for two values that stand in the same place. They may differ in how
/// many decimals they have, in being optional, and in what is not clear yet.
/// `fit` refuses any other difference, and a token where nothing goes out.
pub(crate) fn common(a: &Ty, b: &Ty) -> Ty {
    let t = match (bare(a), bare(b)) {
        (Ty::Err, _) | (_, Ty::Err) => return Ty::Err,
        (Ty::Decimal(n), Ty::Decimal(m)) => Ty::Decimal(*n.max(m)),
        (Ty::Token, Ty::Text | Ty::Email) | (Ty::Text | Ty::Email, Ty::Token) => Ty::Text,
        (t, u) if also(t, u) || unclear(t) && *u != Ty::Never => u.clone(),
        (t, _) => t.clone(),
    };
    if [a, b].iter().any(|t| matches!(t, Ty::Opt(_))) { opt(t) } else { t }
}
/// What to say about a token in any other place.
const ONLY_SENT: &str = "Whoever has it gets into that account. It can only be written inside `mail.send(...)`, like `<a href=\"/reset?token={token}\">`, or in a message of a `service` that says which field has the receiver: `service sms settings.sms_url { ... } sends to \"to\"`. Of any other call, nothing shows to whom it passes that on.";
/// How queries get to the people who can sign in, in a table that they call `u`.
struct People {
    table: String,
    /// Their ids, and the type of those.
    id: String,
    key: &'static str,
    /// The password that someone has now, and the address.
    password: String,
    email: String,
    /// What else a token was sent to, like a phone number.
    others: String,
    /// What each address is compared with.
    typed: &'static str,
}
impl People {
    /// What a session and a token belong to, as Postgres works it out.
    fn now(&self) -> String {
        format!("sha256(convert_to({}, 'UTF8'))", self.password)
    }
    fn account(&self) -> String {
        format!("sha256(convert_to({} || ' ' || {}{}, 'UTF8'))", self.password, self.email, self.others)
    }
}
/// Removes expired sessions, and the oldest of this account beyond 100. Those
/// that end soon are counted apart from those that are kept for a month, because
/// next to these they would always be the first to go. A new one of the first
/// kind has 16 hours, see `SESSION_HOURS`.
const OLD_SESSIONS: &str = "old AS (DELETE FROM op_session WHERE token IN (SELECT token FROM op_session WHERE expires < now() LIMIT 100 FOR UPDATE SKIP LOCKED)), \
     many AS (DELETE FROM op_session WHERE token IN (SELECT token FROM op_session WHERE user_id = $2 \
     AND (expires > now() + interval '17 hours') = ($3::timestamptz > now() + interval '17 hours') ORDER BY expires DESC OFFSET 99 FOR UPDATE SKIP LOCKED))";
/// Most letters in one row of an index. Postgres stops at 2,704 bytes.
const MOST_INDEXED: u64 = 2600;
/// Stands for the password of an account that has none. The runtime has it too.
pub(crate) const NO_PASSWORD: char = '!';
/// Fewest characters in a key.
const SHORTEST_KEY: i64 = 16;
/// Most characters in a key, or in what a visitor types as a secret, when the
/// program does not say. The same for both, so that they can be equal.
const LONGEST_SECRET: &str = "200";
/// The same for a key that a service gives. Some are signed, and have a lot in them.
const LONGEST_GIVEN: &str = "8000";
/// Most decimals a Decimal can end up with after multiplying.
const MOST_PLACES: u32 = 2 * MAX_PLACES;
/// What arithmetic on two numbers gives. A Decimal keeps every digit, and an
/// Int is exact too, so it can be a factor.
pub(crate) fn result(op: Op, a: &Ty, b: &Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Int, Ty::Int) | (Ty::Float, Ty::Float) => Some(a.clone()),
        (Ty::Decimal(n), Ty::Decimal(m)) if matches!(op, Op::Add | Op::Sub) => Some(Ty::Decimal(*n.max(m))),
        (Ty::Decimal(n), Ty::Decimal(m)) if op == Op::Mul && n + m <= MOST_PLACES => Some(Ty::Decimal(n + m)),
        (Ty::Decimal(n), Ty::Int) | (Ty::Int, Ty::Decimal(n)) if op == Op::Mul => Some(Ty::Decimal(*n)),
        _ => None,
    }
}

/// A value that the compiler reads itself, as Rust and as SQL.
pub(crate) struct Fixed {
    pub ty: Ty,
    pub rust: String,
    pub sql: String,
}
/// Reads `date("2026-01-31")`, `time_of_day("14:30")`, `zone("Europe/Paris")` or
/// `language("nl")`. Fails with the name, if it is one we do not have.
pub(crate) fn fixed<'e>(what: &str, args: &'e [Expr]) -> Result<Fixed, Option<(&'e str, Span)>> {
    let [Expr { k: E::Str(parts), s }] = args else { return Err(None) };
    let [Part::Lit(text)] = &parts[..] else { return Err(None) };
    let (ty, rust) = match what {
        "date" => (Ty::Date, format!("Date({})", parse::date(text).ok_or(None)?)),
        "time_of_day" => (Ty::TimeOfDay, format!("TimeOfDay::seconds({})", parse::time_of_day(text).ok_or(None)?)),
        "language" => match parse::languages().position(|l| l == text) {
            Some(n) => (Ty::Language, format!("Language({n})")),
            None => return Err(Some((text, *s))),
        },
        _ if parse::zones().any(|z| z == (text, text)) => (Ty::Zone, format!("const {{ Zone::known({text:?}) }}")),
        _ => return Err(Some((text, *s))),
    };
    Ok(Fixed { ty, rust, sql: format!("'{}'", text.trim()) })
}

/// The functions in the order in which a walk through all calls is done with
/// them: each one after those that it calls.
fn callees_first(calls: &[Vec<usize>]) -> Vec<usize> {
    let (mut seen, mut done) = (vec![false; calls.len()], vec![]);
    for start in 0..calls.len() {
        if std::mem::replace(&mut seen[start], true) {
            continue;
        }
        let mut way = vec![(start, 0)];
        while let Some((f, next)) = way.last_mut() {
            if let Some(&g) = calls[*f].get(*next) {
                *next += 1;
                if !std::mem::replace(&mut seen[g], true) {
                    way.push((g, 0));
                }
            } else {
                done.push(*f);
                way.pop();
            }
        }
    }
    done
}
/// The functions that end up calling themselves, given which ones each of them
/// calls, and their order. Takes no longer than reading all the calls twice.
fn circles(calls: &[Vec<usize>], order: &[usize]) -> Vec<usize> {
    // Going back from the last of them, from a function to who calls it, only
    // leads to those that it also reaches itself.
    let mut callers = vec![vec![]; calls.len()];
    calls.iter().enumerate().for_each(|(f, all)| all.iter().for_each(|g| callers[*g].push(f)));
    let (mut seen, mut out) = (vec![false; calls.len()], vec![]);
    for start in order.iter().rev().copied() {
        if std::mem::replace(&mut seen[start], true) {
            continue;
        }
        let (mut group, mut n) = (vec![start], 0);
        while n < group.len() {
            for f in &callers[group[n]] {
                if !std::mem::replace(&mut seen[*f], true) {
                    group.push(*f);
                }
            }
            n += 1;
        }
        if group.len() > 1 || calls[start].contains(&start) {
            out.extend(group);
        }
    }
    out
}

/// `LINK_KEY` and `linkKey` to `link_key`, the way settings are written.
fn small_name(n: &str) -> String {
    let b = n.as_bytes();
    let large = |i: usize| b.get(i).is_some_and(u8::is_ascii_uppercase);
    let small = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let mut out = String::new();
    for (i, c) in n.char_indices() {
        // In `myAPIKey` a word begins at the `A` and at the `K`.
        if i > 0 && large(i) && (small(i - 1) || large(i - 1) && small(i + 1)) {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// "BlogPost" to "blog_post".
pub(crate) fn table_name(n: &str) -> String {
    let mut out = String::new();
    for (i, c) in n.char_indices() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.to_lowercase().chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let next = (diag + usize::from(x != b[j])).min(row[j] + 1).min(row[j + 1] + 1);
            diag = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

/// The name that `name` was probably meant to be.
fn closest(name: &str, known: &[String]) -> Option<String> {
    let all = known.iter().map(|k| (distance(name, k), k)).filter(|(d, _)| *d <= 2.min(name.len() / 2 + 1));
    all.min().map(|b| b.1.clone())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const ELEMENTS: &str = " a abbr address article aside audio b blockquote br button caption cite code col colgroup dd del details datalist dfn dialog div dl dt em fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 header hr i img input ins kbd label legend li main mark meter nav ol optgroup option output p picture pre progress q s samp section select small source span strong sub summary sup table tbody td textarea tfoot th thead time tr track u ul var video wbr ";
const ATTRS: &str = " id class title lang dir hidden role tabindex href target rel src alt width height loading action method name value type placeholder required disabled checked selected readonly multiple min max minlength maxlength step pattern autocomplete autofocus for rows cols colspan rowspan scope open datetime cite label download hreflang list accept capture controls autoplay loop muted poster preload playsinline kind srclang default srcset sizes media popover popovertarget popovertargetaction command commandfor closedby ";
/// Attributes that are there or not. All others have a value.
const FLAGS: &str = " hidden required disabled checked selected readonly multiple autofocus open controls autoplay loop muted playsinline default download ";
/// Attributes that hold an address.
const ADDRESSES: [&str; 5] = ["href", "src", "action", "cite", "poster"];
/// What a line of a test can use before it opens a page. `db.read` and `log` only come
/// with a function of the program.
const IN_TESTS: [&str; 6] = ["db.read", "db.write", "auth", "clock", "random", "log"];
/// The fingerprint of the only script that a page can have.
const PRINT: &str = include_str!("../../runtime/src/live.print");
/// The one that keeps a page for when there is no connection, and its fingerprint.
const JOIN: &str = include_str!("../../runtime/src/join.js");
const JOIN_PRINT: &str = include_str!("../../runtime/src/join.print");

impl<'p> Gen<'p> {
    pub fn err(&mut self, code: &'static str, msg: impl Into<String>, span: Span) -> &mut Diag {
        self.diags.push(Diag { code, msg: msg.into(), span, help: None, edit: None });
        self.diags.last_mut().unwrap()
    }
    /// The names that a wrong one could be meant to be. After so many mistakes
    /// there are none: each would be compared with all names, and whoever
    /// corrects the first ones, or has them corrected, gets to the rest later.
    pub fn others(&self, all: impl Iterator<Item = impl AsRef<str>>) -> Vec<String> {
        if self.diags.len() < 500 { all.map(|n| n.as_ref().into()).collect() } else { vec![] }
    }
    pub fn unknown(&mut self, code: &'static str, what: &str, name: &str, span: Span, known: &[String]) {
        let best = closest(name, known);
        let d = self.err(code, format!("There is no {what} `{name}`."), span);
        if let Some(b) = best {
            d.help = Some(format!("Did you mean `{b}`?"));
            d.edit = Some((span, b));
        } else if !known.is_empty() && known.len() <= 24 {
            d.help = Some(format!("Available: {}.", known.join(", ")));
        }
    }
    fn tmp(&mut self) -> String {
        self.count += 1;
        format!("t{}", self.count)
    }
    pub fn table(&self, n: &str) -> Option<&'p Table> {
        self.by_table.get(n).copied()
    }
    /// The type of a value as far as an address is concerned. A text that somebody
    /// chose can have a `/` in it, or be a `..`.
    fn in_address<'t>(&self, t: &'t Ty) -> &'t Ty {
        match t {
            Ty::Id(n) if self.p.key(n) == Kind::Text => &Ty::Text,
            Ty::Enum(n) if self.p.choices(n).unwrap_or_default().iter().any(|c| c.other.is_some()) => &Ty::Text,
            t => t,
        }
    }
    /// A column of a table or type, except for `id`.
    pub fn col(&self, t: &Table, n: &str) -> Option<&'p Column> {
        self.by_column.get(&(t.name.as_str(), n)).copied()
    }
    /// The routes that an address leads to, in the order of the program.
    fn goes(&self, method: &str, segs: &[(String, Vec<Ty>)]) -> Vec<&'p Route> {
        let mut found = vec![];
        if let Some(all) = self.by_path.get(method) {
            all.along(segs, &mut found);
        }
        found.sort_unstable();
        found.into_iter().map(|i| &self.p.routes[i]).filter(|r| goes_to(r, segs)).collect()
    }
    fn is_table(&self, n: &str) -> bool {
        self.table(n).is_some_and(|t| t.stored)
    }
    /// Whether this is a test, and a query that no test asks: they only add rows.
    pub fn not_in_tests(&self, op: &str) -> bool {
        self.ret == Ret::Test && !(self.adds && op == "insert")
    }
    /// Whether this is in `first_rows`.
    pub fn for_new(&self) -> bool {
        self.here == Some(loads::Place::First)
    }
    pub fn use_effect(&mut self, e: &'static str, s: Span) {
        self.used.entry(e).or_insert(s);
        if let Some(to) = self.sending.as_mut().filter(|_| !["db.read", "clock", "random", "request", "secrets"].contains(&e)) {
            to.keeps.get_or_insert(s);
        }
        if e == "db.read" && self.loops > 0 {
            self.err("OP402", "This runs a database query for every item in a loop.", s).help =
                Some("Load everything in one query before the loop, for example `where .id in ids`.".into());
        }
    }
    pub fn needs_user(&mut self, s: Span) {
        let ok = self.table("User").is_some_and(|t| {
            t.stored
                // In a table of another program, some accounts can be without.
                && t.cols.iter().any(|c| c.name == "email" && (c.ty == Ty::Email || t.theirs && *bare(&c.ty) == Ty::Email) && c.unique)
                && t.cols.iter().any(|c| c.name == "password" && c.ty == Ty::Password)
        });
        if !ok {
            self.err("OP304", "Signing in needs `table User` with `email: Email unique` and `password: Password`.", s);
        }
    }

    // ---- declarations -------------------------------------------------------

    fn check_type(&mut self, t: &Ty, s: Span) {
        match t {
            Ty::List(t) => self.check_type(t, s),
            Ty::Map(k, v) => {
                self.check_type(k, s);
                self.check_type(v, s);
                self.key(k, s);
            }
            Ty::Opt(t) => {
                if let Ty::Opt(_) = **t {
                    self.err("OP101", "A type can only be optional once.", s);
                }
                self.check_type(t, s)
            }
            Ty::Id(n) if !self.is_table(n) => {
                let known = self.others(self.p.tables.iter().filter(|t| t.stored).map(|t| &t.name));
                self.unknown("OP101", "table", n, self.word(n, s), &known)
            }
            Ty::Id(n) if self.p.key(n) == Kind::None => {
                self.err("OP103", format!("The rows of {n} have no id, so nothing can point to one of them."), self.word(n, s)).help =
                    Some("Point to the things that such a row is about.".into());
            }
            Ty::Row(n) if self.table(n).is_none() => {
                let ours = self.others(self.p.tables.iter().map(|t| &t.name).chain(self.p.enums.iter().map(|e| &e.name)));
                let best = closest(n, &[ours.clone(), BUILT_IN.map(String::from).to_vec()].concat());
                self.unknown("OP101", "type", n, self.word(n, s), &best.map_or(ours, |b| vec![b]))
            }
            Ty::SignedIn => self.needs_user(s),
            Ty::HttpAnswer if self.p.services.is_empty() => {
                self.err("OP101", "Only a call to a `service` gives an HttpAnswer, and there is none here.", s).help =
                    Some("Declare one, like `service github \"https://api.github.com\"`.".into());
            }
            Ty::Ended if self.p.programs.is_empty() => {
                self.err("OP101", "Only a `program` tells a job how it Ended, and there is none here.", s).help =
                    Some("Declare one, like `program agent \"/usr/local/bin/agent\"`.".into());
            }
            _ => {}
        }
    }
    /// Where the name of a type is written: at `s`, or in what comes after it.
    fn word(&self, n: &str, s: Span) -> Span {
        let part = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let at = |i: usize| (s.0 + i, s.0 + i + n.len());
        let mut all = self.src[s.0..].match_indices(n).map(|(i, _)| at(i));
        all.find(|a| !part(self.src[..a.0].chars().next_back()) && !part(self.src[a.1..].chars().next())).unwrap_or(s)
    }

    /// Refuses what cannot be a key of a lookup table.
    fn key(&mut self, t: &Ty, s: Span) {
        let (code, help) = match bare(t) {
            Ty::Float => ("OP105", "A Float is not exact. Use an Int or a Decimal."),
            t if plain(t) || matches!(t, Ty::Time | Ty::Never) => return,
            t if hidden(t) => ("OP302", "Secrets cannot be compared."),
            _ => ("OP105", "Use one of its fields, like `.id`."),
        };
        self.err(code, format!("{} cannot be the key of a lookup table.", show(t)), s).help = Some(help.into());
    }

    fn columns(&mut self, cols: &'p [Column], kind: &str, signed: bool) {
        let (table, setting) = (kind.starts_with("table"), kind == "setting");
        let (mut seen, mut sent) = (HashSet::new(), HashSet::new());
        for c in cols {
            if !seen.insert(&c.name) {
                self.err("OP102", format!("`{}` is declared twice.", c.name), c.s);
            } else if !sent.insert(c.called()) {
                let what = if table { "columns are both called" } else { "fields are both sent as" };
                self.err("OP102", format!("Two {what} `{}`{}.", c.called(), if table { " in the database" } else { "" }), c.s);
            }
            if let Some((n, s)) = &c.other {
                if setting {
                    self.err("OP103", "A setting has no other names.", *s).help = Some("`as` says what others call something: a field in JSON or in a form, or a column in the database. On the server, a setting has the same name in capitals.".into());
                } else if table {
                    self.stored_name(n, *s, kind == "table there");
                } else if n.is_empty() || n.len() > 100 || n.chars().any(char::is_control) {
                    self.err("OP103", "This cannot be the name of a field.", *s);
                }
            }
            self.check_type(&c.ty, c.s);
            let base = bare(&c.ty);
            let (list, item) = if let Ty::List(t) = base { (true, &**t) } else { (false, base) };
            let single = matches!(kind, "form" | "query");
            // That a type does not exist was said already.
            let unknown = match item {
                Ty::Row(n) => self.table(n).is_none(),
                t => *t == Ty::Err,
            };
            let ok = unknown || match item {
                _ if setting => !list && (matches!(c.ty, Ty::SecretKey | Ty::PrivateKey) || plain(item) && !matches!(item, Ty::Id(_))),
                // A service can give one. `reads` looks where such a type comes from.
                Ty::SecretKey if kind == "type" => !list,
                t if holds_key(t) => false,
                Ty::Row(n) => kind == "type" || !single && self.table(n).is_some_and(|t| !t.stored),
                Ty::Secret if kind == "type" => !list,
                _ if kind == "type" => !matches!(base, Ty::Password | Ty::Reply | Ty::SignedIn | Ty::Ended),
                Ty::Id(_) if list => !table,
                Ty::Bool if list => !single,
                Ty::Time => !single,
                Ty::File => table && !list,
                Ty::Upload | Ty::Image => kind == "form",
                Ty::Password => table && !list,
                Ty::Secret => !table && !list,
                t => plain(t),
            };
            if !ok {
                let help = match item {
                    Ty::SecretKey | Ty::PrivateKey if setting && list => "Give each key a name of its own.",
                    Ty::SecretKey | Ty::PrivateKey if setting => "The program does not start without its keys, so that no check can run without one. Leave out the `?`.",
                    Ty::SecretKey if kind == "type" => "Give each key a name of its own.",
                    t if holds_key(t) && !setting => "A key stays in `settings`. Read it where it is used, like `settings.link_key`.",
                    Ty::Secret | Ty::Password if setting => "A Secret is what a visitor types. A key that the server knows is a `SecretKey`.",
                    Ty::Id(_) if setting => "The same row can have another id on each server. Look it up by a column, like `db.one(Shop where .slug == settings.shop)`.",
                    Ty::Time if setting => "Use a Date and a TimeOfDay, and join them: `settings.day.at(settings.time, zone)`.",
                    Ty::Row(_) | Ty::Map(..) if setting => "Give each value a name of its own.",
                    _ if setting && list => "Use a Text, and take it apart where it is used: `settings.names.split(\",\")`.",
                    Ty::Secret if table => "Store `password: Password` and fill it with `password.hash(...)`.",
                    Ty::Id(_) => "The database cannot look after ids in a list. Make a table with a row for each link, like `table NoteTag { note: Id<Note> cascade tag: Id<Tag> cascade unique .note, .tag }`.",
                    Ty::Bool => "A box that is not ticked is not sent. Use a Bool for each box, or a list of what is ticked, like `[Text max 20] max 9`.",
                    Ty::Time => "Ask for a Date and a TimeOfDay, and join them: `form.day.at(form.time, zone)`.",
                    Ty::Row(n) if self.is_table(n) => "Use the id of the row, or declare a `type`.",
                    Ty::Row(_) => "A form sends single values. Nested data needs `body { ... }`, which takes JSON.",
                    Ty::Url => "Keep it as Text, and use `url.parse(text)` where you make the link.",
                    Ty::File if table => "Make a table with a row for each file, like `table Photo { product: Id<Product> cascade file: File }`.",
                    Ty::File => "Take an `Image` or an `Upload` in a form, like `picture: Image max 5000000`. It becomes a File when it is saved in a column.",
                    Ty::Upload | Ty::Image if table => "A column has a `File`. It takes what a form sends: `db.insert(Photo { file: form.picture })`.",
                    Ty::Upload | Ty::Image => "Files come in a form: `form { picture: Image max 5000000 }`.",
                    Ty::Map(..) => "Use a list of a `type` that has the key and the value.",
                    Ty::Opt(_) => "Leave out the values that are missing.",
                    _ => "",
                };
                let what = if setting { "setting" } else if table { "table field" } else { &format!("{kind} field") };
                let d = self.err("OP103", format!("A {what} cannot be {}.", show(&c.ty)), c.s);
                d.help = Some(help.into()).filter(|h: &String| !h.is_empty());
            } else if list && c.ty != *base && (table || single) {
                self.err("OP103", "A list here cannot be optional.", c.s).help = Some("Leave out the `?`. An empty list means that there is nothing.".into());
            }
            let why = match c.called() {
                "xmin" | "xmax" | "cmin" | "cmax" | "ctid" | "tableoid" => "Postgres has a column with this name itself.",
                n if n.starts_with("op_") => "Names starting with `op_` are reserved.",
                _ => "",
            };
            if kind == "table" && !why.is_empty() {
                self.err("OP102", why, c.s);
            }
            if setting {
                self.setting_name(c);
            }
            if kind == "type" && *base == Ty::SecretKey {
                if c.limits.min.is_some() || c.limits.max.is_some() {
                    self.err("OP103", "The service decides how long its key is.", c.s).help = Some("Leave out the `min` and `max`.".into());
                }
            } else {
                self.limits(&c.limits, base, c.s);
            }
            self.limits(&c.items, item, c.s);
            // A record in a column can note a choice too.
            let kept = table || kind == "type";
            if !table && (c.unique || c.cascade || c.free.is_some() && !kept || c.default.is_some() && !setting) {
                let d = self.err("OP103", "`unique` and `cascade` only work in a table, `in any order` also in a `type`, and defaults also in `settings`.", c.s);
                if c.default.is_some() && !setting {
                    d.help = Some("Make the field optional, and write `?? 1` where it is used.".into());
                }
            } else if c.unique && (list || sql::is_json(base)) {
                self.err("OP103", format!("{} cannot be `unique`.", show(&c.ty)), c.s);
            } else if c.unique {
                self.indexed(&[c], c.s);
            }
            if c.cascade && !matches!(base, Ty::Id(_)) {
                self.err("OP103", "`cascade` only works on an Id.", c.s);
            }
            if let Some(s) = c.free.filter(|_| kept && !unknown) {
                self.any_order(base, s);
            }
            match item {
                Ty::Row(n) if ok && kind != "type" => self.reads(n, match (table, signed) {
                    (true, _) => From::Column,
                    (_, true) => From::Signed,
                    _ => From::Request,
                }),
                _ => {}
            }
            if !table && !["type", "setting"].contains(&kind) {
                self.sized(c, signed);
            }
            if table && ok && sql::check(self.p, false, c).is_none() {
                self.err("OP103", format!("{} is too large for a column.", show(&c.ty)), c.s).help = Some("Put part of it in a table of its own.".into());
            }
            if let Some(e) = c.default.as_ref().filter(|_| !unknown) {
                let size = match &e.k {
                    E::Str(parts) => Some(parts.iter().map(|p| if let Part::Lit(l) = p { l.chars().count() as i128 } else { 0 }).sum()),
                    E::List(l) => Some(l.len() as i128),
                    _ => sql::default(self.p, base, e).and_then(|n| parse::decimal(&n, MAX_PLACES).ok()),
                };
                let one = if let E::Str(_) | E::List(_) = e.k { 0 } else { MAX_PLACES };
                let limit = |n: &Option<String>| n.as_ref().and_then(|n| parse::decimal(n, one).ok());
                if setting && matches!(item, Ty::SecretKey | Ty::PrivateKey) {
                    self.err("OP302", "A key that is written in the code is not a secret.", e.s).help =
                        Some(format!("Leave out the default. The server sets `{}`, and the program does not start without it.", env_name(&c.name)));
                } else if setting && c.ty != *base {
                    self.err("OP103", "With a default, this is never `none`.", c.s).help = Some("Leave out the `?`.".into());
                } else if setting && matches!(e.k, E::Name(_)) || sql::default(self.p, base, e).is_none() {
                    let like = self.example(base, setting).map_or("Leave it out.".into(), |l| format!("A default is a fixed value. Here that is {l}."));
                    let known = literal(e).filter(|_| *base == Ty::Email).and_then(address::other_letters);
                    self.err("OP103", format!("This default does not fit {}.", show(base)), e.s).help = Some(known.map_or(like, String::from));
                } else if size.is_some_and(|n| limit(&c.limits.min).is_some_and(|min| n < min) || limit(&c.limits.max).is_some_and(|max| n > max)) {
                    self.err("OP103", "This default is outside its own limits.", e.s);
                }
            }
        }
    }

    /// Looks at what the program says that the database calls something. It ends up
    /// between quotes in SQL. `away` is for a database that is not Postgres.
    fn stored_name(&mut self, n: &str, s: Span, away: bool) -> bool {
        let why = match n {
            "" => "This name is empty.",
            n if away && n.chars().count() > 64 => "Names there have at most 64 characters.",
            n if !away && n.len() > 63 => "Postgres names have at most 63 characters.",
            n if n.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '$')) => "This cannot be a name in the database here.",
            _ => return true,
        };
        self.err("OP103", why, s).help = why.ends_with("here.").then(|| "It has no line breaks, quotes, `\\` or `$`.".into());
        false
    }

    /// What a default for this type looks like, if there can be one.
    fn example(&self, t: &Ty, setting: bool) -> Option<String> {
        Some(match t {
            Ty::Int | Ty::Decimal(0) => "a whole number, like `5`".into(),
            Ty::Float => "a number with a point in it, like `1.0`".into(),
            Ty::Decimal(n) => format!("a number with at most {n} decimals, like `1.5`"),
            Ty::Bool => "`true` or `false`".into(),
            Ty::Text => "text without `{}`, like `\"new\"`".into(),
            Ty::Email => "a whole address, like `\"ann@example.com\"`".into(),
            Ty::Time => "`now`".into(),
            Ty::Date if setting => "`date(\"2026-01-31\")`".into(),
            Ty::Date => "`date(\"2026-01-31\")`, or `today`".into(),
            Ty::TimeOfDay => "`time_of_day(\"14:30\")`".into(),
            Ty::Zone => "`zone(\"Europe/Paris\")`".into(),
            Ty::Language => "`language(\"nl\")`".into(),
            Ty::List(_) => "`[]`".into(),
            Ty::Enum(n) => format!("one of its choices, like `{n}.{}`", self.p.choices(n)?.first()?.name),
            _ => return None,
        })
    }

    /// A setting has another name on the server, and can say what it is for.
    fn setting_name(&mut self, c: &'p Column) {
        if c.name.bytes().any(|b| b.is_ascii_uppercase()) {
            let small = small_name(&c.name);
            self.err("OP003", format!("A setting is written in small letters: `{small}`."), c.s).help = Some(format!("On the server it is called `{}`.", env_name(&small)));
        }
        if c.name.strip_suffix("_file").and_then(|key| self.by_setting.get(key)).is_some_and(|k| matches!(self.p.settings[*k].ty, Ty::SecretKey | Ty::PrivateKey)) {
            self.err("OP102", format!("`{}` already is the name of the file that the key can be in.", env_name(&c.name)), c.s);
        }
        let secret = c.name.rsplit('_').next().is_some_and(like_a_key);
        if *bare(&c.ty) == Ty::Text && secret && !is_open(&c.name) {
            self.err("OP302", format!("`{}` sounds like a secret, and a Text can be shown to anyone.", c.name), c.s).help =
                Some(format!("Make it a `SecretKey`. If everyone may see it, say so in its name: `public_{}`.", c.name));
        }
    }

    /// The database keeps all of a text in an index, and has little room there.
    fn indexed(&mut self, cols: &[&Column], s: Span) {
        // What another program has in its indexes fits already.
        if self.p.tables.iter().any(|t| t.theirs && cols.iter().any(|c| t.cols.iter().any(|x| std::ptr::eq(x, *c)))) {
            return;
        }
        let longest = |c: &&Column| match &c.ty {
            Ty::List(t) if **t == Ty::Text => c.items.max.as_ref().and_then(|n| n.parse().ok()),
            t if *bare(t) == Ty::Text => c.limits.max.as_ref().and_then(|n| n.parse().ok()),
            _ => None,
        };
        if cols.iter().filter_map(longest).fold(0, u64::saturating_add) > MOST_INDEXED {
            self.err("OP103", "This can be too long for an index, and then it cannot be saved.", s).help =
                Some(format!("Lower the `max`. There is room for {MOST_INDEXED} letters, and for fewer that are not from a to z."));
        }
    }

    /// Checks that `min` and `max` make sense for the type.
    fn limits(&mut self, l: &Limits, t: &Ty, s: Span) {
        for n in l.min.iter().chain(&l.max) {
            let what = match t {
                Ty::Text | Ty::Secret | Ty::SecretKey if n.parse::<i64>().is_ok_and(|n| n >= 0) => continue,
                Ty::Text | Ty::Secret | Ty::SecretKey => "a number of characters",
                Ty::Upload | Ty::Image if n.parse::<i64>().is_ok_and(|n| n >= 0) => continue,
                Ty::Upload | Ty::Image => "a number of bytes",
                Ty::List(_) if n.parse::<i64>().is_ok_and(|n| n >= 0) => continue,
                Ty::List(_) => "a number of values",
                Ty::Int if n.parse::<i64>().is_ok() => continue,
                Ty::Int => "a whole number",
                Ty::Decimal(places) if parse::decimal(n, *places).is_ok() => continue,
                Ty::Decimal(_) => "a number with no more decimals than the type",
                Ty::Float | Ty::Err => continue,
                Ty::Row(n) if self.table(n).is_none() => continue,
                Ty::File => {
                    self.err("OP103", "The limit of a file goes where it comes in.", s).help = Some("Leave it out here, and write it in the form: `form { picture: Image max 5000000 }`.".into());
                    return;
                }
                _ => {
                    self.err("OP103", format!("`min` and `max` do not work on {}, only on numbers, Text, Secret, files and lists.", show(t)), s);
                    return;
                }
            };
            self.err("OP103", format!("A limit on {} is {what}.", show(t)), s);
            return;
        }
        // Who has one signature can try keys at home, as fast as computers go.
        if *t == Ty::SecretKey && l.min.iter().chain(&l.max).any(|n| n.parse::<i64>().is_ok_and(|n| n < SHORTEST_KEY)) {
            self.err("OP302", format!("A key of fewer than {SHORTEST_KEY} characters can be guessed."), s).help = Some("Leave out the limit, and the server will want a longer one.".into());
            return;
        }
        let n = |n: &str| parse::decimal(n, MAX_PLACES).ok();
        let longest = [Ty::Secret, Ty::SecretKey].contains(t).then_some(LONGEST_SECRET);
        if matches!((l.min.as_deref().and_then(n), l.max.as_deref().or(longest).and_then(n)), (Some(a), Some(b)) if a > b) {
            let d = self.err("OP103", "`min` is larger than `max`, so nothing fits.", s);
            if l.max.is_none() {
                d.help = Some(format!("Without a `max` of its own, it has at most {LONGEST_SECRET} characters."));
            }
        }
    }

    /// A number from a visitor needs both a smallest and a largest value. Without
    /// them someone orders -5 pieces, or so many that nothing can add them up.
    fn any_number(&mut self, name: &str, t: &Ty, l: &Limits, s: Span, end: usize) {
        if !matches!(bare(t), Ty::Int | Ty::Float | Ty::Decimal(_)) || l.min.is_some() && l.max.is_some() {
            return;
        }
        let (msg, more) = match (&l.min, &l.max) {
            (None, None) => ("accepts any number, also one below zero, and one that is too large to add up", " min 0 max 1000000"),
            (None, _) => ("has a `max` but no `min`, so it accepts any number below zero", " min 0"),
            _ => ("has a `min` but no `max`, so it accepts numbers that are too large to add up", " max 1000000"),
        };
        // What is proposed has to go with what is there.
        let fits = l.max.as_ref().is_none_or(|n| !n.starts_with('-')) && l.min.as_ref().and_then(|n| n.parse::<f64>().ok()).is_none_or(|n| n <= 1e6);
        let d = self.err("OP306", format!("`{name}` {msg}."), s);
        d.help = Some(format!("Say what makes sense here, for example `{}`.", if fits { more.trim() } else { "min -1000 max 1000" }));
        d.edit = fits.then(|| ((end, end), more.into()));
    }

    /// What comes from outside needs a limit on its size. The numbers that a
    /// service signs are right as they are.
    fn sized(&mut self, c: &Column, signed: bool) {
        let end = c.end;
        let (list, item, size) = match bare(&c.ty) {
            Ty::List(t) => (true, &**t, &c.items),
            t => (false, t, &c.limits),
        };
        if !signed {
            self.any_number(&c.name, item, size, c.s, if list { self.src[..end].rfind(']').unwrap_or(end) } else { end });
        }
        if list && c.limits.max.is_none() {
            let d = self.err("OP306", format!("`{}` accepts a list of any length.", c.name), c.s);
            d.help = Some("Add a limit, for example `max 100`.".into());
            d.edit = Some(((end, end), " max 100".into()));
        }
        if *item == Ty::Text && size.max.is_none() {
            let at = if list { self.src[..end].rfind(']').unwrap_or(end) } else { end };
            let d = self.err("OP306", format!("`{}` accepts text of any length.", c.name), c.s);
            d.help = Some(format!("Add a limit, for example `{}`.", if list { "[Text max 200]" } else { "max 200" }));
            d.edit = Some(((at, at), " max 200".into()));
        }
        if let Ty::Upload | Ty::Image = item {
            let at = if list { self.src[..end].rfind(']').unwrap_or(end) } else { end };
            match size.max.as_ref().map(|n| n.parse::<u64>().unwrap_or(0)) {
                None => {
                    let d = self.err("OP306", format!("`{}` accepts a file of any size.", c.name), c.s);
                    d.help = Some(format!("Add a limit in bytes. For 5 MB, that is `{}`.", if list { format!("[{} max 5000000]", show(item)) } else { "max 5000000".into() }));
                    d.edit = Some(((at, at), " max 5000000".into()));
                }
                Some(n) if n > LARGEST_FILE => {
                    self.err("OP306", format!("`{}` accepts files of more than {} MB.", c.name, LARGEST_FILE / 1_000_000), c.s).help =
                        Some("They stay in memory while they come in, and the database keeps them. Larger ones need a service made for that.".into());
                }
                _ => {}
            }
        }
    }

    /// Checks that a type can be read from JSON.
    fn reads(&mut self, name: &str, from: From) {
        let Some(t) = self.table(name) else { return };
        if !self.readable.insert((name.into(), from)) {
            return;
        }
        let column = from == From::Column;
        for c in &t.cols {
            if let Some((_, s)) = c.other.as_ref().filter(|_| column) {
                self.err("OP103", format!("{name} is kept in a column, where its fields have no other names."), *s).help =
                    Some("Make a `type` of its own for what comes in, and take over the values.".into());
            }
            let base = bare(&c.ty);
            let item = if let Ty::List(t) = base { &**t } else { base };
            // Only a service has keys to give. A visitor who sends one could make it up.
            let key = holds_key(item);
            let ok = if key { from == From::Service && *item == Ty::SecretKey } else { self.in_json(item, column) };
            if !ok {
                let place = match from {
                    From::Column => "kept in a column",
                    From::Request | From::Signed => "read from a request",
                    From::Service => "read from an answer",
                    From::Job => "given to a job",
                };
                self.err("OP103", format!("{name} is {place} as JSON, so its field `{}` cannot be {}.", c.name, show(&c.ty)), c.s).help = Some(match item {
                    Ty::Id(_) => "The database cannot look after ids inside JSON. Use a table with a row for each.".into(),
                    Ty::Row(_) => "Use a `type` with the fields it needs.".into(),
                    _ if key => "A SecretKey only comes from `settings`, and out of the answer of a service.".into(),
                    _ => "Use a type that a table column can have.".into(),
                });
            }
            if let From::Request | From::Signed = from {
                self.sized(c, from == From::Signed);
            }
            match item {
                Ty::Row(n) if ok => self.reads(n, from),
                _ => {}
            }
        }
    }

    /// Whether JSON that the program reads can have such a value in it.
    fn in_json(&self, t: &Ty, column: bool) -> bool {
        match t {
            Ty::Id(_) => !column,
            Ty::Row(n) => self.table(n).is_none_or(|t| !t.stored),
            Ty::Time => true,
            t => plain(t),
        }
    }

    /// A table that points to a person, or to something that belongs to one, has to say
    /// whose its rows are. If it is forgotten, a route shows everyone's to everyone.
    fn belongs(&mut self, t: &'p Table) {
        let (who, account) = (people(t), t.name == "User");
        if let (true, Some((o, s))) = (account, &t.owner) {
            self.err("OP301", "An account always belongs to the person it is for.", *s).help =
                Some(format!("Leave out `owned by {o}`. What someone has to do with something else goes into a table of its own, like `table Member owned by team {{ team: Id<Team> cascade  person: Id<User> cascade }}`."));
        }
        if let Some(s) = t.nobody {
            let why = match account {
                true => "An account always belongs to the person it is for.".to_string(),
                false => format!("`owned by nobody` means nothing here, because {} does not point to a person, or to something that belongs to one.", t.name),
            };
            if account || who.is_empty() && self.hangs_on(t).is_none() {
                let d = self.err("OP301", why, s);
                d.help = Some("Leave it out.".into());
                d.edit = Some((s, String::new()));
            }
        } else if t.stored && t.owner.is_none() && t.rules.is_empty() && !account && !who.is_empty() {
            let column = t.cols.iter().find(|c| c.ty == Ty::Id("User".into()));
            let first = match column {
                Some(c) => format!("write `table {} owned by {} {{ ... }}`", t.name, c.name),
                None => format!("make its column an `Id<User>` without the `?`, and write `table {} owned by` with the name of that column", t.name),
            };
            let d = self.err("OP301", format!("{} points to a person with {who}, but does not say whose its rows are. So no query on it has to limit itself to the signed-in user.", t.name), t.s);
            let c = column.or_else(|| t.cols.iter().find(|c| *bare(&c.ty) == Ty::Id("User".into()))).map_or("author", |c| &c.name);
            d.help = Some(format!("If each row belongs to one person, {first}. If it is a part of something, like the members of a team, write `owned by` with the column for that. Or say who may do what in lines, like `read by .{c}`. `owned by nobody` leaves that to each route."));
        } else if let (true, None, true, false, Some((c, to))) = (t.stored, &t.owner, t.rules.is_empty(), account, self.hangs_on(t)) {
            let far = self.p.away(t) != self.p.away(to);
            let optional = matches!(c.ty, Ty::Opt(_));
            let first = match (far, optional) {
                (true, _) => format!("{} is in another database, so no query here can ask that. Give this table a column with a person, and write `owned by` with its name.", to.name),
                (_, true) => format!("If whoever may read that {} may read this too, write a line for it: `read by .{}`.", to.name, c.name),
                _ => format!("If each row is a part of that {}, write `table {} owned by {} {{ ... }}`. Or say who may do what in lines, like `read by .{}`.", to.name, t.name, c.name, c.name),
            };
            let d = self.err("OP301", format!("{} points to {} with `{}`. That says whose its rows are, and {} does not. So someone who may not see the {} can still get what hangs on it.", t.name, to.name, c.name, t.name, to.name), t.s);
            d.help = Some(format!("{first} `owned by nobody` leaves that to each route."));
        }
    }
    /// The column with which a table points to a row of another one that says whose its
    /// rows are, and that one. First one that is always there.
    fn hangs_on(&self, t: &'p Table) -> Option<(&'p Column, &'p Table)> {
        let to = |c: &'p Column| match bare(&c.ty) {
            Ty::Id(to) if to != "User" && *to != t.name => self.table(to).filter(|to| self.guarded(to)).map(|to| (c, to)),
            _ => None,
        };
        let all = || t.cols.iter().filter_map(to);
        all().find(|x| !matches!(x.0.ty, Ty::Opt(_))).or_else(|| all().next())
    }
    /// Whether `t` contains the type `root`, at any depth.
    fn holds(&self, t: &Ty, root: &str, seen: &mut HashSet<String>) -> bool {
        match t {
            Ty::List(t) | Ty::Opt(t) | Ty::Map(_, t) => self.holds(t, root, seen),
            Ty::Row(n) => {
                n == root || (seen.insert(n.clone()) && self.table(n).is_some_and(|t| t.cols.iter().any(|c| self.holds(&c.ty, root, seen))))
            }
            _ => false,
        }
    }

    /// Checks where the databases of other programs are.
    fn databases(&mut self) {
        let p = self.p;
        for (i, d) in p.databases.iter().enumerate() {
            let (n, s) = &d.setting;
            if p.databases[..i].iter().any(|b| b.name == d.name) {
                self.err("OP102", format!("`{}` is declared twice.", d.name), d.s);
            } else if p.databases[..i].iter().any(|b| b.setting.0 == *n) {
                self.err("OP102", format!("Two databases have the address in `settings.{n}`."), *s).help = Some("One of them is enough, for any number of tables. Another database has another address.".into());
            }
            match self.by_setting.get(n.as_str()).map(|i| &p.settings[*i].ty) {
                Some(Ty::SecretKey) => {}
                Some(_) => self.err("OP302", "There is a password in the address of a database, and only a `SecretKey` stays secret.", *s).help = Some(format!("Write `settings {{ {n}: SecretKey }}`.")),
                None => {
                    let known = self.others(p.settings.iter().filter(|c| c.ty == Ty::SecretKey).map(|c| &c.name));
                    self.unknown("OP101", "setting", n, *s, &known);
                    if let Some(d) = self.diags.last_mut().filter(|d| d.edit.is_none()) {
                        d.help = Some(format!("Declare it at the top level, like `settings {{ {n}: SecretKey }}`. On the server, `{}` is then its address, like `mysql://user:password@host:3306/name`.", env_name(n)));
                    }
                }
            }
        }
        for t in &p.tables {
            let Some((n, s)) = t.place.as_ref().filter(|_| p.away(t).is_none()) else { continue };
            let known = self.others(p.databases.iter().map(|d| &d.name));
            self.unknown("OP101", "database", n, *s, &known);
            if let Some(d) = self.diags.last_mut().filter(|d| d.edit.is_none()) {
                d.help = Some(format!("Declare it at the top level, like `database {n} mysql settings.{n}_db`, with `settings {{ {n}_db: SecretKey }}`. Without `in {n}`, the table is in the database of this program."));
            }
        }
    }
    /// Checks what only a table in our own database can have.
    fn away(&mut self, t: &'p Table) {
        let Some((db, at)) = &t.place else { return };
        if t.name == "User" {
            self.err("OP103", "The accounts of a program are in its own database.", *at).help =
                Some(format!("Make `User` a table of this program. If the people in {db} are to have accounts here, that table can point to them, like `customer: Id<Customer>?`."));
            return;
        }
        for c in &t.cols {
            let person = matches!(bare(&c.ty), Ty::Id(to) if to == "User" && self.p.key(to) == Kind::Text);
            if *bare(&c.ty) == Ty::Password {
                self.err("OP103", "Passwords are only kept in the database of this program.", c.s).help = Some("Leave this column out. A program does not have to name all columns of such a table.".into());
            } else if person {
                self.err("OP103", "There, `Ann` and `ann` are the same text, but here they can be two people.", c.s).help = Some("Only point to a person from there if `User` has numbers as ids, or `id: Uuid`.".into());
            }
        }
    }

    fn declarations(&mut self) {
        let p = self.p;
        self.columns(&p.settings, "setting", false);
        for c in p.settings.iter().filter(|c| matches!(*bare(&c.ty), Ty::Text | Ty::SecretKey)) {
            if c.limits.min.as_ref().and_then(|m| m.parse::<f64>().ok()).is_some_and(|m| m > LONGEST_SETTING) {
                self.err("OP103", format!("No setting can have as many characters as `{}` needs.", c.name), c.s).help = Some(format!("Ask for {LONGEST_SETTING} at most."));
            }
        }
        self.databases();
        let (mut names, mut tables) = (HashSet::new(), HashSet::new());
        let types = p.tables.iter().map(|t| (&t.name, t.s)).chain(p.enums.iter().map(|e| (&e.name, e.s)));
        for (n, s) in types {
            if !names.insert(n.clone()) {
                self.err("OP102", format!("`{n}` is declared twice."), s);
            }
            // Ours is not written anywhere.
            if BUILT_IN.contains(&n.as_str()) && s != (0, 0) {
                self.err("OP102", format!("`{n}` is built in. Pick a different name."), s);
            }
        }
        for e in &p.enums {
            let (mut seen, mut texts) = (HashSet::new(), HashSet::new());
            for v in &e.choices {
                if !seen.insert(&v.name) {
                    let d = self.err("OP102", format!("`{}` is listed twice.", v.name), v.s);
                    if e.has_steps() {
                        d.help = Some("A choice is there once, with all that may follow it. Between those there is an `or`: `Submitted then Approved or Rejected`.".into());
                    }
                } else if !texts.insert(v.text()) {
                    self.err("OP102", format!("Two choices are both called \"{}\" outside of the program.", v.text()), v.other.as_ref().map_or(v.s, |o| o.1));
                }
                if let Some((n, s)) = v.other.as_ref().filter(|o| o.0.is_empty() || o.0.len() > 100 || o.0.chars().any(|c| c.is_control() || matches!(c, '"' | '\\' | '$'))) {
                    self.err("OP103", if n.is_empty() { "This text is empty." } else { "This cannot be the text of a choice." }, *s).help =
                        Some("It has at most 100 bytes, and no line breaks, `\"`, `\\` or `$`.".into());
                }
                self.steps_of(e, v);
            }
        }
        for t in &p.tables {
            self.columns(&t.cols, if t.place.is_some() { "table there" } else if t.stored { "table" } else { "type" }, false);
            self.belongs(t);
            for c in &t.cols {
                if self.holds(&c.ty, &t.name, &mut HashSet::new()) {
                    self.err("OP103", format!("{} contains itself.", t.name), c.s).help = Some("Use a flat list, with an id that points to the parent.".into());
                }
            }
            for line in &t.indexes {
                for (i, (n, s, desc)) in line.iter().enumerate() {
                    let ty = self.column(t, n, *s);
                    if line[..i].iter().any(|c| c.0 == *n) {
                        self.err("OP103", format!("`.{n}` is in this index already."), *s).help = Some("Leave it out.".into());
                    } else if sql::is_json(&ty) || t.place.is_some() && matches!(ty, Ty::List(_)) {
                        self.err("OP103", format!("Queries cannot look inside `.{n}`, so an index on it has no use."), *s);
                    } else if matches!(ty, Ty::List(_)) && (line.len() > 1 || *desc) {
                        self.err("OP103", format!("`.{n}` is a list, which needs an index of its own."), *s).help = Some(format!("Write `index .{n}` on a line of its own."));
                    }
                }
            }
            for (n, s, _) in t.uniques.iter().flatten() {
                let ty = self.column(t, n, *s);
                if matches!(ty, Ty::List(_)) || sql::is_json(&ty) {
                    self.err("OP103", format!("{} cannot be `unique`.", show(&ty)), *s);
                }
            }
            for lines in [&t.indexes, &t.uniques] {
                let mut seen = HashSet::new();
                for line in lines {
                    if !seen.insert(line.iter().map(|c| (&c.0, c.2)).collect::<Vec<_>>()) {
                        self.err("OP102", "This line is in the table twice.", line[0].1);
                    }
                }
            }
            for line in t.indexes.iter().chain(&t.uniques) {
                let cols: Vec<_> = line.iter().filter_map(|l| self.col(t, &l.0)).collect();
                self.indexed(&cols, line[0].1);
            }
            for u in &t.uniques {
                let again = u.iter().enumerate().find(|(i, c)| c.0 == "id" || u[..*i].iter().any(|b| b.0 == c.0));
                if let Some((_, c)) = again {
                    self.err("OP103", format!("`.{}` adds nothing to this `unique` line.", c.0), c.1).help = Some("List two or more different columns. `id` is always unique.".into());
                } else if let [c] = &u[..] {
                    self.err("OP103", "A `unique` line needs two or more columns.", c.1).help = Some(format!("For one column, write `unique` after its type: `{}: ... unique`.", c.0));
                }
            }
            if t.stored {
                self.stored(t, &mut tables);
            }
        }
        for (n, s) in &p.gone {
            let ours = |t: &&Table| t.stored && t.place.is_none();
            let (msg, help) = if !self.stored_name(n, *s, false) {
                continue;
            } else if let Some(t) = p.tables.iter().filter(ours).find(|t| t.called() == *n) {
                (format!("The program still has the table {}.", t.name), "Take out one of the two.")
            } else if n.starts_with("op_") || n.contains('.') {
                ("This is not a table of the program.".into(), "Only a table that the program itself had can go like this.")
            } else if !tables.insert(n.clone()) {
                ("This goes twice.".into(), "Leave out one of the two.")
            } else if !p.tables.iter().any(|t| ours(&t)) {
                ("Without any table, the program has no database to take this out of.".into(), "Remove the database itself.")
            } else {
                continue;
            };
            self.err("OP102", msg, *s).help = Some(help.into());
        }
        self.who_may();
        let mut fns = HashSet::new();
        for f in &p.funcs {
            if !fns.insert(&f.name) || FUNCTIONS.contains(&f.name.as_str()) || f.name == "range" {
                self.err("OP102", format!("`{}` already exists.", f.name), f.s);
            }
            let sig: Vec<&Ty> = f.params.iter().map(|p| &p.2).collect();
            if f.name == "error_page" && (sig != [&Ty::Int, &Ty::Text] || f.ret != Ty::Reply || !f.uses.names.is_empty()) {
                self.err("OP103", "`error_page` shows what went wrong, so it takes that and uses nothing else.", f.s).help =
                    Some("Write `fn error_page(status: Int, message: Text) -> Reply { ... }`, without `uses`.".into());
            }
            for (_, s, t) in &f.params {
                self.check_type(t, *s);
                if *t == Ty::Reply {
                    self.err("OP103", "A Reply can be returned, not passed in.", *s);
                }
            }
            self.check_type(&f.ret, f.s);
            if f.job.is_some() {
                self.job(f);
            }
        }
        self.recursion();
        self.no_sessions();
    }

    /// Checks what a table and its columns are called in the database, and what
    /// only one of ours or only one of another program can have.
    fn stored(&mut self, t: &'p Table, tables: &mut HashSet<String>) {
        let (sql, at) = (t.called(), t.other.as_ref().map_or(t.s, |o| o.1));
        let there = t.place.is_some();
        // What a name in another database is, no table of ours can be called.
        if !tables.insert(t.place.as_ref().map_or(sql.clone(), |(db, _)| format!("{db}/{sql}"))) {
            self.err("OP102", format!("Another table is also called `{sql}` in the database."), at);
        }
        self.away(t);
        if sql.len() > 63 && t.other.is_none() || t.cols.iter().any(|c| c.other.is_none() && c.name.len() > 63) {
            self.err("OP102", if there { "Names there have at most 64 characters." } else { "Postgres names have at most 63 characters." }, t.s);
        }
        if sql.starts_with("op_") && !there {
            self.err("OP102", "Table names starting with `Op` are reserved.", at);
        }
        if sql.starts_with("pg_") && !there {
            self.err("OP102", format!("Postgres keeps names that start with `pg_` for itself, and this table is `{sql}` there."), at).help = Some("Pick a name that does not start with `Pg`.".into());
        }
        // A name of another program can have a schema before it.
        let parts: Vec<&str> = if t.theirs { sql.splitn(2, '.').collect() } else { vec![&sql] };
        if let Some((_, s)) = &t.other {
            if !t.theirs && sql.contains('.') {
                self.err("OP103", "The tables of a program are all in one schema, so this is only a name.", *s).help = Some("Only an `existing` table can be somewhere else, like `table Bill existing \"billing.bills\"`.".into());
            } else {
                _ = parts.iter().all(|n| self.stored_name(n, *s, there));
            }
        }
        let key = &t.key;
        if let Some(s) = key.s {
            self.limits(&key.limits, if key.kind == Kind::Text { &Ty::Text } else { &Ty::Bool }, s);
            self.stored_name(&key.name, s, there);
            // For another program's it is one of the things to say about it.
            if key.kind == Kind::Number && key.name == "id" && !t.theirs {
                self.err("OP102", "Every table already has `id`.", s);
            } else if key.kind == Kind::None && !t.theirs {
                self.err("OP103", "Every row of a table has an `id`, so that others can point to it.", s).help = Some("Leave this line out. Only an `existing` table can be without.".into());
            } else if !t.theirs && key.name != "id" {
                self.err("OP103", "In a table of this program, the database calls it `id` too.", s).help = Some("Leave out the `as`.".into());
            }
        }
        if let Some(c) = t.cols.iter().find(|c| key.kind != Kind::None && c.called() == key.name) {
            self.err("OP102", format!("`{}` is what the database calls the `id` of {}.", key.name, t.name), c.s).help =
                t.theirs.then(|| format!("If another column says which row it is, say so: `id: Int as \"...\"`. If none does, write `id: none`, and `{}: Int`.", c.name));
        }
        for c in &t.cols {
            if let Some((k, s)) = c.kept.filter(|_| t.name != "User" || c.name != "password") {
                self.err("OP103", format!("Only the `password` of `User` can be kept with `{}`.", k.word()), s).help = Some("Nothing else is checked when someone signs in. Leave this word out.".into());
            }
            if t.theirs && *bare(&c.ty) == Ty::File {
                self.err("OP103", "A file is kept in a table of this program.", c.s).help =
                    Some(format!("Make one for it, like `table {0}File {{ of: Id<{0}>{1} file: File }}`.", t.name, if there { "" } else { " cascade" }));
            }
            if t.theirs && c.cascade {
                self.err("OP103", "What happens to the rows of another program is up to that program.", c.s).help = Some("Leave out `cascade`.".into());
            } else if c.cascade && self.leads(t, &c.name).is_some_and(|to| to.place.is_some()) {
                self.err("OP103", "What that points to is in another database, and this one does not hear when it goes.", c.s).help =
                    Some("Leave out `cascade`. These rows stay, so a page that shows one has to do without what it points to.".into());
            }
        }
        for (i, (n, s)) in t.gone.iter().enumerate() {
            if !self.stored_name(n, *s, there) {
                continue;
            } else if t.gone[..i].iter().any(|g| g.0 == *n) {
                self.err("OP102", "This goes twice.", *s).help = Some("Leave out one of the two.".into());
            } else if let Some(c) = t.cols.iter().find(|c| c.called() == n) {
                self.err("OP102", format!("`.{}` is still a column of {}.", c.name, t.name), *s).help = Some("Take out one of the two lines.".into());
            } else if t.theirs || n == "id" {
                self.err("OP103", if t.theirs { "Another program takes care of this table, so nothing goes out of it." } else { "A table always has `id`." }, *s);
            }
        }
    }

    /// Recursion is refused, so together with the loop budget every request ends.
    fn recursion(&mut self) {
        let places: HashMap<&str, usize> = self.p.funcs.iter().enumerate().rev().map(|(i, f)| (f.name.as_str(), i)).collect();
        let calls: Vec<Vec<usize>> = self.p.funcs.iter().map(|f| {
            let mut calls = vec![];
            let mut find = |e: &Expr| calls.extend(crate::walk::names(e).iter().filter_map(|n| places.get(n.0)));
            f.body.iter().for_each(|s| crate::walk::stmt(s, &mut find));
            calls
        }).collect();
        self.mailing = self.who(&calls, "mail");
        self.running = self.who(&calls, "programs");
        self.never_rests(&places);
        // What a job does counts where it is started, so jobs come first too. But one
        // can start itself, or whatever leads to it, and that is no recursion.
        let all = callees_first(&calls);
        let calls: Vec<Vec<usize>> = calls.into_iter().map(|c| c.into_iter().filter(|g| self.p.funcs[*g].job.is_none()).collect()).collect();
        let order = callees_first(&calls);
        let mut at = vec![0; all.len()];
        all.iter().enumerate().for_each(|(n, f)| at[*f] = n);
        let fits = calls.iter().enumerate().all(|(f, to)| to.iter().all(|g| at[*g] < at[f]));
        self.ordered = if fits { &all } else { &order }.iter().map(|i| &self.p.funcs[*i]).collect();
        for i in circles(&calls, &order) {
            let f = &self.p.funcs[i];
            self.err("OP104", format!("`{}` ends up calling itself. Recursion is not supported.", f.name), f.s).help = Some("Use a loop over a list.".into());
        }
    }

    // ---- scopes and effects -------------------------------------------------

    fn find(&self, n: &str) -> Option<&Var> {
        self.names.find(n)
    }
    pub fn declare(&mut self, name: &'p str, s: Span, ty: Ty, var: bool) -> String {
        // A condition of rows with a name is checked in the queries that use it. What
        // came after that condition is not in its way.
        let copied = self.copied.iter().find(|c| (c.0..c.1).contains(&s.0));
        if self.find(name).is_some_and(|v| copied.is_none_or(|c| v.at < c.1)) {
            self.err("OP102", format!("`{name}` already exists here. Pick a different name."), s);
        }
        if ["db", "settings"].contains(&name) || self.built_in(name) {
            self.err("OP102", format!("`{name}` is built in. Pick a different name."), s);
        }
        if self.by_service.contains_key(name) {
            self.err("OP102", format!("`{name}` is a service here. Pick a different name."), s);
        } else if self.by_program.contains_key(name) {
            self.err("OP102", format!("`{name}` is a program here. Pick a different name."), s);
        }
        let code = format!("v_{name}");
        self.names.add(name, Var { ty, code: code.clone(), var, token: false, number: None, made: false, known: false, seen: None, rows: false, at: s.0 });
        code
    }
    /// Whether this is what stands before the functions of one kind, like `mail`. In
    /// a program without jobs, `jobs` can be a list of vacancies.
    fn built_in(&self, name: &str) -> bool {
        NAMESPACES.contains(&name) && (name != "jobs" || self.p.funcs.iter().any(|f| f.job.is_some()))
    }
    /// The whole number that `e` always is.
    pub fn always(&self, e: &Expr) -> Option<i64> {
        match self.number_of(e)? {
            Number::Whole(n) => Some(n),
            Number::Part(..) => None,
        }
    }
    /// The number that `e` is, if the program itself has it: `60 * 60`, or a name
    /// that always stands for that.
    fn number_of(&self, e: &Expr) -> Option<Number> {
        use Number::*;
        Some(match &e.k {
            E::Int(n) => Whole(*n),
            E::Float(n) => Part(n.parse().ok()?, n.split_once('.').and_then(|(whole, part)| Some((format!("{whole}{part}").parse().ok()?, u32::try_from(part.len()).ok()?)))),
            E::Name(n) => return self.find(n)?.number,
            E::Neg(x) => match self.number_of(x)? {
                Whole(n) => Whole(n.checked_neg()?),
                Part(n, exact) => Part(-n, exact.map(|(n, places)| (-n, places))),
            },
            E::Bin(op @ (Op::Add | Op::Sub | Op::Mul), a, b) => match (self.number_of(a)?, self.number_of(b)?) {
                (Whole(a), Whole(b)) => Whole(match op {
                    Op::Add => a.checked_add(b)?,
                    Op::Sub => a.checked_sub(b)?,
                    _ => a.checked_mul(b)?,
                }),
                (a, b) => {
                    let [(a, x), (b, y)] = [a, b].map(|n| match n { Whole(n) => (n as f64, Some((i128::from(n), 0))), Part(n, exact) => (n, exact) });
                    let ((x, d), (y, e)) = (x?, y?);
                    let both = |to: u32, n: i128, has: u32| n.checked_mul(10i128.checked_pow(to - has)?);
                    let (float, exact) = match op {
                        Op::Add => (a + b, (both(d.max(e), x, d)?.checked_add(both(d.max(e), y, e)?)?, d.max(e))),
                        Op::Sub => (a - b, (both(d.max(e), x, d)?.checked_sub(both(d.max(e), y, e)?)?, d.max(e))),
                        _ => (a * b, (x.checked_mul(y)?, d + e)),
                    };
                    // What only one of the two takes for a zero, can be one.
                    if (float == 0.0) != (exact.0 == 0) {
                        return None;
                    }
                    Part(float, Some(exact))
                }
            },
            _ => return None,
        })
    }
    pub fn scoped<X>(&mut self, f: impl FnOnce(&mut Self) -> X) -> X {
        self.names.enter();
        let r = f(self);
        self.names.leave();
        r
    }

    /// `f` is the name of the function that declares them.
    fn check_effects(&mut self, uses: &'p Uses, what: &str, f: Option<&'p str>) {
        let (used, called, meant) = (std::mem::take(&mut self.used), std::mem::take(&mut self.called), std::mem::take(&mut self.meant));
        self.copied.clear();
        if let Some(f) = f {
            self.calls.insert(f, called.clone());
        }
        for (n, s) in &uses.names {
            if !EFFECTS.contains(&n.as_str()) {
                let known: Vec<_> = EFFECTS.iter().map(|e| e.to_string()).collect();
                self.unknown("OP201", "effect", n, *s, &known);
                return;
            }
        }
        let has = |e: &str| uses.names.iter().any(|(n, _)| n == e);
        let want = used.keys().copied().collect::<Vec<_>>().join(", ");
        for (e, s) in used.iter().filter(|(e, _)| !has(e)) {
            if f.is_none() && *e == "programs" {
                self.only_a_job(*s);
                continue;
            }
            let d = self.err("OP202", format!("This uses `{e}`, which {what} does not declare."), *s);
            d.help = Some(format!("Declare `uses {want}`."));
            if let Some(f) = f {
                self.lacks.entry(f).or_default().push(e);
            }
        }
        if uses.names.iter().any(|(n, _)| !used.contains_key(n.as_str())) {
            self.spare.push(Spare { what: what.into(), uses, used: used.into_keys().chain(meant).collect(), called });
        }
    }
    /// What nothing needs. When a function needs something and does not say so,
    /// whoever calls it needs that too.
    fn unneeded(&mut self) {
        for Spare { what, uses, mut used, called } in std::mem::take(&mut self.spare) {
            let (mut next, mut seen) = (called.into_iter().collect::<Vec<_>>(), HashSet::new());
            while let Some(f) = next.pop().filter(|_| !self.lacks.is_empty()) {
                if seen.insert(f) {
                    used.extend(self.lacks.get(f).into_iter().flatten());
                    next.extend(self.calls.get(f).into_iter().flatten());
                }
            }
            // Only takes away. What a part of the program can touch does not grow
            // without someone deciding that.
            let (kept, extra): (Vec<_>, Vec<_>) = uses.names.iter().partition(|(n, _)| used.contains(n.as_str()));
            let kept = kept.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(", ");
            for (e, s) in extra {
                let d = self.err("OP203", format!("{what} declares `{e}` but never uses it."), *s);
                d.help = Some("Declare only what is needed.".into());
                d.edit = Some((uses.s, if kept.is_empty() { String::new() } else { format!("uses {kept}") }));
            }
        }
    }

    // ---- statements ---------------------------------------------------------

    fn block(&mut self, b: &'p [Stmt]) -> String {
        self.scoped(|g| b.iter().map(|s| g.stmt(s)).collect())
    }
    fn returns(b: &[Stmt]) -> bool {
        b.iter().any(|s| match s {
            Stmt::Return(..) => true,
            Stmt::If(all, no) => all.iter().all(|(_, yes)| Self::returns(yes)) && Self::returns(no),
            _ => false,
        })
    }

    /// Checks what a name will stand for, in a loop or an `if let`. Also says
    /// whether a token went into that, because then the name is as good as one.
    fn source<X>(&mut self, f: impl FnOnce(&mut Self) -> X) -> (X, bool) {
        let before = self.sending.as_mut().is_some_and(|to| std::mem::take(&mut to.token));
        let out = f(self);
        let Some(to) = &mut self.sending else { return (out, false) };
        let token = to.token;
        to.token |= before;
        (out, token)
    }
    /// Checks `c`, then runs `yes` with any `if let` name in scope.
    fn cond<X>(&mut self, c: &'p Cond, yes: impl FnOnce(&mut Self) -> X) -> (String, X) {
        match c {
            Cond::If(e) => {
                let c = self.want(e, &Ty::Bool);
                let y = self.scoped(yes);
                (format!("if {c}"), y)
            }
            Cond::Let(n, s, e) => {
                self.too_late(e, "`if let`");
                let ((t, c), token) = self.source(|g| g.expr(e, None));
                let inner = match t {
                    Ty::Opt(t) if *t != Ty::Never => *t,
                    Ty::Err => Ty::Err,
                    t => {
                        self.err("OP105", format!("`if let` needs an optional, this is {}.", show(&t)), e.s);
                        Ty::Err
                    }
                };
                let (known, seen) = (self.known_id(e), self.given(e));
                self.scoped(|g| {
                    let v = g.declare(n, *s, inner, false);
                    let new = g.names.newest();
                    (new.token, new.made, new.known, new.seen) = (token, adds(e), known, seen);
                    let y = yes(g);
                    (format!("if let Some({v}) = {c}"), y)
                })
            }
        }
    }

    /// What each turn of a loop gives, whether a token is in it, and the Rust
    /// iterator that gives it.
    fn iter(&mut self, l: &'p Loop) -> ((Vec<Ty>, bool), String) {
        let ((each, code), token) = self.source(|g| g.each_turn(l));
        ((each, token), code)
    }
    fn each_turn(&mut self, l: &'p Loop) -> (Vec<Ty>, String) {
        let over = &l.over;
        let range = match &over.k {
            E::Call(c, a) if matches!(&c.k, E::Name(n) if n == "range") => Some(a),
            _ => None,
        };
        let (each, code) = if let Some(a) = range {
            let a = self.args("range", &[Ty::Int, Ty::Int], a, over.s).unwrap_or(vec![String::new(); 2]);
            (vec![Ty::Int], format!("({}..{})", a[0], a[1]))
        } else {
            let (t, c) = self.expr(over, None);
            self.clear(&t, over.s);
            let each = match t {
                Ty::List(t) => vec![*t],
                Ty::Map(k, v) => vec![*k, *v],
                t => {
                    if t != Ty::Err {
                        self.err("OP105", format!("A loop needs a list or a lookup table, this is {}.", show(&t)), over.s);
                    }
                    vec![Ty::Err; l.names.len()]
                }
            };
            (each, format!("({c}).iter().copied()"))
        };
        if each.len() == l.names.len() {
            return (each, code);
        }
        if each.len() == 1 {
            self.err("OP105", "A list gives one value in each turn.", l.names[1].1).help = Some("To count along, use `for i in range(0, list.len())` and `list.get(i)`.".into());
        } else {
            self.err("OP105", "A lookup table gives two values in each turn.", l.names[0].1).help = Some("Write `for key, value in table`, or loop over `table.keys()` or `table.values()`.".into());
        }
        (vec![Ty::Err; l.names.len()], code)
    }
    /// Checks `f` with the names of the loop in scope. Also gives the pattern
    /// for them.
    fn looped<X>(&mut self, l: &'p Loop, (each, token): (Vec<Ty>, bool), f: impl FnOnce(&mut Self) -> X) -> (String, X) {
        self.loops += 1;
        let known = self.known_id(&l.over);
        let r = self.scoped(|g| {
            let names: Vec<_> = l.names.iter().zip(each).map(|((n, s), t)| {
                let v = g.declare(n, *s, t, false);
                (g.names.newest().token, g.names.newest().known) = (token, known);
                v
            }).collect();
            let names = if let [n] = &names[..] { n.clone() } else { format!("({})", names.join(", ")) };
            (names, f(g))
        });
        self.loops -= 1;
        r
    }
    /// The same for loops inside each other. Gives the Rust that opens them.
    fn nested<X>(&mut self, all: &'p [Loop], f: impl FnOnce(&mut Self) -> X) -> (String, X) {
        let Some((l, rest)) = all.split_first() else { return (String::new(), f(self)) };
        let (each, it) = self.iter(l);
        let (names, (inner, x)) = self.looped(l, each, |g| g.nested(rest, f));
        (format!("for {names} in {it} {{ cx.tick(); {inner}"), x)
    }
    /// Refuses a value whose type nothing around it settles.
    fn clear(&mut self, t: &Ty, s: Span) -> bool {
        let ok = !unclear(t);
        if !ok {
            self.err("OP105", "The type is not clear from this value.", s).help = Some("Give it a name with a type first, for example `let x: [Int] = []`.".into());
        }
        ok
    }

    fn stmt(&mut self, s: &'p Stmt) -> String {
        let at = match s {
            Stmt::Let { s, .. } | Stmt::Rows(_, s, ..) | Stmt::Set(_, s, _) | Stmt::Return(s, _) => s.0,
            Stmt::If(all, _) => all.first().map_or(0, |c| c.0.value().s.0),
            Stmt::For(l, _) => l.over.s.0,
            Stmt::Ex(e) => e.s.0,
        };
        self.from = at;
        lines::from(at) + &self.stmt_code(s)
    }
    fn stmt_code(&mut self, s: &'p Stmt) -> String {
        match s {
            Stmt::Let { name, s, ty, e, var } => {
                let (mut t, c) = match ty {
                    Some(t) => {
                        let t = self.resolve(t, *s);
                        let c = self.want(e, &t);
                        (t, c)
                    }
                    None => self.expr(e, None),
                };
                if t == Ty::Unit {
                    self.err("OP105", "This does not produce a value.", e.s);
                } else if unclear(&t) {
                    let like = match t {
                        Ty::List(_) => "[Int] = []",
                        Ty::Map(..) => "Map<Text, Int> = {}",
                        _ => "Text? = none",
                    };
                    self.err("OP105", "The type is not clear from this value.", e.s).help = Some(format!("Add one, for example `let {name}: {like}`."));
                    t = Ty::Err;
                }
                let number = if *var { None } else { self.number_of(e) };
                let known = !*var && self.known_id(e);
                let seen = if *var { None } else { self.given(e) };
                let (r, v) = (rust(&t), self.declare(name, *s, t, *var));
                let new = self.names.newest();
                (new.number, new.known, new.seen) = (number, known, seen);
                new.made = !*var && adds(e);
                format!("let {}{v}: {r} = {c};\n", if *var { "mut " } else { "" })
            }
            Stmt::Rows(name, s, when, idle) => {
                if *idle {
                    self.meant.extend(["db.read", "db.write"]);
                }
                self.copied.extend(when.iter().map(|w| w.s));
                // The condition is checked in each query. What can change would not
                // be the same in all of them.
                let mut loose = vec![];
                when.iter().for_each(|e| crate::walk::expr(e, &mut |e| loose.extend(if let E::Name(n) = &e.k { Some((n, e.s)) } else { None })));
                for (n, at) in loose {
                    if self.find(n).is_some_and(|v| v.var) {
                        self.err("OP401", format!("`{n}` can change before a query uses `{name}`."), at).help = Some("Give the value that it has here a name of its own, with `let`.".into());
                    }
                }
                self.declare(name, *s, Ty::Err, false);
                self.names.newest().rows = true;
                String::new()
            }
            Stmt::Set(n, s, e) => match self.find(n).cloned() {
                None => {
                    self.missing_name(n, *s);
                    String::new()
                }
                Some(v) => {
                    if !v.var {
                        self.err("OP106", format!("`{n}` cannot change. Declare it with `var` to assign to it."), *s);
                    }
                    let c = self.want(e, &v.ty);
                    format!("{} = {c};\n", v.code)
                }
            },
            Stmt::If(all, no) => {
                let mut out = String::new();
                for (i, (c, yes)) in all.iter().enumerate() {
                    let (open, y) = self.cond(c, |g| g.block(yes));
                    _ = write!(out, "{} {{\n{y}}} else ", later(i, c, open));
                }
                out + &format!("{{\n{}}}\n", self.block(no))
            }
            Stmt::For(l, body) => {
                let (each, it) = self.iter(l);
                let (v, b) = self.looped(l, each, |g| g.block(body));
                format!("for {v} in {it} {{ cx.tick();\n{b}}}\n")
            }
            Stmt::Return(_, e) if self.ret == Ret::Job => self.job_ends(e.as_ref()),
            Stmt::Return(s, e) => {
                let (want, wrap) = match &self.ret {
                    Ret::Route => (Ty::Reply, true),
                    Ret::Func { ty, awaits } => (ty.clone(), *awaits),
                    Ret::Job | Ret::Test => (Ty::Err, false),
                };
                let later = |e: &Expr| matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Name(n) if n == "try_later"));
                let c = match e {
                    // That says what to do about it.
                    Some(e) if later(e) => self.expr(e, None).1,
                    Some(e) if want == Ty::Unit => {
                        self.err("OP105", "This function returns nothing.", e.s).help = Some("Add `-> Type` to the function.".into());
                        String::new()
                    }
                    Some(e) => self.want(e, &want),
                    None => {
                        if want != Ty::Unit {
                            self.err("OP105", format!("Return a value of type {}.", show(&want)), *s);
                        }
                        "()".into()
                    }
                };
                if wrap { format!("return Ok({c});\n") } else { format!("return {c};\n") }
            }
            Stmt::Ex(e) => {
                self.unused = matches!(e.k, E::Db(..));
                let (t, c) = self.expr(e, None);
                let ignored = match (&e.k, &t) {
                    // `x?` alone is a guard: stop here if there is nothing.
                    (_, Ty::Unit | Ty::Err) | (E::Try(_), _) => None,
                    (E::Db(op, _), Ty::Opt(_)) if op == "insert" => {
                        Some("This can fail because a unique value may already be taken. Handle it with `if let`.")
                    }
                    (E::Db(op, _), _) if ["insert", "update", "delete"].contains(&op.as_str()) => None,
                    // Whether a mail was left out only matters to some.
                    (E::Call(f, _), Ty::Bool) if matches!(&f.k, E::Field(b, m, _) if m == "send" && matches!(&b.k, E::Name(n) if n == "mail")) => None,
                    _ => Some("This value is not used."),
                };
                if let Some(m) = ignored {
                    let test = self.ret == Ret::Test;
                    let d = self.err("OP107", m, e.s);
                    if test && m.starts_with("This can fail") {
                        d.help = Some("Or end it with a `?`, like `db.insert(...)?`. Then all of it stops here when that happens.".into());
                    }
                }
                format!("let _ = {c};\n")
            }
        }
    }

    // ---- expressions --------------------------------------------------------

    /// Turns a parsed type into a checked one.
    fn resolve(&mut self, t: &Ty, s: Span) -> Ty {
        self.check_type(t, s);
        t.clone()
    }
    fn missing_name(&mut self, n: &str, s: Span) {
        if ["null", "nil", "undefined", "None", "null_"].contains(&n) {
            let d = self.err("OP101", format!("Write `none`, not `{n}`."), s);
            d.edit = Some((s, "none".into()));
            return;
        }
        let known = self.others(self.names.all.iter().map(|v| v.0));
        let func = self.by_func.contains_key(n);
        if n == "settings" || ["env", "process", "config", "secrets"].contains(&n) && !func && closest(n, &known).is_none() {
            let help = match self.p.settings.first() {
                Some(c) if n == "settings" => format!("Read one of them, like `settings.{}`.", c.name),
                _ => "What the server says is declared at the top level, like `settings { shop_name: Text }`, and read as `settings.shop_name`.".into(),
            };
            self.err("OP101", format!("`{n}` is not a value."), s).help = Some(help);
            return;
        }
        let kind = if let Some(all) = self.p.choices(n) {
            Some(("an enum", format!("Write one of its choices, like `{n}.{}`, or `{n}.all()` for a list of them.", all.first().map_or("Name", |v| &v.name))))
        } else if self.by_func.get(n).is_some_and(|f| f.job.is_some()) {
            Some(("a job", format!("Start it: `jobs.start({n}(...))`.")))
        } else if func {
            Some(("a function", format!("Call it: `{n}(...)`.")))
        } else {
            self.table(n).map(|t| match t.stored {
                true => ("a table", format!("Load its rows, for example with `db.all({n} ... limit 100)`.")),
                false => ("a type", format!("Make one with `{n} {{ ... }}`.")),
            })
        };
        if let Some((what, help)) = kind {
            self.err("OP101", format!("`{n}` is {what}, not a value."), s).help = Some(help);
            return;
        }
        self.unknown("OP101", "name", n, s, &known);
    }

    pub fn want(&mut self, e: &'p Expr, t: &Ty) -> String {
        let (got, c) = self.expr(e, Some(t));
        self.suit(e, got, c, t)
    }
    /// Makes the value of `e` fit, and says why it may be `none` if it divides.
    pub(crate) fn suit(&mut self, e: &Expr, got: Ty, c: String, t: &Ty) -> String {
        let (n, divided) = (self.diags.len(), matches!(got, Ty::Opt(_)) && divides(e));
        let known = literal(e).filter(|_| got == Ty::Text && *bare(t) == Ty::Email);
        let (got, c) = self.person(e, (got, c), Some(t));
        let c = self.fit(got, c, t, e.s);
        if let Some(d) = self.diags.get_mut(n) {
            if divided {
                d.help = Some(maybe(e));
            } else if let Some(address) = known {
                let small: String = parse::small(address).collect();
                let like = if parse::email(&small) { &small } else { "ann@example.com" };
                let how = if self.ret == Ret::Test { format!("Write an address, like {like:?}.") } else { format!("An address that the program knows is a setting: `settings {{ office: Email = {like:?} }}`. Here that is `settings.office`.") };
                d.help = Some(address::other_letters(address).map_or(how, String::from));
            }
        }
        c
    }
    /// A test makes up its people, so there an address is written in place.
    fn person(&self, e: &Expr, (got, c): Typed, t: Option<&Ty>) -> Typed {
        let fits = || literal(e).is_none_or(|a| parse::email(&parse::small(a).collect::<String>()));
        if self.ret == Ret::Test && got == Ty::Text && t.map(bare) == Some(&Ty::Email) && fits() {
            return (Ty::Email, format!("rt::in_email(cx.arena, {c})?"));
        }
        (got, c)
    }
    /// Whether a value of the type `got` can stand where `t` is expected.
    fn fits(&mut self, got: &Ty, t: &Ty) -> bool {
        self.quiet(|g| {
            let n = g.diags.len();
            g.fit(got.clone(), String::new(), t, (0, 0));
            g.diags.len() == n
        })
    }
    /// The type for several values that belong together. If they only agree with
    /// each other, and not with `want`, it is up to the place they are in.
    fn whole(&mut self, all: &[&Ty], want: Option<&Ty>) -> Ty {
        let own = all.iter().fold(Ty::Never, |t, u| common(&t, u));
        match want {
            Some(w) if all.iter().all(|t| self.fits(t, w)) || !all.iter().all(|t| self.fits(t, &own)) => w.clone(),
            _ => own,
        }
    }
    pub fn fit(&mut self, got: Ty, c: String, t: &Ty, s: Span) -> String {
        match (&got, t) {
            (a, b) if also(a, b) => c,
            (Ty::Err, _) | (_, Ty::Err) => c,
            (Ty::Opt(n), Ty::Opt(_)) if **n == Ty::Never => c,
            (Ty::Opt(n), Ty::Opt(t)) if common(n, t) == **t => format!("({c}).map(|v| {})", self.fit((**n).clone(), "v".into(), t, s)),
            // Rust has to know what `[]` is a list of.
            (Ty::List(n), Ty::List(_)) if **n == Ty::Never => format!("({c} as {})", rust(t)),
            (Ty::Map(k, _), Ty::Map(..)) if **k == Ty::Never => c,
            (Ty::Decimal(n), Ty::Decimal(m)) if n < m => format!("({c}).to::<{m}>()"),
            (g, Ty::Opt(t)) if !matches!(g, Ty::Opt(_)) => format!("Some({})", self.fit(got, c, t, s)),
            (Ty::Token, Ty::Text) if self.sends_token() => c,
            _ => {
                let d = self.err("OP105", format!("Expected {}, found {}.", show(t), show(&got)), s);
                d.help = match (&got, t) {
                    (Ty::Opt(g), t) if **g == *t => Some("Use `if let`, `?` or `?? default` to handle `none`.".into()),
                    (Ty::Token, _) => Some(ONLY_SENT.into()),
                    (Ty::Secret, _) => Some("A Secret can only go to `password.hash`, `auth.login` or `key.equals`.".into()),
                    (Ty::SecretKey, _) => Some("A key can only sign and check, with `key.sign(...)`, `key.verify(...)` and `key.equals(...)`, or go into a header of a `service` or of a call to one.".into()),
                    (Ty::PrivateKey, _) => Some("A private key can only sign, with `key.token({\"iss\": \"my app\"}, 9)`.".into()),
                    (Ty::Upload | Ty::Image, Ty::File) => Some("It becomes a File when it is saved in a column: `db.insert(Photo { file: form.picture })`.".into()),
                    (Ty::Upload, Ty::Image) => Some("Declare it as `Image` where it comes in, like `form { picture: Image max 5000000 }`. Then it is checked.".into()),
                    (_, Ty::SecretKey) => Some("Only the server knows a key. Declare it in `settings { link_key: SecretKey }`.".into()),
                    (_, Ty::PrivateKey) => Some("Only the server knows a key. Declare it in `settings { app_key: PrivateKey }`.".into()),
                    (Ty::Text, Ty::Secret) => Some("Declare it as `Secret` where it comes in, like `form { key: Secret }`. Then it cannot be shown or logged. In a header, that is `request.bearer()`, for `Authorization: Bearer ...`.".into()),
                    (Ty::Text, Ty::Html) => Some("Put the text in an element, like `<p>{text}</p>`.".into()),
                    (Ty::Text | Ty::Html, Ty::Xml) => Some("Write the elements inside `xml(...)`, or in a function that returns Xml.".into()),
                    (Ty::Xml, Ty::Reply) => Some("Use `xml(...)`.".into()),
                    (Ty::Xml, Ty::Html) => Some("Elements inside `xml(...)` are XML. Make the page in a function that returns Html.".into()),
                    (Ty::Text, Ty::Email) => Some("Declare it as `Email` where it comes in, like `form { email: Email }`. Then it is checked, and in lower case.".into()),
                    (Ty::List(g), Ty::List(t)) if **g == Ty::Text && **t == Ty::Email => Some("Declare them as Email where they come in, like `form { to: [Email] max 50 }`. Then each of them is checked, and in lower case.".into()),
                    (Ty::Text, Ty::Url) => Some("Use `url.to(\"/notes/{id}\")` for a page of this site, or `url.parse(text)`, which returns `Url?`.".into()),
                    (Ty::Html, Ty::Reply) => Some("Use `page(title, html)`.".into()),
                    (Ty::Row(u), Ty::SignedIn) if u == "User" => Some("Only the user from the route's `access` line is SignedIn, and whoever `auth.redeem` gives.".into()),
                    (Ty::Int | Ty::Decimal(_), Ty::Float) => Some("Use `.to_float()`.".into()),
                    (Ty::Decimal(_), Ty::Decimal(n)) => Some(format!("Say that it may be rounded: `.round({n})`.")),
                    (Ty::Int | Ty::Float, Ty::Decimal(n)) => Some(format!("Use `.to_decimal({n})`.")),
                    (Ty::Decimal(0), Ty::Int) => Some("Use `.to_int()`.".into()),
                    (Ty::Decimal(_), Ty::Int) => Some("Round it first: `.round(0).to_int()`.".into()),
                    (Ty::Text, Ty::Date) => Some("Use `date(\"2026-01-31\")` for a fixed day, or `text.to_date()`, which returns `Date?`.".into()),
                    (Ty::Text, Ty::TimeOfDay) => Some("Use `time_of_day(\"14:30\")` for a fixed time, or `text.to_time_of_day()`, which returns `TimeOfDay?`.".into()),
                    (Ty::Text, Ty::Zone) => Some("Use `zone(\"Europe/Paris\")`, or let people choose: `time.zones()` has all of them.".into()),
                    (Ty::Text, Ty::Language) => Some("Use `language(\"nl\")` for a fixed one, or `text.to_language()`, which returns `Language?`.".into()),
                    (Ty::Url, Ty::Text) => Some("Use `.full()` for the whole address.".into()),
                    (g, Ty::Text) if plain(g) => Some("Put it in a string: `\"{value}\"`.".into()),
                    _ => None,
                };
                c
            }
        }
    }
    /// Checks values that something around them has no use for. Without this, the
    /// effects in there would look as if they were not needed.
    fn visit(&mut self, a: &'p [Expr]) {
        a.iter().for_each(|e| drop(self.expr(e, None)));
    }
    fn args(&mut self, name: &str, sig: &[Ty], a: &'p [Expr], s: Span) -> Option<Vec<String>> {
        if a.len() != sig.len() {
            let want: Vec<_> = sig.iter().map(show).collect();
            self.err("OP105", format!("`{name}` takes ({}), found {} values.", want.join(", "), a.len()), s);
            self.visit(a);
            return None;
        }
        Some(a.iter().zip(sig).map(|(e, t)| self.want(e, t)).collect())
    }

    fn text(&mut self, parts: &'p [Part]) -> String {
        match parts {
            [] => return "\"\"".into(),
            [Part::Lit(s)] => return format!("{s:?}"),
            _ => {}
        }
        let o = self.tmp();
        let mut c = format!("{{ let mut {o} = cx.buf();");
        for p in parts {
            match p {
                Part::Lit(s) => _ = write!(c, " {o}.push_str({s:?});"),
                Part::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    self.printable(&t, e.s, "text");
                    _ = write!(c, " {{ let t = {v}; Put::text(&t, &mut {o}); }}");
                }
            }
        }
        c + &format!(" rt::done({o}) }}")
    }
    fn printable(&mut self, t: &Ty, s: Span, place: &str) -> bool {
        let (code, help) = match t {
            Ty::Err => return true,
            Ty::Bool => ("OP105", "Use `if` to choose what to show."),
            t if plain(t) => return true,
            Ty::Token if self.sends_token() => return true,
            Ty::Token => ("OP302", ONLY_SENT),
            t if hidden(t) => ("OP302", "Secrets can never be shown, logged or sent."),
            Ty::Opt(of) => {
                // What stands in for nothing has to be of the same type.
                let other = match &**of {
                    Ty::Text => Some("\"\"".to_string()),
                    Ty::Int | Ty::Decimal(_) => Some("0".into()),
                    Ty::Float => Some("0.0".into()),
                    _ => None,
                };
                let help = match (other, &**of) {
                    (Some(o), _) => format!("Give it a default with `?? {o}`, or use `if let`."),
                    // With `if let` alone, there would be a next problem.
                    (_, Ty::Bool) => "Use `if` to choose what to show, like `if x ?? false { \"yes\" } else { \"no\" }`.".into(),
                    _ if place == "a page" || place == "XML" => "Use `if let`, which leaves it out when there is none.".into(),
                    _ => {
                        let it = self.src.get(s.0..s.1).filter(|t| t.len() < 40 && !t.contains(['"', '\n'])).unwrap_or("...");
                        format!("Say what to write when there is none: `if let x = {it} {{ \"{{x}}\" }} else {{ \"\" }}`.")
                    }
                };
                self.err("OP105", format!("{} cannot be written into {place}.", show(t)), s).help = Some(help);
                return false;
            }
            Ty::Time => ("OP105", "Use `.date_in(zone)` and `.time_in(zone)`, or `.date()` and `.iso()` for UTC."),
            Ty::Url => ("OP105", "A Url goes in an attribute, like `href={link}`. As text, use `.full()`."),
            Ty::Xml => ("OP105", "Xml only goes inside other Xml."),
            Ty::List(_) => ("OP105", "Use `for`, or `.join(\", \")` on a list of text."),
            Ty::Map(..) => ("OP105", "Use `for key, value in table`, or `table.get(key)`."),
            Ty::File => ("OP105", "Make a route that returns `file(photo.file)`, and link to that: `<img src=\"/photos/{photo.id}/file\" alt=\"\">`."),
            Ty::Upload | Ty::Image => ("OP105", "It has a `.name()`, a `.kind()` and a `.size()`."),
            Ty::HttpAnswer => ("OP105", "Use `.text()`, or `.read(Type)` for JSON."),
            Ty::Ended => ("OP105", "Use `.why()`, which says it in a few words."),
            _ => ("OP105", "Show one of its fields instead."),
        };
        self.err(code, format!("{} cannot be written into {place}.", show(t)), s).help = Some(help.into());
        false
    }

    /// Whether a token can be written here. Then it is.
    fn sends_token(&mut self) -> bool {
        self.sending.as_mut().map(|to| to.token = true).is_some()
    }
    /// Checks what goes into a mail. Whoever sends a token back from there got that
    /// message. Text with a token in it could still be kept by something else in the
    /// same place.
    fn sends<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.sending.replace(Sending::default());
        let out = f(self);
        if let Some(Sending { token: true, keeps: Some(s) }) = std::mem::replace(&mut self.sending, before) {
            self.err("OP302", "This could keep the token that goes out here.", s).help = Some("Do it before or after, with `let`.".into());
        }
        out
    }

    /// The type of an expression, and Rust for it. `want` is what its place asks
    /// for. That decides what kind of number `5` is, but `fit` has to check it.
    pub fn expr(&mut self, e: &'p Expr, want: Option<&Ty>) -> Typed {
        let none = |_: &mut Self| (Ty::Err, String::new());
        let want = want.filter(|w| !unclear(w) && **w != Ty::Err);
        match &e.k {
            E::Int(_) | E::Float(_) => self.number(e, want),
            E::Bool(b) => (Ty::Bool, b.to_string()),
            E::None => (opt(Ty::Never), "None".into()),
            E::Str(parts) => (Ty::Text, self.text(parts)),
            E::Name(n) => match self.find(n).cloned() {
                Some(v) => {
                    if v.token && !self.sends_token() {
                        self.err("OP302", format!("There is a token in `{n}`."), e.s).help = Some(ONLY_SENT.into());
                    }
                    if v.rows {
                        self.meant.insert("db.read");
                        self.err("OP401", format!("`{n}` only says which rows, and has none of them."), e.s).help = Some(format!("Load them first, for example with `db.all({n} limit 100)`."));
                    }
                    (v.ty, v.code)
                }
                None => {
                    self.missing_name(n, e.s);
                    none(self)
                }
            },
            E::Col(n) => match (self.account.clone(), self.table("User")) {
                (Some(account), Some(t)) => (self.column(t, n, e.s), format!("{account}.c_{n}{}", loads::of("User"))),
                _ => {
                    self.err("OP401", format!("`.{n}` only means something inside a database query."), e.s);
                    none(self)
                }
            },
            E::Field(b, n, s) => self.field(b, n, *s),
            E::Call(c, a) => self.call(c, a, e.s),
            E::Try(x) => {
                let (t, c) = self.expr(x, None);
                if !self.clear(&t, x.s) {
                    return none(self);
                }
                let Ty::Opt(t) = t else {
                    if t != Ty::Err {
                        self.err("OP105", format!("`?` needs an optional, this is {}.", show(&t)), x.s);
                    }
                    return none(self);
                };
                if self.ret == Ret::Job && self.answered == Some(x.s) {
                    self.err("OP105", "This ends the job for good when the service does not answer.", e.s).help =
                        Some("Let it run again: `if let made = answer.read(Made) { ... return }`, and after that `return try_later(\"no answer\")`.".into());
                }
                let bail = match &self.ret {
                    Ret::Route | Ret::Job => "return Err(Stop::NotFound)",
                    Ret::Test if adds(x) => "return Err(Stop::Conflict)",
                    Ret::Test => "return Err(rt::nothing())",
                    Ret::Func { ty: Ty::Opt(_), awaits: true } => "return Ok(None)",
                    Ret::Func { ty: Ty::Opt(_), awaits: false } => "return None",
                    _ => {
                        self.err("OP105", "`?` works in a route, a job or a test, or in a function that returns an optional.", e.s);
                        ""
                    }
                };
                (*t, format!("(match {c} {{ Some(v) => v, None => {bail} }})"))
            }
            E::Neg(x) => {
                // Where it may be `none`, a number is still just a number.
                let (t, c) = self.expr(x, want.map(bare));
                if !matches!(t, Ty::Int | Ty::Float | Ty::Decimal(_) | Ty::Err) {
                    self.err("OP105", format!("Cannot negate {}.", show(&t)), e.s).help = matches!(t, Ty::Opt(_)).then(|| maybe(x));
                }
                (t, format!("(-{c})"))
            }
            E::Not(x) => (Ty::Bool, format!("(!{})", self.want(x, &Ty::Bool))),
            E::Bin(op, a, b) => self.bin(*op, a, b, want, e.s),
            E::Rec(n, fields) => self.record(n, fields, e.s),
            E::List(all) => {
                let item = if let Some(Ty::List(t)) = want.map(bare) { Some(&**t) } else { None };
                let (t, codes) = self.alike(&all.iter().collect::<Vec<_>>(), item, |g, e, _, t| {
                    let got = g.expr(e, t);
                    g.person(e, got, t)
                });
                let code = if all.is_empty() { "&[]".into() } else { format!("(&*cx.arena.alloc_slice_copy(&[{}]))", codes.join(", ")) };
                (list(if all.is_empty() { Ty::Never } else { t }), code)
            }
            E::Map(all) => self.map(all, want),
            E::Comp(c) => self.comp(c, want),
            E::Holds(all, c) => self.whether(*all, c),
            E::If(all, no) => {
                let mut opens = vec![String::new(); all.len()];
                let values: Vec<_> = all.iter().map(|a| &a.1).chain([&**no]).collect();
                let (t, codes) = self.alike(&values, want, |g, e, n, t| {
                    let Some((c, _)) = all.get(n) else { return g.expr(e, t) };
                    let (open, found) = g.cond(c, |g| g.expr(e, t));
                    opens[n] = open;
                    found
                });
                let turns: String = opens.iter().zip(&codes).map(|(open, code)| format!("{open} {{ {code} }} else ")).collect();
                (t, format!("({turns}{{ {} }})", codes[all.len()]))
            }
            E::Match(on, arms) => self.matches(on, arms, want, e.s),
            E::Html(nodes) | E::Xml(nodes) => {
                let o = self.tmp();
                let (mut c, mut lit) = (String::new(), String::new());
                let xml = matches!(e.k, E::Xml(_));
                if !xml {
                    let mut wrong = vec![];
                    twins(nodes, false, &mut vec![], &mut wrong);
                    for (id, s, turns) in wrong {
                        let why = if turns { "and this is there once for each turn of the `for`" } else { "and this page has two of them" };
                        self.err("OP507", format!("A `live` part is found by its `id`, {why}."), s).help = Some(if turns { format!("Give each its own, like `id=\"{id}-{{item.id}}\"`.") } else { "Give one of them another `id`.".into() });
                    }
                }
                let (old, from) = (std::mem::replace(&mut self.xml, xml), self.from);
                self.nodes(nodes, &o, &mut c, &mut lit);
                (self.xml, self.from) = (old, from);
                flush(&o, &mut c, &mut lit);
                let t = if xml { Ty::Xml } else { Ty::Html };
                let code = format!("{{ let mut {o} = cx.buf(); {c} {t:?}(rt::done({o})){} }}", lines::from(from));
                (t, code)
            }
            E::Db(op, q) => self.db(op, q, e.s),
        }
    }

    /// A number written in code. Where a Decimal is expected, it is one.
    fn number(&mut self, e: &Expr, want: Option<&Ty>) -> Typed {
        let text = match &e.k {
            E::Int(n) => n.to_string(),
            E::Float(n) => n.clone(),
            _ => unreachable!(),
        };
        match (want.map(bare), &e.k) {
            (Some(Ty::Decimal(places)), _) => match parse::decimal(&text, *places) {
                Ok(n) => (Ty::Decimal(*places), format!("Decimal::<{places}>({n})")),
                Err(why) => {
                    self.err("OP105", format!("This number {why}."), e.s);
                    (Ty::Err, String::new())
                }
            },
            (_, E::Int(_)) => (Ty::Int, format!("{text}i64")),
            _ => (Ty::Float, format!("{text}f64")),
        }
    }

    /// Checks expressions that must all have the same type. If nothing outside
    /// decides which, they do so together: `[0, price]` is about prices. `one`
    /// checks one of them, which it gets with its place in the row.
    fn alike(&mut self, all: &[&'p Expr], want: Option<&Ty>, mut one: impl FnMut(&mut Self, &'p Expr, usize, Option<&Ty>) -> Typed) -> (Ty, Vec<String>) {
        let mut t = want.cloned().unwrap_or(Ty::Never);
        let mut found = vec![(Ty::Err, String::new()); all.len()];
        // Numbers last, because what stands beside them says which kind they are.
        let (numbers, others): (Vec<_>, Vec<_>) = (0..all.len()).partition(|n| written(all[*n]).is_some());
        for n in others.into_iter().chain(numbers) {
            found[n] = one(self, all[n], n, Some(&t));
            if want.is_none() {
                t = common(&t, &found[n].0);
            }
        }
        if want.is_some() && !all.is_empty() {
            t = self.whole(&found.iter().map(|f| &f.0).collect::<Vec<_>>(), want);
        }
        let codes = all.iter().zip(found).map(|(e, (u, c))| self.suit(e, u, c, &t)).collect();
        (t, codes)
    }

    /// Whether `e` is written out as a value, so that the same Rust means the
    /// same value.
    fn written_out(&self, e: &Expr) -> bool {
        match &e.k {
            E::Int(_) | E::Float(_) | E::Bool(_) | E::None => true,
            E::Neg(e) => self.written_out(e),
            E::Str(parts) => parts.iter().all(|p| matches!(p, Part::Lit(_))),
            E::Field(b, ..) => matches!(&b.k, E::Name(n) if self.p.choices(n).is_some()),
            E::Call(f, _) => matches!(&f.k, E::Name(n) if ["date", "time_of_day", "zone", "language"].contains(&n.as_str())),
            _ => false,
        }
    }

    /// A lookup table written out.
    fn map(&mut self, all: &'p [(Expr, Expr)], want: Option<&Ty>) -> Typed {
        if all.is_empty() {
            return (Ty::Map(Box::new(Ty::Never), Box::new(Ty::Never)), "rt::map(cx, &[])".into());
        }
        let (k, v) = if let Some(Ty::Map(k, v)) = want.map(bare) { (Some(&**k), Some(&**v)) } else { (None, None) };
        for (k, _) in all {
            if let E::Name(n) = &k.k {
                if self.find(n).is_none() {
                    self.err("OP101", format!("There is no name `{n}`."), k.s).help =
                        Some(format!("Put a key that is text in quotes: `{{\"{n}\": ...}}`. For fields with names, declare a `type`."));
                    return (Ty::Err, String::new());
                }
            }
        }
        let (kt, keys) = self.alike(&all.iter().map(|x| &x.0).collect::<Vec<_>>(), k, |g, e, _, t| g.expr(e, t));
        self.key(&kt, all[0].0.s);
        let mut seen = HashSet::new();
        for ((k, _), code) in all.iter().zip(&keys) {
            if self.written_out(k) && !code.is_empty() && !seen.insert(code) {
                self.err("OP102", "This key is in the table twice.", k.s);
            }
        }
        let n = self.diags.len();
        let (vt, values) = self.alike(&all.iter().map(|x| &x.1).collect::<Vec<_>>(), v, |g, e, _, t| g.expr(e, t));
        for d in self.diags[n..].iter_mut().filter(|d| d.code == "OP105" && d.help.is_none()) {
            d.help = Some("All values in a lookup table have the same type. For fields of different types, declare a `type`.".into());
        }
        let items: Vec<_> = keys.iter().zip(values).map(|(k, v)| format!("({k}, {v})")).collect();
        (Ty::Map(Box::new(kt), Box::new(vt)), format!("rt::map(cx, &*cx.arena.alloc_slice_copy(&[{}]))", items.join(", ")))
    }

    /// A list or a lookup table made in a loop.
    fn comp(&mut self, c: &'p Comp, want: Option<&Ty>) -> Typed {
        let (kw, vw) = match (want.map(bare), &c.key, &c.group) {
            (Some(Ty::List(t)), None, None) => (None, Some(&**t)),
            (Some(Ty::Map(k, v)), Some(_), _) => (Some(&**k), Some(&**v)),
            (Some(Ty::Map(k, v)), None, Some(_)) => (Some(&**k), if let Ty::List(t) = &**v { Some(&**t) } else { None }),
            _ => (None, None),
        };
        let one = |g: &mut Self, e: &'p Expr, want: Option<&Ty>| {
            let (t, c) = g.expr(e, want);
            let whole = g.whole(&[&t], want);
            (whole.clone(), g.fit(t, c, &whole, e.s))
        };
        let (open, (cond, by, key, (t, value))) = self.nested(&c.turns, |g| {
            let cond = c.cond.as_ref().map(|c| g.want(c, &Ty::Bool));
            let by: Vec<_> = c.order.iter().map(|k| g.sort_key(&k.0)).collect();
            let key = c.key.as_ref().or(c.group.as_ref()).map(|k| {
                let (t, code) = one(g, k, kw);
                g.key(&t, k.s);
                (t, code)
            });
            (cond, by, key, one(g, &c.value, vw))
        });
        let l = self.tmp();
        let item = key.as_ref().map_or(value.clone(), |k| format!("({}, {value})", k.1));
        let push = if by.is_empty() { format!("{l}.push({item});") } else { format!("{l}.push((({},), {item}));", by.join(", ")) };
        let push = cond.map(|c| format!("if {c} {{ {push} }}")).unwrap_or(push);
        let all = if by.is_empty() {
            format!("&*{l}.into_bump_slice()")
        } else {
            let by: Vec<_> = c.order.iter().enumerate().map(|(i, (_, desc))| {
                let (a, b) = if *desc { ("b", "a") } else { ("a", "b") };
                format!("{a}.{i}.order(&{b}.{i})")
            }).collect();
            format!("rt::ordered(cx, {l}, |a, b| {})", by.join(".then_with(|| ") + &")".repeat(by.len() - 1))
        };
        let (t, all) = match key {
            None => (list(t), all),
            Some((k, _)) if c.group.is_some() => (Ty::Map(Box::new(k), Box::new(list(t))), format!("rt::grouped(cx, {all})")),
            Some((k, _)) => (Ty::Map(Box::new(k), Box::new(t)), format!("rt::map(cx, {all})")),
        };
        (t, format!("{{ let mut {l} = cx.list(); {open}{push} {}{all} }}", "} ".repeat(c.turns.len())))
    }

    /// `all(x > 0 for x in list)`, or `any(...)`. It stops when it knows.
    fn whether(&mut self, all: bool, c: &'p Comp) -> Typed {
        let (open, (cond, is)) = self.nested(&c.turns, |g| (c.cond.as_ref().map(|e| g.want(e, &Ty::Bool)), g.want(&c.value, &Ty::Bool)));
        let l = self.tmp();
        let cond = cond.map_or(String::new(), |c| format!("({c}) && "));
        (Ty::Bool, format!("'{l}: {{ {open}if {cond}({is}) != {all} {{ break '{l} {}; }} {}{all} }}", !all, "} ".repeat(c.turns.len())))
    }

    /// A value to sort by, after `order` in a list.
    fn sort_key(&mut self, e: &'p Expr) -> String {
        let (t, c) = self.expr(e, None);
        if let Ty::Enum(_) = bare(&t) {
            self.err("OP105", format!("{} has no order to sort by.", show(&t)), e.s).help = Some("Give each choice a number: `match x { A.One => 1, else => 2 }`.".into());
        }
        self.sortable(&t, e.s);
        c
    }
    pub fn sortable(&mut self, t: &Ty, s: Span) {
        match bare(t) {
            t if hidden(t) => _ = self.err("OP302", "Secrets cannot be compared.", s),
            t if plain(t) || *t == Ty::Time => {}
            _ => _ = self.err("OP105", format!("{} has no order to sort by.", show(t)), s),
        }
    }

    /// Runs a check again without repeating its messages.
    pub fn quiet<X>(&mut self, f: impl FnOnce(&mut Self) -> X) -> X {
        let n = self.diags.len();
        let r = f(self);
        self.diags.truncate(n);
        r
    }

    fn matches(&mut self, on: &'p Expr, arms: &'p [Arm], want: Option<&Ty>, s: Span) -> Typed {
        let (t, c) = self.expr(on, None);
        let Ty::Enum(name) = &t else {
            if t != Ty::Err {
                self.err("OP105", format!("`match` needs an enum, this is {}.", show(&t)), on.s).help = Some("Use `if` instead.".into());
            }
            return (Ty::Err, String::new());
        };
        let all = self.p.choices(name).unwrap_or_default();
        let mut left: HashSet<&str> = all.iter().map(|v| v.name.as_str()).collect();
        let (out, codes) = self.alike(&arms.iter().map(|a| &a.2).collect::<Vec<_>>(), want, |g, e, _, t| g.expr(e, t));
        let mut code = format!("(match {c} {{ ");
        let mut rest = false;
        for ((pat, ps, _), c) in arms.iter().zip(codes) {
            let mut late = rest;
            match pat {
                None => {
                    left.clear();
                    rest = true;
                    code.push_str("_ => ");
                }
                Some((en, v)) => {
                    if en != name || !self.p.has_choice(name, v) {
                        let known: Vec<_> = self.others(all.iter().map(|a| &a.name)).iter().map(|a| format!("{name}.{a}")).collect();
                        self.unknown("OP101", "choice", &format!("{en}.{v}"), *ps, &known);
                    } else {
                        late |= !left.contains(v.as_str());
                    }
                    left.remove(v.as_str());
                    _ = write!(code, "E_{en}::V_{v} => ");
                }
            }
            _ = write!(code, "{c}, ");
            if late {
                self.err("OP108", "This is never used, because a line before it covers it already.", *ps);
            }
        }
        if !left.is_empty() {
            let left: Vec<_> = all.iter().map(|v| v.name.as_str()).filter(|v| left.contains(v)).collect();
            self.err("OP108", format!("This `match` does not cover {}.", left.join(", ")), s);
        }
        (out, code + "})")
    }

    fn record(&mut self, n: &str, fields: &'p [(String, Span, Expr)], s: Span) -> Typed {
        let Some(t) = self.table(n) else {
            let known = self.others(self.p.tables.iter().filter(|t| !t.stored).map(|t| &t.name));
            self.unknown("OP101", "type", n, s, &known);
            return (Ty::Err, String::new());
        };
        if t.stored {
            self.err("OP403", format!("A {n} row can only come from the database."), s).help =
                Some(format!("Use `db.insert({n} {{ ... }})`."));
            return (Ty::Err, String::new());
        }
        // Rust needs the parentheses after `match` and `if`.
        let mut code = format!("(T_{n} {{ _p: PhantomData, ");
        self.known_fields(t, fields);
        let given: HashMap<&str, &'p Expr> = fields.iter().rev().map(|f| (f.0.as_str(), &f.2)).collect();
        for c in &t.cols {
            match given.get(c.name.as_str()) {
                Some(e) => _ = write!(code, "c_{}: {}, ", c.name, self.want(e, &c.ty)),
                None if matches!(c.ty, Ty::Opt(_)) => _ = write!(code, "c_{}: None, ", c.name),
                None => _ = self.err("OP109", format!("`{}` is missing.", c.name), s),
            }
        }
        (Ty::Row(n.into()), code + "})")
    }
    pub fn known_fields(&mut self, t: &'p Table, fields: &'p [(String, Span, Expr)]) {
        let mut seen = HashSet::new();
        for (n, s, e) in fields {
            if self.col(t, n).is_none() && !(n == "id" && t.stored && t.key.kind == Kind::Text) {
                let known = self.others(t.cols.iter().map(|c| &c.name));
                self.unknown("OP101", &format!("field on {}", t.name), n, *s, &known);
                // One with a column only means something in the query.
                if !sql::has_col(e) {
                    self.expr(e, None);
                }
            } else if !seen.insert(n) {
                self.err("OP102", format!("`{n}` is set twice."), *s);
            }
        }
    }

    /// `settings.shop_name`
    fn setting(&mut self, n: &str, s: Span) -> Typed {
        let all = &self.p.settings;
        let Some(&i) = self.by_setting.get(n) else {
            let known = self.others(all.iter().map(|c| &c.name));
            self.unknown("OP101", "setting", n, s, &known);
            let d = self.diags.last_mut().unwrap();
            if d.edit.is_none() {
                let known = d.help.take().map_or(String::new(), |h| h + " ");
                d.help = Some(format!("{known}A new one is declared at the top level, like `settings {{ {n}: Text }}`."));
            }
            return (Ty::Err, String::new());
        };
        if matches!(all[i].ty, Ty::SecretKey | Ty::PrivateKey) {
            self.use_effect("secrets", s);
        }
        (all[i].ty.clone(), format!("S{i}.get()"))
    }

    fn field(&mut self, b: &'p Expr, n: &str, s: Span) -> Typed {
        if let E::Name(en) = &b.k {
            if en == "settings" {
                return self.setting(n, s);
            }
            if let Some(all) = self.p.choices(en) {
                if !self.p.has_choice(en, n) {
                    let known = self.others(all.iter().map(|v| &v.name));
                    self.unknown("OP101", &format!("choice in {en}"), n, s, &known);
                }
                return (Ty::Enum(en.clone()), format!("E_{en}::V_{n}"));
            }
        }
        let (t, c) = self.expr(b, None);
        let row = |n: &str| self.table(n).map(|t| (t.stored && t.key.kind != Kind::None, &t.cols[..], t.name.clone()));
        let (id, cols, name) = match &t {
            Ty::Row(_) | Ty::SignedIn => match row(if let Ty::Row(r) = &t { r } else { "User" }) {
                Some(r) => r,
                None => return (Ty::Err, c),
            },
            Ty::Input(i) => {
                let input = self.p.routes[*i].input.as_ref().unwrap();
                (false, &input.cols[..], input.kind.clone())
            }
            Ty::Err => return (Ty::Err, c),
            _ => {
                let d = self.err("OP105", format!("{} has no field `{n}`.", show(&t)), s);
                match t {
                    Ty::Opt(_) => d.help = Some("It may be `none`. Use `if let` or `?` first.".into()),
                    Ty::Map(..) => d.help = Some(format!("Look up a key with `.get(\"{n}\")`.")),
                    _ => {}
                }
                return (Ty::Err, c);
            }
        };
        if id && n == "id" {
            return (Ty::Id(name), format!("{c}.c_id{}", loads::of("")));
        }
        let col = match &t {
            // What a route takes has no name of its own.
            Ty::Input(_) => cols.iter().find(|k| k.name == n),
            _ => self.by_column.get(&(name.as_str(), n)).copied(),
        };
        if let Some(col) = col {
            // What a route takes is no table, whatever it is called.
            let of = loads::of(if matches!(t, Ty::Input(_)) { "" } else { &name });
            return (col.ty.clone(), format!("{c}.c_{n}{of}"));
        }
        let mut known = self.others(cols.iter().map(|c| &c.name));
        if id {
            known.push("id".into());
        }
        self.unknown("OP101", &format!("field on {name}"), n, s, &known);
        (Ty::Err, c)
    }

    /// `a?.b ?? c` gives `c` in other languages when there is no `a`. Here the
    /// `?` has stopped by then, so what takes care of `none` after it never does.
    fn too_late(&mut self, e: &Expr, what: &str) {
        let mut at = e;
        while let E::Field(b, ..) | E::Call(b, _) = &at.k {
            if let E::Try(x) = &b.k {
                let d = self.err("OP105", format!("When there is nothing here, `?` stops at once, and {what} never sees it."), x.s);
                d.help = Some("Take one step at a time: `if let a = x { a.y ?? z } else { z }`. If it should stop, do that on a line of its own: `let a = x?`.".into());
                return;
            }
            at = b;
        }
    }

    fn bin(&mut self, op: Op, a: &'p Expr, b: &'p Expr, want: Option<&Ty>, s: Span) -> Typed {
        if let Op::And | Op::Or = op {
            let (x, y) = (self.want(a, &Ty::Bool), self.want(b, &Ty::Bool));
            return (Ty::Bool, format!("({x} {} {y})", if op == Op::And { "&&" } else { "||" }));
        }
        if op == Op::Contains {
            let (t, x) = self.expr(a, Some(&Ty::Text));
            self.never_an_address(&t, b);
            self.fits_others(&t, a, b, false, (a.s.0, b.s.1));
            let (x, y) = (self.suit(a, t, x, &Ty::Text), self.want(b, &Ty::Text));
            return (Ty::Bool, format!("({x}).contains({y})"));
        }
        if op == Op::Else {
            self.too_late(a, "`??`");
            let (t, x) = self.expr(a, None);
            if !self.clear(&t, a.s) {
                return (Ty::Err, x);
            }
            let Ty::Opt(t) = t else {
                if t != Ty::Err {
                    self.err("OP105", format!("`??` needs an optional on the left, this is {}.", show(&t)), a.s);
                }
                return (Ty::Err, x);
            };
            let (u, y) = self.expr(b, Some(&t));
            // `email ?? "nobody"` is a Text, and so is `token ?? ""`.
            let both = match (&*t, &u) {
                (Ty::Token, Ty::Text | Ty::Email) | (Ty::Text | Ty::Email, Ty::Token) => Ty::Text,
                (t, u) => if also(t, u) { u } else { t }.clone(),
            };
            let (v, y) = (self.fit(*t, "v".into(), &both, a.s), self.fit(u, y, &both, b.s));
            return (both, format!("(match {x} {{ Some(v) => {v}, None => {y} }})"));
        }
        if op == Op::In {
            return self.within(a, b);
        }
        if let (Op::Eq | Op::Ne, Some(x)) = (op, if let E::None = b.k { Some(a) } else if let E::None = a.k { Some(b) } else { None }) {
            self.too_late(x, "this comparison");
            let (t, c) = self.expr(x, None);
            if self.clear(&t, x.s) && !matches!(t, Ty::Opt(_) | Ty::Err) {
                self.err("OP105", format!("This is {}, which is never `none`.", show(&t)), s);
            }
            return (Ty::Bool, format!("({c}).is_{}()", if op == Op::Eq { "none" } else { "some" }));
        }
        let math = matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem);
        // What to expect of one side, if `t` is the other side or the result.
        let hint = |e: &Expr, t: &Ty| match (t, written(e)) {
            // A number beside a Decimal is one too, with the decimals it shows.
            (Ty::Decimal(_), Some(n)) => Some(Ty::Decimal(n)),
            // In a product each side has its own decimals.
            _ if op == Op::Mul && !constant(e) => None,
            _ => Some(t.clone()),
        };
        let given = want.map(bare).filter(|w| math && matches!(w, Ty::Decimal(_)));
        // `count * 1.5` can be a Decimal, if that is what is asked for.
        let beside = |t: &Ty| given.filter(|_| op == Op::Mul).unwrap_or(t).clone();
        let ((t, x), (u, y)) = if constant(a) && !constant(b) {
            let right = self.expr(b, given.and_then(|w| hint(b, w)).as_ref());
            (self.expr(a, hint(a, &beside(&right.0)).as_ref()), right)
        } else {
            let left = self.expr(a, given.and_then(|w| hint(a, w)).as_ref());
            let right = self.expr(b, hint(b, &beside(&left.0)).as_ref());
            (left, right)
        };
        let order = matches!(op, Op::Lt | Op::Le | Op::Gt | Op::Ge);
        if let Op::Eq | Op::Ne = op {
            self.never_an_address(&t, b);
            self.never_an_address(&u, a);
        }
        let o = match op {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::Add => "+",
            Op::Sub => "-",
            Op::Mul => "*",
            Op::Div => "/",
            _ => "%",
        };
        match (&t, &u) {
            (Ty::Opt(_), _) | (_, Ty::Opt(_)) => {}
            (Ty::Decimal(_), _) | (_, Ty::Decimal(_)) => return self.decimals(op, o, (t, x), (u, y), s),
            _ => {}
        }
        // Either of the two may be the one that can be `none`, or an empty list.
        let (t, x) = if math || order {
            (if t == Ty::Email { Ty::Text } else { t }, x)
        } else {
            let all = common(&t, &u);
            if !self.comparable(&all, s) || !self.clear(&all, s) {
                return (Ty::Bool, x);
            }
            let x = self.fit(t, x, &all, a.s);
            (all, x)
        };
        if math && !matches!(t, Ty::Int | Ty::Float | Ty::Err) {
            let d = self.err("OP105", format!("Cannot do arithmetic on {}.", show(&t)), s);
            if t == Ty::Text {
                d.help = Some("Join text with a string: `\"{a}{b}\"`.".into());
            } else if let Ty::List(_) = t {
                d.help = Some("Join lists with `a.concat(b)`.".into());
            } else if matches!(t, Ty::Time | Ty::Date) {
                d.help = Some("Use `.plus_days(n)`, or `a.days_until(b)` on dates and `a.seconds_until(b)` on times.".into());
            } else if t == Ty::TimeOfDay {
                d.help = Some("Use `.plus_minutes(n)` or `a.minutes_until(b)`.".into());
            } else if let Ty::Opt(_) = t {
                d.help = Some(maybe(a));
            }
            return (Ty::Err, x);
        }
        let y = self.suit(b, u, y, &t);
        if t == Ty::Err {
            return (if math { Ty::Err } else { Ty::Bool }, x);
        }
        if order && !matches!(t, Ty::Int | Ty::Float | Ty::Time | Ty::Date | Ty::TimeOfDay | Ty::Text | Ty::Id(_)) {
            self.err("OP105", format!("{} has no order to compare.", show(&t)), s).help = matches!(t, Ty::Opt(_)).then(|| maybe(a));
        }
        if matches!(op, Op::Div | Op::Rem) && self.may_be_zero(b) {
            return (opt(t), format!("rt::{}({x}, {y})", if op == Op::Div { "over" } else { "rest" }));
        }
        // Two Floats can give one that is too large to be a number. What is left
        // after dividing cannot.
        if math && t == Ty::Float && op != Op::Rem {
            return (t, format!("rt::finite({x} {o} {y})"));
        }
        (if math { t } else { Ty::Bool }, format!("({x} {o} {y})"))
    }

    /// Calculates with at least one Decimal, or compares it.
    fn decimals(&mut self, op: Op, o: &str, (t, x): Typed, (u, y): Typed, s: Span) -> Typed {
        let math = matches!(op, Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem);
        let to = |t: &Ty, c: String, n: u32| if *t == Ty::Decimal(n) { c } else { format!("({c}).to::<{n}>()") };
        // Comparing needs the same as adding: both with the same decimals.
        match result(if math { op } else { Op::Add }, &t, &u) {
            Some(r @ Ty::Decimal(n)) if op == Op::Mul => {
                let whole = |t: &Ty, c: String| if *t == Ty::Int { format!("rt::int_to_decimal::<0>({c})") } else { c };
                let m = if let Ty::Decimal(m) = u { m } else { 0 };
                (r, format!("({}).times::<{m}, {n}>({})", whole(&t, x), whole(&u, y)))
            }
            Some(r @ Ty::Decimal(n)) => (if math { r } else { Ty::Bool }, format!("({} {o} {})", to(&t, x, n), to(&u, y, n))),
            _ => {
                self.no_math(op, &t, &u, s);
                (if math { Ty::Err } else { Ty::Bool }, String::new())
            }
        }
    }
    /// Whether something that is divided by this can have no answer. Never if it
    /// is a number that the program has, and that one cannot be a zero.
    pub fn may_be_zero(&mut self, by: &Expr) -> bool {
        let number = self.number_of(by);
        if number.is_some_and(Number::is_zero) {
            self.err("OP105", "Nothing can be divided by 0.", by.s);
        }
        number.is_none()
    }
    /// Says why `a op b` does not work when one of them is a Decimal.
    pub fn no_math(&mut self, op: Op, a: &Ty, b: &Ty, s: Span) {
        let (msg, help) = match (op, a, b) {
            (_, Ty::Err, _) | (_, _, Ty::Err) => return,
            (Op::Div, ..) => ("A Decimal cannot be divided with `/`, because the result may never end.".into(), "Say how many decimals to keep: `a.divide(b, 2)`.".into()),
            (Op::Rem, ..) => ("`%` does not work on a Decimal.".into(), "Turn it into a whole number first, like cents: `(price * 100).round(0).to_int()`.".into()),
            (Op::Mul, Ty::Decimal(n), Ty::Decimal(m)) => (format!("The result would have {} decimals, and {MOST_PLACES} is the most.", n + m), "Round one side first, like `.round(4)`.".into()),
            (_, Ty::Decimal(n), t) | (_, t, Ty::Decimal(n)) => {
                (format!("Cannot combine {} with {}.", show(a), show(b)), if matches!(t, Ty::Int | Ty::Float) { format!("Make both a Decimal, with `.to_decimal({n})`.") } else { String::new() })
            }
            _ => return,
        };
        self.err("OP105", msg, s).help = Some(help).filter(|h| !h.is_empty());
    }
    /// What keeps two values of this type from being compared, if anything.
    fn no_equal(&self, t: &Ty) -> Option<Ty> {
        self.part(t, &mut HashSet::new(), &|t| match t {
            t if hidden(t) => Some(t.clone()),
            Ty::Html | Ty::Xml | Ty::Reply | Ty::Url | Ty::Input(_) | Ty::Unit | Ty::Upload | Ty::Image | Ty::HttpAnswer | Ty::Ended => Some(t.clone()),
            _ => None,
        })
    }
    fn comparable(&mut self, t: &Ty, s: Span) -> bool {
        let Some(why) = self.no_equal(t) else {
            self.as_a_whole(t, false);
            return true;
        };
        let secret = hidden(&why);
        let (msg, help) = if why != *bare(t) {
            (format!("{} cannot be compared, because it contains {}.", show(t), show(&why)), "Compare one of its fields, like `a.id == b.id`.")
        } else if why == Ty::SecretKey {
            ("Secrets cannot be compared.".into(), "Use `key.equals(form.key)`. It takes a Secret, and just as long for a wrong key as for the right one.")
        } else if why == Ty::Token {
            ("A token cannot be compared.".into(), "`auth.redeem(form.token, \"reset password\")` checks the one that comes back.")
        } else if secret {
            ("Secrets cannot be compared.".into(), "Use `auth.login(email, password)`, or `key.equals(form.key)` for a key in `settings`.")
        } else {
            (format!("{} cannot be compared.", show(t)), "")
        };
        self.err(if secret { "OP302" } else { "OP105" }, msg, s).help = Some(help.into()).filter(|h: &String| !h.is_empty());
        false
    }
    /// The first thing that `find` gives for a type or for anything in it.
    fn part(&self, t: &Ty, seen: &mut HashSet<String>, find: &dyn Fn(&Ty) -> Option<Ty>) -> Option<Ty> {
        find(t).or_else(|| match t {
            Ty::List(t) | Ty::Opt(t) => self.part(t, seen, find),
            Ty::Map(k, v) => self.part(k, seen, find).or_else(|| self.part(v, seen, find)),
            Ty::SignedIn => self.part(&Ty::Row("User".into()), seen, find),
            Ty::Row(n) if seen.insert(n.clone()) => self.table(n)?.cols.iter().find_map(|c| self.part(&c.ty, seen, find)),
            _ => None,
        })
    }
    /// `x in list` and `key in table`.
    fn within(&mut self, a: &'p Expr, b: &'p Expr) -> Typed {
        // What is searched says which kind of number `5` is, so that goes first.
        let left = written(a).is_none().then(|| self.expr(a, None));
        let hint = left.as_ref().map(|l| list(if l.0 == Ty::Email { Ty::Text } else { l.0.clone() }));
        let (u, y) = self.expr(b, hint.as_ref());
        if let (Some((t, _)), E::List(all)) = (&left, &b.k) {
            all.iter().for_each(|e| self.never_an_address(t, e));
        }
        let (of, table) = match &u {
            _ if !self.clear(&u, b.s) => return (Ty::Bool, y),
            Ty::Map(k, _) => (&**k, true),
            Ty::List(t) => (&**t, false),
            Ty::Err => (&u, false),
            _ => {
                let text = matches!(bare(&u), Ty::Text | Ty::Email);
                self.err("OP105", format!("`in` needs a list or a lookup table on its right, this is {}.", show(&u)), b.s).help = text.then(|| "To look for a part of a text, write `text contains part`.".into());
                return (Ty::Bool, y);
            }
        };
        let x = match left {
            Some((t, x)) => self.fit(t, x, of, a.s),
            None => self.want(a, of),
        };
        if table {
            return (Ty::Bool, format!("({y}).has({x})"));
        }
        self.comparable(of, a.s);
        (Ty::Bool, format!("({y}).contains(&({x}))"))
    }

    fn call(&mut self, c: &'p Expr, a: &'p [Expr], s: Span) -> Typed {
        let bad = (Ty::Err, String::new());
        let n = match &c.k {
            E::Name(n) => n,
            E::Field(b, m, ms) => {
                if let E::Name(ns) = &b.k {
                    if self.built_in(ns) || ns == "jobs" && self.find(ns).is_none() {
                        return self.namespace(ns, m, a, s);
                    }
                    if let Some(&i) = self.by_service.get(ns.as_str()) {
                        return self.ask(i, m, a, s);
                    }
                    if let Some(&i) = self.by_program.get(ns.as_str()) {
                        return self.run_program(i, m, a, s);
                    }
                    if let Some(all) = self.p.choices(ns) {
                        if m != "all" || !a.is_empty() {
                            self.err("OP101", format!("The only function of an enum is `{ns}.all()`."), s).help = Some("It gives a list of all choices.".into());
                            self.visit(a);
                        }
                        let all: String = all.iter().map(|v| format!("E_{ns}::V_{}, ", v.name)).collect();
                        return (list(Ty::Enum(ns.clone())), format!("(&[{all}] as &'a [E_{ns}])"));
                    }
                }
                return self.method(b, m, *ms, a, s);
            }
            _ => {
                self.err("OP105", "This cannot be called.", c.s);
                self.visit(a);
                return bad;
            }
        };
        if let Some(f) = self.by_func.get(n.as_str()).copied() {
            if f.job.is_some() {
                let call = self.src.get(s.0..s.1).unwrap_or("").to_string();
                let d = self.err("OP105", format!("`{n}` is a job, so it is started, and nothing waits for it."), s);
                d.help = Some("Write `jobs.start(...)` around it. What has to be there right away is for a function.".into());
                d.edit = Some((s, format!("jobs.start({call})")));
                self.visit(a);
                return bad;
            }
            if n == "error_page" {
                // Its page would go out with status 200.
                self.err("OP105", "`error_page` runs by itself when something goes wrong.", s).help =
                    Some("Return `not_found()`, `forbidden()`, `bad_request(text)`, or `with_status(410, bad_request(text))`. All of them show it.".into());
            }
            let sig: Vec<Ty> = f.params.iter().map(|p| p.2.clone()).collect();
            let a = self.args(n, &sig, a, s).unwrap_or_default();
            self.called.insert(&f.name);
            for e in EFFECTS {
                if f.uses.names.iter().any(|u| u.0 == e) {
                    self.use_effect(e, s);
                }
            }
            let wait = if awaits(&f.uses) { ".await?" } else { "" };
            let a: String = a.iter().map(|a| format!(", {a}")).collect();
            return (f.ret.clone(), format!("f_{n}(cx{a}){wait}"));
        }
        let three = [Ty::Text, Ty::Html, Ty::Row("PageInfo".into())];
        let sig: &[Ty] = match n.as_str() {
            "page" if a.len() == 3 => &three,
            "page" => &[Ty::Text, Ty::Html],
            "bad_request" | "plain_text" => &[Ty::Text],
            "xml" => &[Ty::Xml],
            "not_found" | "forbidden" => &[],
            "range" => {
                self.err("OP105", "`range` only works as the source of a loop.", s);
                self.visit(a);
                return bad;
            }
            "sample_file" | "sample_image" if self.ret == Ret::Test && !self.for_new() => {
                let file = n == "sample_file";
                let a = self.args(n, if file { &[Ty::Text, Ty::Text] } else { &[Ty::Text] }, a, s).unwrap_or_default();
                return (if file { Ty::Upload } else { Ty::Image }, format!("rt::{n}({})", a.join(", ")));
            }
            "sample_file" | "sample_image" => {
                self.err("OP101", format!("`{n}` makes up a file for a test, so it only works in the lines of a `test`."), s);
                self.visit(a);
                return bad;
            }
            "try_later" => {
                self.err("OP105", "`try_later` ends a job, so it only works after `return` in one.", s).help =
                    Some("Write `return try_later(\"why\")` in the job itself. A function that it calls can say by what it gives back whether that is needed.".into());
                self.visit(a);
                return bad;
            }
            "json" => {
                let [x] = a else {
                    self.err("OP105", "`json` takes one value.", s);
                    self.visit(a);
                    return bad;
                };
                return (Ty::Reply, format!("rt::json(cx, {})", self.as_json(x)));
            }
            "file" => {
                self.use_effect("db.read", s);
                let Some(a) = self.args(n, &[Ty::File], a, s) else { return (Ty::Reply, String::new()) };
                let about = self.query("SELECT name, kind, octet_length(data), created FROM op_file WHERE id = $1::bigint".into());
                let piece = self.query("SELECT substring(data FROM $2::int FOR $3::int) FROM op_file WHERE id = $1::bigint".into());
                return (Ty::Reply, format!("cx.file(&Q{about}, &Q{piece}, {}).await?", a[0]));
            }
            "redirect" | "moved" | "redirect_outside" => return (Ty::Reply, self.redirect(n, a, s)),
            "with_status" => {
                let [Expr { k: E::Int(status), s: ss }, r] = a else {
                    self.err("OP105", "`with_status` takes a number written in place and a reply, like `with_status(201, json(note))`.", s);
                    self.visit(a);
                    return bad;
                };
                if !matches!(status, 200..=204 | 206..=299 | 400..=599) {
                    self.err("OP105", format!("A reply cannot have the status {status}."), *ss).help =
                        Some("Use 200 to 299, or 400 to 599 for what went wrong. `redirect` and `moved` have 303 and 301.".into());
                }
                let calls = |names: &[&str]| matches!(&r.k, E::Call(f, _) if matches!(&f.k, E::Name(n) if names.contains(&n.as_str())));
                if calls(&["redirect", "moved", "redirect_outside"]) {
                    self.err("OP105", "A redirect has a status of its own.", r.s).help = Some("`redirect` is 303. `moved` is 301, for addresses that changed for good.".into());
                } else if (200..300).contains(status) && calls(&["not_found", "forbidden", "bad_request"]) {
                    self.err("OP105", format!("The status {status} would say that all went well."), *ss).help = Some("For an error, use 400 to 599.".into());
                }
                return (Ty::Reply, format!("rt::with_status({status}, {})", self.want(r, &Ty::Reply)));
            }
            "date" | "time_of_day" | "zone" | "language" => {
                return match fixed(n, a) {
                    Ok(f) => (f.ty, f.rust),
                    Err(Some((name, s))) if n == "language" => {
                        let known: Vec<_> = parse::languages().map(String::from).collect();
                        match parse::language(name).map(|n| &known[usize::from(n)]) {
                            Some(like) => {
                                let d = self.err("OP105", format!("`{name}` is written `{like}` here."), s);
                                d.edit = Some((s, format!("\"{like}\"")));
                            }
                            None => {
                                self.unknown("OP105", "language", name, s, &known);
                                self.diags.last_mut().unwrap().edit.iter_mut().for_each(|e| e.1 = format!("\"{}\"", e.1));
                            }
                        }
                        bad
                    }
                    Err(Some((name, s))) => {
                        let known: Vec<_> = parse::zones().map(|z| z.0.to_string()).collect();
                        match parse::zones().find(|z| z.0 == name) {
                            Some((_, now)) => {
                                let d = self.err("OP105", format!("`{name}` is an old name."), s);
                                d.help = Some(format!("Write `{now}`."));
                                d.edit = Some((s, format!("\"{now}\"")));
                            }
                            None => {
                                self.unknown("OP105", "time zone", name, s, &known);
                                self.diags.last_mut().unwrap().edit.iter_mut().for_each(|e| e.1 = format!("\"{}\"", e.1));
                            }
                        }
                        bad
                    }
                    Err(None) => {
                        let like = match n.as_str() {
                            "date" => "a day that exists, like `date(\"2026-01-31\")`",
                            "zone" => "a name, like `zone(\"Europe/Paris\")`",
                            "language" => "a name, like `language(\"nl\")` or `language(\"pt-PT\")`",
                            _ => "a time, like `time_of_day(\"14:30\")`",
                        };
                        self.err("OP105", format!("`{n}` takes {like}."), s).help = Some(format!("For text from somewhere else, use `text.to_{n}()`, which may be `none`."));
                        self.visit(a);
                        bad
                    }
                };
            }
            "all" | "any" | "every" | "some" => {
                let like = if n == "all" || n == "every" { "all" } else { "any" };
                self.err("OP101", format!("`{n}` needs to know what has to be true, and for what."), c.s).help = Some(format!("Write `{like}(x > 0 for x in list)`."));
                self.visit(a);
                return bad;
            }
            _ => {
                let known = [self.others(self.p.funcs.iter().map(|f| &f.name)), FUNCTIONS.map(String::from).to_vec()].concat();
                self.unknown("OP101", "function", n, c.s, &known);
                self.visit(a);
                return bad;
            }
        };
        if let ("xml", [Expr { k: E::Xml(nodes), s }]) = (n.as_str(), a) {
            if !matches!(&nodes[..], [Node::Elem { .. }]) {
                self.err("OP501", "XML has one element with everything else inside.", *s);
            }
        }
        let Some(a) = self.args(n, sig, a, s) else { return bad };
        let code = match n.as_str() {
            "page" if a.len() == 3 => {
                self.full = true;
                let all: String = PAGE_INFO.iter().map(|(n, _)| format!("{n}: p.c_{n}, ")).collect();
                format!("{{ let p = {}; rt::page_about(cx, HEAD, {}, {}, PageInfo {{ {all}}}) }}", a[2], a[0], a[1])
            }
            "page" => format!("rt::page(cx, HEAD, {}, {})", a[0], a[1]),
            "plain_text" => format!("rt::plain_text({})", a[0]),
            "xml" => format!("rt::xml(cx, {})", a[0]),
            "bad_request" => format!("rt::error(400, {})", a[0]),
            "not_found" => "rt::error(404, \"Not found.\")".into(),
            _ => "rt::error(403, \"You do not have access to this.\")".into(),
        };
        (Ty::Reply, code)
    }

    /// `redirect` stays on this site, `redirect_outside` leaves it, and `moved`
    /// says that an address has changed for good.
    fn redirect(&mut self, n: &str, a: &'p [Expr], s: Span) -> String {
        let (o, mut c, mut lit) = (self.tmp(), String::new(), String::new());
        let (parts, ps) = match a {
            [Expr { k: E::Str(parts), s }] => (parts, *s),
            [e] if n == "redirect_outside" => {
                // The address can be anything, and so can a form that leads here.
                self.leaves.extend(["http:".into(), "https:".into()]);
                return format!("rt::redirect_to(cx, {})", self.want(e, &Ty::Url));
            }
            _ => {
                let like = if n == "redirect_outside" { "an address, like `redirect_outside(\"https://example.com/pay/{id}\")`, or a Url" } else { "a path written in place, like `redirect(\"/notes/{id}\")`" };
                self.err("OP307", format!("`{n}` takes {like}."), s);
                self.visit(a);
                return String::new();
            }
        };
        let web = matches!(parts.first(), Some(Part::Lit(l)) if l.starts_with("http"));
        if n == "redirect_outside" || (n == "moved" && web) {
            self.outside(n, parts, ps, &o, &mut c, &mut lit);
        } else {
            self.link(parts, ps, "GET", "redirect", &o, &mut c, &mut lit);
        }
        flush(&o, &mut c, &mut lit);
        let make = if n == "moved" { "rt::moved(cx, " } else { "rt::redirect(" };
        format!("{{ let mut {o} = cx.buf(); {c} {make}{o}.into_bump_str()) }}")
    }
    /// An address on another site. Values can choose the page, but not the site.
    fn outside(&mut self, n: &str, parts: &'p [Part], s: Span, o: &str, c: &mut String, lit: &mut String) {
        let first = if let Some(Part::Lit(l)) = parts.first() { l.as_str() } else { "" };
        if let Some(to) = site(first, parts.len() == 1) {
            self.leaves.insert(to.into());
        } else {
            self.err("OP307", format!("`{n}` needs the whole address of another site, like \"https://example.com/pay/{{id}}\"."), s).help =
                Some("The part before the first `/` is written in place. An address that comes from data is a Url: `url.parse(text)`.".into());
        }
        self.path_of(parts, s, false, o, c, lit);
    }
    /// Writes an address that does not end up in a page. `here` says that it only
    /// is the path.
    fn path_of(&mut self, parts: &'p [Part], s: Span, here: bool, o: &str, c: &mut String, lit: &mut String) {
        let mut path = AddressPath::new(true, here, lit);
        for p in parts {
            match p {
                Part::Lit(l) => {
                    self.plain_address(l, s);
                    path.fixed(l, true, o, c, lit);
                }
                Part::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    if self.printable(&t, e.s, "an address") {
                        path.value(self.in_address(&t), o, c, lit);
                        _ = writeln!(c, "{{ let t = {v}; Put::url(&t, &mut {o}); }}");
                    }
                }
            }
        }
        path.end(o, c, lit);
    }
    fn plain_address(&mut self, l: &str, s: Span) {
        if l.chars().any(|c| c.is_control() || c == ' ' || !c.is_ascii()) {
            self.err("OP504", "An address can only contain plain characters without spaces.", s);
        }
        if l.contains("&amp;") {
            self.err("OP504", "In an address, write `&` and not `&amp;`.", s).help = Some("It is escaped where that is needed.".into());
        }
    }

    /// The part of a type that has no JSON form, if any.
    fn no_json(&self, t: &Ty) -> Option<Ty> {
        self.part(t, &mut HashSet::new(), &|t| match t {
            // The key of a JSON object is always there.
            Ty::Map(k, _) if matches!(**k, Ty::Opt(_)) => Some((**k).clone()),
            Ty::Token if self.sending.is_some() => None,
            t if hidden(t) => Some(t.clone()),
            Ty::Html | Ty::Xml | Ty::Reply | Ty::Input(_) | Ty::Unit | Ty::Upload | Ty::Image | Ty::File | Ty::HttpAnswer | Ty::Ended => Some(t.clone()),
            _ => None,
        })
    }
    /// A value that goes out as JSON.
    fn as_json(&mut self, x: &'p Expr) -> String {
        let (t, v) = self.expr(x, None);
        self.sendable(&t, x.s);
        v
    }
    /// Whether all of that may leave the server.
    fn sendable(&mut self, t: &Ty, s: Span) {
        self.clear(t, s);
        self.as_a_whole(t, true);
        if let Some(why) = self.no_json(t) {
            let code = if hidden(&why) { "OP302" } else { "OP105" };
            let part = if why == *t { String::new() } else { format!(" because it contains {}", show(&why)) };
            self.err(code, format!("{} cannot be sent as JSON{part}.", show(t)), s).help =
                Some(if why == Ty::Token { ONLY_SENT } else { "Declare a `type` with only the fields to send." }.into());
        } else if self.part(t, &mut HashSet::new(), &|t| (*t == Ty::Token).then_some(Ty::Token)).is_some() {
            self.sends_token();
        }
    }

    fn namespace(&mut self, ns: &str, m: &str, a: &'p [Expr], s: Span) -> Typed {
        if (ns, m) == ("url", "to") {
            let [Expr { k: E::Str(parts), s: ps }] = a else {
                self.err("OP105", "`url.to` takes a path written in place, like `url.to(\"/notes/{id}\")`.", s).help = Some("For text from somewhere else, use `url.parse(text)`.".into());
                self.visit(a);
                return (Ty::Err, String::new());
            };
            let (o, mut c, mut lit) = (self.tmp(), String::new(), String::new());
            self.link(parts, *ps, "GET", "address", &o, &mut c, &mut lit);
            flush(&o, &mut c, &mut lit);
            return (Ty::Url, format!("{{ let mut {o} = cx.buf(); {c} rt::address(rt::done({o})) }}"));
        }
        if (ns, m) == ("jobs", "start") {
            return self.start(a, s);
        }
        if let Some(r) = self.named(ns, m, a, s) {
            return r;
        }
        let languages = [list(Ty::Language)];
        let (sig, effect, ret, code): (&[Ty], _, _, _) = match (ns, m) {
            ("request", "language") => (&languages, Some("request"), Ty::Language, "cx.preferred({0})"),
            ("request", "bearer") => (&[], Some("request"), opt(Ty::Secret), "cx.bearer()"),
            ("mail", "send") => (&[Ty::Email, Ty::Text, Ty::Html], Some("mail"), Ty::Bool, "mail"),
            ("url", "parse") => (&[Ty::Text], None, opt(Ty::Url), "rt::parse_url({0})"),
            ("time", "now") => (&[], Some("clock"), Ty::Time, "rt::now()"),
            ("time", "zones") => (&[], None, list(Ty::Zone), "rt::zones(cx)"),
            ("random", "token") => (&[], Some("random"), Ty::Text, "cx.random_token()"),
            ("log", "info") => (&[Ty::Text], Some("log"), Ty::Unit, "cx.log({0})"),
            ("password", "hash") => (&[Ty::Secret], Some("auth"), Ty::Password, "hash"),
            ("password", "none") => (&[], Some("auth"), Ty::Password, "cx.no_password()"),
            // The last one is whether to stay signed in, and can be left out.
            ("auth", "login") => (if a.len() == 3 { &[Ty::Email, Ty::Secret, Ty::Bool] } else { &[Ty::Email, Ty::Secret] }, Some("auth"), Ty::Bool, "login"),
            ("auth", "sign_in") => (if a.len() == 2 { &[Ty::SignedIn, Ty::Bool] } else { &[Ty::SignedIn] }, Some("auth"), Ty::Unit, "sign_in"),
            ("auth", "logout") => (&[], Some("auth"), Ty::Unit, "logout"),
            _ => {
                let known = [
                    "url.to", "url.parse", "time.now", "time.zones", "random.token", "log.info", "password.hash", "password.none", "auth.login", "auth.sign_in", "auth.logout", "auth.token", "auth.redeem",
                    "request.header", "request.language", "request.bearer", "cookie.get", "cookie.set", "cookie.remove", "mail.send", "jobs.start",
                ];
                self.unknown("OP101", "function", &format!("{ns}.{m}"), s, &known.map(String::from));
                self.visit(a);
                return (Ty::Err, String::new());
            }
        };
        if let Some(e) = effect {
            self.use_effect(e, s);
        }
        let name = format!("{ns}.{m}");
        if code == "hash" && self.for_new() {
            self.err("OP302", "A password that is written here is the same for every site with this program, and everyone who sees the program knows it.", s).help =
                Some("Give the account `password.none()`, with which nobody can sign in, and an address of a setting, like `email: settings.owner`. Whoever reads the mail of that address then asks for a new password.".into());
        }
        // What someone types is a text in a test, because nobody types it there.
        let sig = if code == "hash" && self.ret == Ret::Test { &[Ty::Text][..] } else { sig };
        let Some(a) = (if code == "mail" { self.sends(|g| g.args(&name, sig, a, s)) } else { self.args(&name, sig, a, s) }) else { return (ret, String::new()) };
        let code = match code {
            "mail" => {
                // Links in it start with the address of this site.
                (self.mails, self.full) = (true, true);
                let add = self.query("INSERT INTO op_mail (recipient, subject, html, due) VALUES ($1, $2, $3, now() + $4 * interval '1 second')".into());
                // Mail for the owner of the site has no limit, however the
                // program got to that address.
                let ours: String = self.p.settings.iter().enumerate().filter(|(_, c)| *bare(&c.ty) == Ty::Email).map(|(i, c)| {
                    format!(" || S{i}.get() == {}", if let Ty::Opt(_) = c.ty { "Some(to)" } else { "to" })
                }).collect();
                format!("{{ let to = {}; cx.mail(&Q{add}, false{ours}, to, {}, {}).await? }}", a[0], a[1], a[2])
            }
            "login" => {
                self.needs_user(s);
                let People { table, id, key, password, email, typed, .. } = self.people();
                let find = self.query(format!("SELECT {id}::{key}, {password} FROM {table} u WHERE {email} = {typed}"));
                // It ends with the password that it was started with, also if that
                // changes at this moment. The one that this browser had until now ends
                // here: its cookie is gone after this, so nobody could sign it out.
                let start = self.query(format!("WITH {OLD_SESSIONS}, before AS (DELETE FROM op_session WHERE token = $5) INSERT INTO op_session (token, user_id, expires, password) VALUES ($1, $2, $3, $4)"));
                format!("cx.login::<K_User>(&Q{find}, &Q{start}, {}, {}, {}).await?", a[0], a[1], a.get(2).map_or("false", |a| a))
            }
            "sign_in" => {
                self.needs_user(s);
                // Only with the password that they had when the token was taken, or
                // with one that this request has made.
                let u = self.people();
                let start = self.query(format!(
                    "WITH {OLD_SESSIONS}, before AS (DELETE FROM op_session WHERE token = $6) INSERT INTO op_session (token, user_id, expires, password) SELECT $1::bytea, {0}, $3::timestamptz, {1} FROM {2} u \
                     WHERE {0} = $2::{3} AND ({4} = $4::text OR {4} = $5::text)",
                    u.id, u.now(), u.table, u.key, u.password
                ));
                format!("{{ let u = {}; cx.sign_in(&Q{start}, u.c_id, u.c_password, {}).await? }}", a[0], a.get(1).map_or("false", |a| a))
            }
            "hash" => format!("cx.hash_password({}, Kept::{}).await?", if self.ret == Ret::Test { format!("rt::in_secret({})?", a[0]) } else { a[0].clone() }, self.table("User").map_or("Argon2", sql::new_passwords)),
            "logout" => {
                self.needs_user(s);
                format!("cx.logout(&Q{}).await?", self.query("DELETE FROM op_session WHERE token = $1".into()))
            }
            c => a.first().map_or(c.into(), |a| c.replace("{0}", a)),
        };
        (ret, code)
    }
    /// The built-in functions that need a name written in place.
    fn named(&mut self, ns: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        let user = [Ty::Id("User".into()), Ty::Text, Ty::Int];
        // Which argument that is, the effect, the result, and an example.
        let (at, sig, effect, ret, like): (usize, &[Ty], _, _, _) = match (ns, m) {
            ("request", "header") => (0, &[Ty::Text], "request", opt(Ty::Text), "request.header(\"user-agent\")"),
            ("cookie", "get") => (0, &[Ty::Text], "request", opt(Ty::Text), "cookie.get(\"theme\")"),
            ("cookie", "set") => (0, &[Ty::Text, Ty::Text, Ty::Int], "cookies", Ty::Unit, "cookie.set(\"theme\", form.theme, 365)"),
            ("cookie", "remove") => (0, &[Ty::Text], "cookies", Ty::Unit, "cookie.remove(\"theme\")"),
            ("auth", "token") => (1, &user, "auth", Ty::Token, "auth.token(user.id, \"reset password\", 60)"),
            ("auth", "redeem") => (1, &[Ty::Text, Ty::Text], "auth", opt(Ty::SignedIn), "auth.redeem(form.token, \"reset password\")"),
            _ => return None,
        };
        let making = m == "token";
        if making {
            // This keeps no text that is around it.
            self.used.entry(effect).or_insert(s);
            self.whose(a);
        } else {
            self.use_effect(effect, s);
        }
        // What a token is for can have values in it, such as a new address.
        let words = match a.get(at) {
            Some(Expr { k: E::Str(parts), .. }) if ns == "auth" && a.len() == sig.len() => Some(parts),
            _ => None,
        };
        let code = match words {
            Some(parts) => a.iter().zip(sig).enumerate().map(|(i, (e, t))| if i == at { self.purpose(parts) } else { self.want(e, t) }).collect(),
            None => match self.args(&format!("{ns}.{m}"), sig, a, s) {
                Some(code) => code,
                None => return Some((ret, String::new())),
            },
        };
        let name = match (words, literal(&a[at])) {
            (Some(parts), _) => &parts.iter().map(|p| match p { Part::Lit(l) => l, Part::Ex(_) => "{...}" }).collect::<String>(),
            (_, Some(name)) => name,
            _ => {
                let what = if ns == "auth" { "written in place" } else { "without values" };
                self.err("OP105", format!("`{ns}.{m}` needs a text {what} here, like `{like}`."), a[at].s);
                return Some((ret, String::new()));
            }
        };
        let plain = |more: &str| !name.is_empty() && name.len() <= 60 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || more.as_bytes().contains(&b));
        let wrong = match (ns, name) {
            ("request", "cookie") => Some("Read a cookie with `cookie.get(\"theme\")`."),
            ("request", "authorization") => Some("Use `request.bearer()`, which gives the key in it as a Secret."),
            ("request", "host") => Some("That is what a visitor says, who can say anything. For the address of this site, use `url.to(\"/\").full()`."),
            ("request", _) if !plain("-") => Some("The name of a header has small letters here, like `\"user-agent\"`."),
            ("cookie", "session") => Some("That one is for signing in. Pick a different name."),
            ("cookie", _) if !plain("-_") => Some("The name of a cookie has small letters, digits, `-` and `_`, like `\"theme\"`."),
            _ => None,
        };
        if let Some(help) = wrong {
            self.err("OP105", format!("`{ns}.{m}` cannot take `{name}`."), a[at].s).help = Some(help.into());
        }
        if ns == "auth" {
            self.needs_user(s);
            if !name.chars().any(char::is_alphabetic) {
                self.err("OP302", "This does not say what the token is for.", a[at].s).help = Some(format!("Say it in words, like `{like}`. A token for one thing must not work for another."));
            }
            self.purposes.push((name.into(), a[at].s, making));
        }
        Some((ret, match (ns, m) {
            ("request", _) => format!("cx.header({name:?})"),
            ("cookie", "get") => format!("cx.cookie({name:?})"),
            ("cookie", "set") => format!("cx.keep_cookie({name:?}, {}, {})?", code[1], code[2]),
            ("cookie", _) => format!("cx.keep_cookie({name:?}, \"\", 0)?"),
            (_, "token") => {
                // Also removes expired ones. Never one that is still good, because
                // a stranger can ask for as many as it takes. The last lines are for
                // someone who is signed in: they have to be so until the token is
                // there, or it could outlive a password that changes right now.
                let u = self.people_for(if let E::Str(parts) = &a[at].k { Some(parts) } else { None });
                let add = self.query(format!(
                    "WITH old AS (DELETE FROM op_token WHERE id IN (SELECT id FROM op_token WHERE expires < now() LIMIT 100 FOR UPDATE SKIP LOCKED)) \
                     INSERT INTO op_token (hash, user_id, purpose, expires, account) SELECT $1::bytea, {0}, $3::text, $4::timestamptz, {1} FROM {2} u WHERE {0} = $2::{3} \
                     AND ($5::bytea IS NULL OR {4} = $6::text OR EXISTS (SELECT FROM op_session s WHERE s.token = $5 AND s.expires > now() AND s.password = {5}))",
                    u.id, u.account(), u.table, u.key, u.password, u.now()
                ));
                format!("cx.one_time(&Q{add}, {}, {}, {}).await?", code[0], code[1], code[2])
            }
            _ => {
                let u = self.people_for(if let E::Str(parts) = &a[at].k { Some(parts) } else { None });
                let take = self.user(format!(
                    "WITH gone AS (DELETE FROM op_token WHERE hash = $1 AND purpose = $2 AND expires > now() RETURNING user_id, account) \
                     SELECT {COLUMNS} FROM gone g JOIN {} u ON {} = g.user_id WHERE g.account = {}",
                    u.table, u.id, u.account()
                ));
                format!("cx.redeem(&Q{take}, {}, {}, R{take}).await?", code[0], code[1])
            }
        }))
    }
    /// Says that what a route takes in its path is a secret.
    fn secret_in_path(&mut self, n: &str, s: Span) {
        self.err("OP302", format!("`{n}` is a secret, and the path of a request is written to the log when it fails."), s).help =
            Some(format!("What comes after `?` is not. Take it there: `query {{ {n}: Text max 100 }}`, with links like `/reset?{n}={{{n}}}`. A POST route takes it in its `form`."));
    }
    /// Whoever has a token gets into that account. So the id has to come from the
    /// person, whom only `any_owner` finds, and not from a form or another row.
    fn whose(&mut self, a: &'p [Expr]) {
        let Some(id) = a.first() else { return };
        let person = match &id.k {
            E::Field(b, n, _) if n == "id" => also(&self.quiet(|g| g.expr(b, None)).0, &Ty::Row("User".into())),
            _ => false,
        };
        if !person && self.quiet(|g| g.expr(id, None)).0 == Ty::Id("User".into()) {
            self.err("OP301", "This id could be anyone's, and a token opens that account.", id.s).help =
                Some("Take it from the person: `if let user = db.one(User any_owner where .email == form.email) { ... }`, and then `user.id`.".into());
        }
    }
    /// What a token is for. A value in it is encoded and between braces, so it
    /// cannot look like the words around it, or like a part of another value.
    fn purpose(&mut self, parts: &'p [Part]) -> String {
        let fixed = |l: &str| l.replace('{', "{{}");
        if let [Part::Lit(l)] = parts {
            return format!("{:?}", fixed(l));
        }
        // The database keeps this as it is.
        let before = self.sending.take();
        let o = self.tmp();
        let mut c = format!("{{ let mut {o} = cx.buf();");
        for p in parts {
            match p {
                Part::Lit(l) => _ = write!(c, " {o}.push_str({:?});", fixed(l)),
                Part::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    self.printable(&t, e.s, "what a token is for");
                    _ = write!(c, " {{ let t = {v}; {o}.push('{{'); Put::url(&t, &mut {o}); {o}.push('}}'); }}");
                }
            }
        }
        self.sending = before;
        c + &format!(" rt::done({o}) }}")
    }
    /// A token that nothing makes, or that nothing takes, is mostly a typing
    /// mistake in one of the two texts.
    fn both_ends(&mut self) {
        let all = std::mem::take(&mut self.purposes);
        for (name, s, made) in &all {
            if all.iter().any(|(n, _, m)| n == name && m != made) {
                continue;
            }
            let others: BTreeSet<_> = all.iter().filter(|o| o.2 != *made).map(|o| format!("`\"{}\"`", o.0)).collect();
            let what = if *made { "Nothing takes a token for" } else { "Nothing makes a token for" };
            self.err("OP105", format!("{what} `\"{name}\"`."), *s).help = Some(match others.is_empty() {
                true if *made => "Take it in a POST route: `let user = auth.redeem(form.token, ...)?`. The text has to be the same.".into(),
                true => "Make it with `auth.token(user.id, ..., 60)`. The text has to be the same.".into(),
                false => format!("The text has to be the same in both places. There is {}.", others.into_iter().collect::<Vec<_>>().join(", ")),
            });
        }
    }

    /// Calls another service: `github.get("/users/{name}")`.
    fn ask(&mut self, i: usize, m: &str, a: &'p [Expr], s: Span) -> Typed {
        let name = &self.p.services[i].name;
        let method = match m {
            "get" => "GET",
            "post" | "post_form" => "POST",
            "put" => "PUT",
            "patch" => "PATCH",
            "delete" => "DELETE",
            _ => {
                self.unknown("OP101", "function", &format!("{name}.{m}"), s, &["get", "post", "post_form", "put", "patch", "delete"].map(|m| format!("{name}.{m}")));
                self.visit(a);
                return (Ty::Err, String::new());
            }
        };
        self.use_effect(if m == "get" { "http.read" } else { "http.write" }, s);
        let bad = (Ty::HttpAnswer, String::new());
        // What it sends, and after that the headers of only this call.
        let sends = usize::from(!["get", "delete"].contains(&m));
        let (parts, ps, more, own) = match a {
            [Expr { k: E::Str(parts), s }, more @ ..] if more.len() == sends || more.len() == sends + 1 => (parts, *s, more.first().filter(|_| sends == 1), more.get(sends)),
            _ => {
                let like = match m {
                    "get" | "delete" => format!("{name}.{m}(\"/items/{{id}}\")"),
                    "post_form" => format!("{name}.{m}(\"/items\", {{\"name\": form.name}})"),
                    _ => format!("{name}.{m}(\"/items\", item)"),
                };
                self.err("OP105", format!("`{name}.{m}` takes {}, like `{like}`.", if m == "get" || m == "delete" { "a path written in place" } else { "a path written in place, and what to send" }), s);
                self.visit(a);
                return bad;
            }
        };
        if !matches!(parts.first(), Some(Part::Lit(l)) if l.starts_with('/') && !l.starts_with("//")) {
            self.err("OP504", "This starts with a fixed path, like \"/items/{id}\".", ps).help = Some(format!("The rest of the address is in `service {name}`, so that no value can change where this goes."));
        }
        let (o, mut c, mut lit) = (self.tmp(), String::new(), String::new());
        // Also inside a mail, where a token could be written.
        let before = self.sending.take();
        self.path_of(parts, ps, true, &o, &mut c, &mut lit);
        // Whoever gets a message like that counts, as they do for mail.
        let mut counts = None;
        let sent = match more {
            None => "None".into(),
            Some(e) if self.p.services[i].to.is_some() && m.starts_with("post") => {
                let (sent, to) = self.message(i, m, e, s);
                counts = to;
                sent
            }
            Some(e) if m == "post_form" => format!("rt::as_form(cx, {})", self.want(e, &Ty::Map(Box::new(Ty::Text), Box::new(Ty::Text)))),
            Some(e) => format!("rt::as_json(cx, {})", self.as_json(e)),
        };
        let own = own.map_or(String::new(), |e| self.own_headers(i, e));
        self.sending = before;
        flush(&o, &mut c, &mut lit);
        let ask = match counts {
            None => "cx.ask(".into(),
            Some((to, ours)) => format!("cx.message({to}, {ours}, "),
        };
        (Ty::HttpAnswer, format!("{{ let mut {o} = cx.buf(); {c} let b = {sent}; {ask}&V{i}, Method::{method}, &{o}, b, &[{own}]).await? }}"))
    }
    /// What a service sends to someone, and to whom. A token can be in there.
    fn message(&mut self, i: usize, m: &str, e: &'p Expr, s: Span) -> (String, Option<(String, bool)>) {
        let service = &self.p.services[i];
        let field = service.to.as_ref().map_or("", |t| &t.0);
        let to = if let E::Map(all) = &e.k { all.iter().find(|(k, _)| literal(k) == Some(field)).map(|x| &x.1) } else { None };
        let Some(to) = to.filter(|to| matches!(&to.k, E::Name(_) | E::Field(..))) else {
            self.err("OP105", format!("A `{m}` to `{}` says to whom it goes.", service.name), e.s).help = Some(format!(
                "Write that in place, as a value that has a name: `{}.{m}(\"/messages\", {{\"{field}\": user.phone, \"text\": \"...\"}})`. For calls that send no message, declare a second `service` with the same address, and without `sends to`.",
                service.name
            ));
            self.visit(std::slice::from_ref(e));
            return ("None".into(), None);
        };
        let mut goes = false;
        let sent = self.sends(|g| {
            let sent = if m == "post_form" { format!("rt::as_form(cx, {})", g.want(e, &Ty::Map(Box::new(Ty::Text), Box::new(Ty::Text)))) } else { format!("rt::as_json(cx, {})", g.as_json(e)) };
            goes = g.sending.as_ref().is_some_and(|to| to.token);
            sent
        });
        if goes && !self.texted.contains(&s) {
            self.err("OP302", "Nothing here shows whom the token in this message is for.", e.s).help = Some("Write it right into the message, or give it a name with `let` before that: `let token = auth.token(user.id, \"confirm by text\", 15)`.".into());
        }
        let (t, to_whom) = self.quiet(|g| g.expr(to, None));
        if !matches!(t, Ty::Text | Ty::Email | Ty::Err) {
            self.err("OP105", format!("`{field}` says to whom this goes, so it is a Text, and not {}.", show(&t)), to.s).help = matches!(t, Ty::Opt(_)).then(|| "Ask whether it is there first: `if let phone = user.phone { ... }`.".into());
        }
        (sent, Some((to_whom, server_says(to))))
    }
    /// `answer.read(Repo)` and `answer.read([Repo])`.
    fn answer(&mut self, c: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        let well = match m {
            "read" => true,
            "read_error" => false,
            _ => return None,
        };
        let (e, many) = match a {
            [Expr { k: E::List(l), .. }] if l.len() == 1 => (&l[0], true),
            [e] => (e, false),
            _ => (a.first().unwrap_or(&NOTHING), false),
        };
        let name = if let E::Name(n) = &e.k { self.table(n).filter(|t| !t.stored) } else { None };
        let Some(t) = name else {
            self.err("OP105", format!("`{m}` takes a `type`, like `answer.{m}(Repo)`, or `answer.{m}([Repo])` for a list of them."), s).help =
                Some("Declare it with the fields that you need: `type Repo { name: Text max 200 stars: Int as \"stargazers_count\" }`. All others are left out.".into());
            return Some((Ty::Err, String::new()));
        };
        self.reads(&t.name, From::Service);
        let n = &t.name;
        let (ty, read) = match many {
            false => (Ty::Row(n.clone()), format!("|j| {{ let v = T_{n}::read(j)?; v.check()?; Ok(v) }}")),
            true => (list(Ty::Row(n.clone())), format!("|j| {{ let v = j.list({MOST_ANSWERS}, T_{n}::read)?; rt::check_each(v, |v| v.check())?; Ok(v) }}")),
        };
        Some((opt(ty), format!("({c}).read(cx, {well}, {read})")))
    }
    /// Rust that gets the services ready when the server starts.
    fn services(&mut self, out: &mut String) {
        out.push_str("fn services(cx: &Ctx) -> Result<(), String> {\n");
        let mut seen = HashSet::new();
        for (i, v) in self.p.services.iter().enumerate() {
            if !seen.insert(&v.name) {
                self.err("OP102", format!("`{}` is declared twice.", v.name), v.s);
            }
            if NAMESPACES.contains(&v.name.as_str()) || ["db", "settings", "form", "query", "body"].contains(&v.name.as_str()) {
                self.err("OP102", format!("`{}` is built in. Pick a different name.", v.name), v.s);
            }
            let address = match literal(&v.address) {
                Some(l) => {
                    if let Err(why) = parse::service(l) {
                        self.err("OP504", format!("The address of a service {why}."), v.address.s);
                    }
                    format!("{l:?}")
                }
                None if server_says(&v.address) => self.want(&v.address, &Ty::Text),
                None => {
                    self.err("OP504", "The address of a service is fixed.", v.address.s).help =
                        Some(format!("Write it in place, like `service {} \"https://api.example.com\"`, or take it from a setting: `settings.{}_url`.", v.name, v.name));
                    String::new()
                }
            };
            let (mut headers, mut names) = (String::new(), HashSet::new());
            for (n, s, e) in &v.headers {
                self.header_name(n, *s);
                if !names.insert(n) {
                    self.err("OP102", format!("`{n}` is set twice."), *s);
                }
                let mut safe = false;
                crate::walk::expr(e, &mut |e| {
                    let of = if let E::Field(_, n, _) = &e.k { server_says(e).then_some(n) } else { None };
                    safe |= self.p.settings.iter().any(|c| Some(&c.name) == of && (*bare(&c.ty) == Ty::SecretKey || is_open(&c.name)));
                });
                if !safe && asked::for_a_key(n) {
                    self.err("OP302", format!("`{n}` is where a key goes, and only a `SecretKey` stays secret."), e.s).help =
                        Some(format!("Take it from a setting: `settings {{ {0}_key: SecretKey }}`, and `settings.{0}_key` here. If everyone may know it: `settings {{ public_{0}_key: Text = \"...\" }}`.", small_name(&v.name)));
                }
                let code = match &e.k {
                    E::Call(f, a) if matches!((&f.k, &a[..]), (E::Name(n), [_]) if n == "basic") => format!("rt::basic(&{})", self.header(&a[0])),
                    _ => self.header(e),
                };
                _ = write!(headers, "({n:?}, {code}), ");
            }
            _ = writeln!(out, "V{i}.start({address}, &[{headers}])?;");
        }
        // Declaring a service says all of this already.
        self.used.clear();
        out.push_str("Ok(())\n}\n");
    }
    /// The value of a header: fixed text, and what the server says.
    fn header(&mut self, e: &'p Expr) -> String {
        let whole = [Part::Ex(e.clone())];
        let parts = if let E::Str(parts) = &e.k { &parts[..] } else { &whole };
        let mut c = String::from("{ let mut o = cx.buf(); ");
        for p in parts {
            match p {
                Part::Lit(l) => {
                    if !l.bytes().all(|b| matches!(b, b' '..=b'~')) {
                        self.err("OP105", "A header can only have plain letters, digits and signs.", e.s);
                    }
                    _ = write!(c, "o.push_str({l:?}); ");
                }
                Part::Ex(x) => {
                    let (E::Field(_, n, _), true) = (&x.k, server_says(x)) else {
                        self.err("OP105", "What every call says is fixed, or comes from `settings`.", x.s).help =
                            Some("Write it like `\"authorization\": \"Bearer {settings.github_key}\"`, or `basic(\"{settings.name}:{settings.api_key}\")`. A header for one call goes into that call, as the last value: `github.get(\"/user\", {\"x-trace\": trace})`.".into());
                        continue;
                    };
                    let (t, v) = self.setting(n, x.s);
                    if t == Ty::SecretKey {
                        _ = write!(c, "rt::put_key(&mut o, {v}); ");
                    } else if self.printable(&t, x.s, "a header") {
                        _ = write!(c, "{{ let t = {v}; Put::text(&t, &mut o); }} ");
                    }
                }
            }
        }
        c + "o.to_string() }"
    }

    fn method(&mut self, b: &'p Expr, m: &str, ms: Span, a: &'p [Expr], s: Span) -> Typed {
        if let "is_some" | "is_none" = m {
            self.too_late(b, &format!("`{m}`"));
        }
        let (t, c) = self.expr(b, None);
        if !self.clear(&t, b.s) {
            self.visit(a);
            return (Ty::Err, String::new());
        }
        if let ("starts_with" | "ends_with", Some(part)) = (m, a.first()) {
            self.never_an_address(&t, part);
            if m == "ends_with" {
                self.fits_others(&t, b, part, true, (b.s.0, s.1));
            }
        }
        let t = if t == Ty::Email { Ty::Text } else { t };
        if let Some(r) = self.places(&t, &c, m, a, s).or_else(|| self.id_from_text(&t, &c, m, a, s)) {
            return r;
        }
        let special = match t {
            Ty::Text => self.pattern(&c, m, a, s),
            Ty::SecretKey => self.signed(&c, m, a, s),
            Ty::PrivateKey => self.signed_token(&c, m, a, s),
            Ty::HttpAnswer => self.answer(&c, m, a, s),
            _ => None,
        };
        if t == Ty::HttpAnswer {
            self.answered = Some(s);
        }
        if let Some(r) = special {
            return r;
        }
        if let ("money", [Expr { k: E::Str(parts), s }, _]) = (m, a) {
            if !matches!(&parts[..], [Part::Lit(l)] if l.len() == 3 && l.bytes().all(|b| b.is_ascii_uppercase())) && !parts.iter().any(|p| matches!(p, Part::Ex(_))) {
                self.err("OP105", "A currency is a code of three letters, like `\"EUR\"`.", *s);
            }
        }
        if (&t, m) == (&Ty::Ended, "file") {
            self.made(a);
        }
        use Ty::*;
        // (name, argument types, result, Rust with {s} for the value)
        type M = (&'static str, Vec<Ty>, Ty, &'static str);
        let all: Vec<M> = match &t {
            Err => vec![],
            Upload | Image => vec![
                ("name", vec![], Text, "{s}.name()"),
                ("kind", vec![], Text, "{s}.kind()"),
                ("size", vec![], Int, "{s}.size()"),
                ("text", vec![], opt(Text), "{s}.text()"),
            ],
            HttpAnswer => vec![
                ("status", vec![], Int, "{s}.status()"),
                ("ok", vec![], Bool, "{s}.ok()"),
                ("text", vec![], opt(Text), "{s}.text()"),
            ],
            Ended => vec![
                ("ok", vec![], Bool, "{s}.ok()"),
                ("stopped", vec![], Bool, "{s}.stopped()"),
                ("lost", vec![], Bool, "{s}.lost()"),
                ("code", vec![], opt(Int), "{s}.code()"),
                ("why", vec![], Text, "{s}.why()"),
                ("errors", vec![], Text, "{s}.errors()"),
                ("parts", vec![], Int, "{s}.parts()"),
                ("tries", vec![], Int, "{s}.tries()"),
                ("file", vec![Text], opt(File), "{s}.file({0})"),
            ],
            Text => vec![
                ("len", vec![], Int, "({s}.chars().count() as i64)"),
                ("is_empty", vec![], Bool, "{s}.is_empty()"),
                ("trim", vec![], Text, "{s}.trim()"),
                ("lower", vec![], Text, "rt::lower(cx, {s})"),
                ("upper", vec![], Text, "rt::upper(cx, {s})"),
                ("starts_with", vec![Text], Bool, "{s}.starts_with({0})"),
                ("ends_with", vec![Text], Bool, "{s}.ends_with({0})"),
                ("replace", vec![Text, Text], Text, "rt::replace(cx, {s}, {0}, {1})"),
                ("first", vec![Int], Text, "rt::first_chars({s}, {0})"),
                ("markup", vec![], Html, "rt::markup(cx, {s})"),
                ("split", vec![Text], list(Text), "rt::split(cx, {s}, {0})"),
                ("to_int", vec![], opt(Int), "{s}.trim().parse::<i64>().ok()"),
                ("to_date", vec![], opt(Date), "rt::parse_date({s})"),
                ("to_time_of_day", vec![], opt(TimeOfDay), "rt::parse_time_of_day({s})"),
                ("to_zone", vec![], opt(Zone), "rt::parse_zone({s})"),
                ("to_language", vec![], opt(Language), "rt::parse_language({s})"),
            ],
            Int => vec![
                ("to_float", vec![], Float, "({s} as f64)"),
                ("with_commas", vec![], Text, "rt::with_commas(cx, {s})"),
                ("format", vec![Language], Text, "rt::format(cx, {s}, {0})"),
                ("money", vec![Text, Language], Text, "rt::money(cx, {s}, {0}, {1})"),
                ("min", vec![Int], Int, "({s}).min({0})"),
                ("max", vec![Int], Int, "({s}).max({0})"),
            ],
            Float => vec![
                ("round", vec![], Int, "rt::round({s})"),
                ("min", vec![Float], Float, "({s}).min({0})"),
                ("max", vec![Float], Float, "({s}).max({0})"),
            ],
            Decimal(n) => {
                let mut v: Vec<M> = vec![
                    ("to_float", vec![], Float, "{s}.to_float()"),
                    ("with_commas", vec![], Text, "rt::with_commas(cx, {s})"),
                    ("format", vec![Language], Text, "rt::format(cx, {s}, {0})"),
                    ("money", vec![Text, Language], Text, "rt::money(cx, {s}, {0}, {1})"),
                    ("min", vec![t.clone()], t.clone(), "{s}.min({0})"),
                    ("max", vec![t.clone()], t.clone(), "{s}.max({0})"),
                ];
                if *n == 0 {
                    v.push(("to_int", vec![], Int, "{s}.to_int()"));
                }
                v
            }
            Time => vec![
                ("date", vec![], Date, "{s}.date()"),
                ("date_in", vec![Zone], Date, "{s}.date_in({0})"),
                ("time", vec![], TimeOfDay, "{s}.time()"),
                ("time_in", vec![Zone], TimeOfDay, "{s}.time_in({0})"),
                ("hour", vec![], Int, "{s}.hour()"),
                ("minute", vec![], Int, "{s}.minute()"),
                ("seconds_until", vec![Time], Int, "{s}.seconds_until({0})"),
                ("iso", vec![], Text, "{s}.iso(cx)"),
                ("rfc2822", vec![], Text, "{s}.rfc2822(cx)"),
                ("plus_days", vec![Int], Time, "{s}.plus_days({0})"),
                ("plus_seconds", vec![Int], Time, "{s}.plus_seconds({0})"),
            ],
            Date => vec![
                ("year", vec![], Int, "{s}.civil().0"),
                ("month", vec![], Int, "{s}.civil().1"),
                ("day", vec![], Int, "{s}.civil().2"),
                ("weekday", vec![], Int, "{s}.weekday()"),
                ("month_name", vec![], Text, "{s}.month_name()"),
                ("weekday_name", vec![], Text, "{s}.weekday_name()"),
                ("month_name", vec![Language], Text, "{s}.month_in({0})"),
                ("weekday_name", vec![Language], Text, "{s}.weekday_in({0})"),
                ("full", vec![Language], Text, "{s}.written(cx, {0}, 0)"),
                ("long", vec![Language], Text, "{s}.written(cx, {0}, 1)"),
                ("short", vec![Language], Text, "{s}.written(cx, {0}, 2)"),
                ("at", vec![TimeOfDay, Zone], Time, "{s}.at({0}, {1})"),
                ("plus_days", vec![Int], Date, "{s}.plus_days({0})"),
                ("plus_months", vec![Int], Date, "{s}.plus_months({0})"),
                ("days_until", vec![Date], Int, "{s}.days_until({0})"),
                ("start", vec![], Time, "{s}.start()"),
            ],
            TimeOfDay => vec![
                ("hour", vec![], Int, "{s}.hour()"),
                ("minute", vec![], Int, "{s}.minute()"),
                ("am_pm", vec![], Text, "{s}.am_pm(cx)"),
                ("short", vec![Language], Text, "{s}.written(cx, {0})"),
                ("plus_minutes", vec![Int], TimeOfDay, "{s}.plus_minutes({0})"),
                ("minutes_until", vec![TimeOfDay], Int, "{s}.minutes_until({0})"),
            ],
            List(i) => {
                let mut v: Vec<M> = vec![
                    ("len", vec![], Int, "({s}.len() as i64)"),
                    ("is_empty", vec![], Bool, "{s}.is_empty()"),
                    ("first", vec![], opt((**i).clone()), "{s}.first().copied()"),
                    ("last", vec![], opt((**i).clone()), "{s}.last().copied()"),
                    ("get", vec![Int], opt((**i).clone()), "rt::get({s}, {0})"),
                    ("take", vec![Int], t.clone(), "rt::take({s}, {0})"),
                    ("concat", vec![t.clone()], t.clone(), "rt::concat(cx, {s}, {0})"),
                ];
                if matches!(**i, Int | Float | Decimal(_)) {
                    v.push(("sum", vec![], (**i).clone(), match **i { Float => "rt::finite(rt::sum({s}))", Int => "rt::sum_whole({s})", _ => "rt::sum({s})" }));
                }
                if matches!(**i, Int | Float | Decimal(_) | Time | Date | TimeOfDay | Text | Email) {
                    v.push(("min", vec![], opt((**i).clone()), "rt::lowest({s})"));
                    v.push(("max", vec![], opt((**i).clone()), "rt::highest({s})"));
                }
                if matches!(**i, Text | Email) {
                    v.push(("join", vec![Text], Text, "rt::join(cx, {s}, {0})"));
                }
                if self.no_equal(i).is_none() {
                    // Values with an order can be looked up faster.
                    let (any, all) = match plain(i) || **i == Time {
                        true => ("rt::has_any(cx, {s}, {0})", "rt::has_all(cx, {s}, {0})"),
                        false => ("rt::holds_any(cx, {s}, {0})", "rt::holds_all(cx, {s}, {0})"),
                    };
                    v.push(("has_any", vec![t.clone()], Bool, any));
                    v.push(("has_all", vec![t.clone()], Bool, all));
                    v.push(("without", vec![(**i).clone()], t.clone(), "rt::without(cx, {s}, {0})"));
                }
                v
            }
            Map(k, v) => {
                // A key that is missing and a value of `none` both give `none`.
                let (got, code) = if let Opt(_) = **v { ((**v).clone(), "{s}.get({0}).flatten()") } else { (opt((**v).clone()), "{s}.get({0})") };
                vec![
                    ("get", vec![(**k).clone()], got, code),
                    ("len", vec![], Int, "({s}.len() as i64)"),
                    ("is_empty", vec![], Bool, "{s}.is_empty()"),
                    ("keys", vec![], list((**k).clone()), "{s}.keys(cx)"),
                    ("values", vec![], list((**v).clone()), "{s}.values(cx)"),
                ]
            }
            Opt(_) => vec![("is_some", vec![], Bool, "{s}.is_some()"), ("is_none", vec![], Bool, "{s}.is_none()")],
            Language => vec![("name", vec![], Text, "{s}.name()")],
            Enum(n) if self.p.find_enum(n).is_some_and(|e| e.has_steps()) => vec![("next", vec![], list(t.clone()), "{s}.next()")],
            Url => vec![("full", vec![], Text, "rt::full(cx, {s})")],
            SecretKey => vec![("equals", vec![Secret], Bool, "{s}.equals({0})")],
            _ => vec![],
        };
        self.full |= t == Url && m == "full";
        // Some have a second form, which takes a language.
        let found = all.iter().find(|x| x.0 == m && x.1.len() == a.len()).or(all.iter().find(|x| x.0 == m));
        let Some((_, sig, ret, code)) = found else {
            if t != Err {
                let more: &[&str] = match t {
                    Text => &["to_decimal", "to_id"],
                    Int | Float => &["to_decimal"],
                    Decimal(_) => &["round", "divide"],
                    SecretKey => &["sign", "verify"],
                    PrivateKey => &["token"],
                    _ => &[],
                };
                let known: Vec<_> = all.iter().map(|x| x.0).chain(more.iter().copied()).map(String::from).collect();
                if let Opt(_) = t {
                    self.err("OP105", format!("{} may be `none`, so it has no `{m}`.", show(&t)), ms).help = Some("Use `if let`, `?` or `??` first.".into());
                } else if matches!((&t, m), (List(_), "sort" | "sort_by" | "sorted" | "order" | "reverse")) {
                    self.err("OP101", format!("There is no method on lists `{m}`."), ms).help =
                        Some("Build a sorted list: `[x for x in list order x.name, x.id desc]`.".into());
                } else if matches!((&t, m), (List(_), "group" | "group_by")) {
                    self.err("OP101", format!("There is no method on lists `{m}`."), ms).help =
                        Some("Build a lookup table of lists: `[x for x in list group x.kind]`.".into());
                } else if let (List(_), "all" | "every" | "any" | "some") = (&t, m) {
                    let like = if m == "all" || m == "every" { "all" } else { "any" };
                    self.err("OP101", format!("There is no method on lists `{m}`."), ms).help = Some(format!("Write `{like}(x > 0 for x in list)`."));
                } else if let (List(_), "filter" | "map" | "find" | "each" | "for_each") = (&t, m) {
                    self.err("OP101", format!("There is no method on lists `{m}`."), ms).help =
                        Some("Build a new list: `[x.name for x in list if x.ok]`, and then `.first()` for only one.".into());
                } else if matches!((&t, m), (Float, "money" | "format" | "divide" | "with_commas")) {
                    self.err("OP101", format!("There is no method on Float `{m}`."), ms).help =
                        Some("A Decimal has it: `let price: Decimal<2> = 5.00`, or `x.to_decimal(2)`.".into());
                } else if let (Enum(n), "next") = (&t, m) {
                    self.err("OP101", format!("`enum {n}` does not say which choice may follow which, so there is no `next`."), ms).help =
                        Some("Say it where the choices are, after each one that others may follow, like `Sent then Paid or Lost`.".into());
                } else if matches!((&t, m), (Decimal(_), "to_int")) {
                    self.err("OP105", format!("{} is not a whole number.", show(&t)), ms).help = Some("Round it first: `.round(0).to_int()`.".into());
                } else if m == "contains" || matches!((&t, m), (Map(..), "has" | "has_key" | "contains_key")) {
                    self.err("OP105", "This is an operator.", ms).help = Some("Write `a contains b` for text, or `x in list` and `key in table`.".into());
                } else {
                    self.unknown("OP101", &format!("method on {}", show(&t)), m, ms, &known);
                }
            }
            self.visit(a);
            return (Err, String::new());
        };
        // These compare the values of the list, so two of the same row have to be loaded alike.
        if let (List(i), "has_any" | "has_all" | "without") = (&t, m) {
            self.as_a_whole(i, false);
        }
        let Some(args) = self.args(m, sig, a, s) else { return (ret.clone(), String::new()) };
        // One pass over the template, so text inside an argument is never
        // mistaken for a placeholder.
        let mut out = String::new();
        let mut rest = *code;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            match &rest[i + 1..i + 2] {
                "s" => _ = write!(out, "({c})"),
                n => out.push_str(&args[n.parse::<usize>().expect("bad method template")]),
            }
            rest = &rest[i + 3..];
        }
        (ret.clone(), out + rest)
    }

    /// `text.to_id(Note)`, for the number of a row that comes in as text. It gives
    /// no rights: what someone may do with a row depends on whose it is.
    fn id_from_text(&mut self, t: &Ty, c: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        if m != "to_id" || !matches!(t, Ty::Text | Ty::Int) {
            return None;
        }
        let bad = Some((Ty::Err, String::new()));
        let [Expr { k: E::Name(n), s: at }] = a else {
            self.err("OP105", "`to_id` takes the name of a table, like `text.to_id(Note)`.", s);
            return bad;
        };
        if !self.is_table(n) {
            let known = self.others(self.p.tables.iter().filter(|t| t.stored).map(|t| &t.name));
            self.unknown("OP101", "table", n, *at, &known);
            return bad;
        }
        if *t == Ty::Int {
            self.err("OP105", "`to_id` works on Text.", s).help = Some(format!("Write the number into one: `\"{{n}}\".to_id({n})`."));
            return bad;
        }
        let id = Ty::Id(n.clone());
        self.check_type(&id, *at);
        Some((opt(id.clone()), format!("rt::in_id::<{}>({c}).ok()", rust(&id))))
    }

    /// The methods that need to know how many decimals to give, because that is
    /// part of the type they return.
    fn places(&mut self, t: &Ty, c: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        let bad = Some((Ty::Err, String::new()));
        let (by, n) = match (t, m, a) {
            (Ty::Int | Ty::Float | Ty::Text, "to_decimal", [n]) | (Ty::Decimal(_), "round", [n]) => (None, n),
            (Ty::Decimal(_), "divide", [by, n]) => (Some(by), n),
            (Ty::Float, "round", [_]) => {
                self.err("OP105", "`round` on a Float gives a whole number.", s).help = Some("To keep decimals, use `.to_decimal(2)`.".into());
                return bad;
            }
            (Ty::Int | Ty::Float | Ty::Text, "to_decimal", _) | (Ty::Decimal(_), "round" | "divide", _) => {
                let like = if m == "divide" { "divide(b, 2)".into() } else { format!("{m}(2)") };
                self.err("OP105", format!("`{m}` needs to know how many decimals to give."), s).help = Some(format!("Write it like `.{like}`."));
                return bad;
            }
            _ => return None,
        };
        let places = match n.k {
            E::Int(n) => u32::try_from(n).ok().filter(|n| *n <= MAX_PLACES),
            _ => None,
        };
        let by = by.map(|b| {
            let maybe = self.may_be_zero(b);
            (self.expr(b, constant(b).then(|| Ty::Decimal(written(b).unwrap_or(0))).as_ref()), b, maybe)
        });
        let Some(n) = places else {
            self.err("OP105", format!("The number of decimals is written in place, from 0 to {MAX_PLACES}."), n.s);
            return bad;
        };
        let code = match (t, by) {
            (Ty::Decimal(_), Some(((by, code), b, maybe_zero))) => {
                let (how, ty) = if maybe_zero { ("over", opt(Ty::Decimal(n))) } else { ("divide", Ty::Decimal(n)) };
                let code = match by {
                    Ty::Decimal(m) => format!("({c}).{how}::<{m}, {n}>({code})"),
                    Ty::Int => format!("({c}).{how}::<0, {n}>(rt::int_to_decimal({code}))"),
                    Ty::Err => String::new(),
                    by => {
                        self.err("OP105", format!("Expected a Decimal or an Int, found {}.", show(&by)), b.s).help = matches!(by, Ty::Opt(_)).then(|| maybe(b));
                        return bad;
                    }
                };
                return Some((ty, code));
            }
            (Ty::Decimal(_), None) => format!("({c}).round::<{n}>()"),
            (Ty::Text, _) => return Some((opt(Ty::Decimal(n)), format!("rt::parse_decimal::<{n}>({c})"))),
            (Ty::Int, _) => format!("rt::int_to_decimal::<{n}>({c})"),
            _ => format!("rt::float_to_decimal::<{n}>({c})"),
        };
        Some((Ty::Decimal(n), code))
    }

    /// The methods that look for a pattern. That is written in place, so it is
    /// checked here and only prepared once.
    fn pattern(&mut self, c: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        let ret = match m {
            "matches" => Ty::Bool,
            "find" => opt(Ty::Text),
            "find_all" => list(Ty::Text),
            "groups" => opt(list(Ty::Text)),
            "replace_matches" => Ty::Text,
            _ => return None,
        };
        let text = match a.first().map(|p| &p.k) {
            Some(E::Str(parts)) if a.len() == 1 + usize::from(m == "replace_matches") => match &parts[..] {
                [] => Some(""),
                [Part::Lit(l)] => Some(l.as_str()),
                _ => None,
            },
            _ => None,
        };
        let to: String = a.iter().skip(1).map(|e| format!(", {}", self.want(e, &Ty::Text))).collect();
        let (Some(text), Some(p)) = (text, a.first()) else {
            let like = if m == "replace_matches" { "replace_matches(\"[0-9]+\", \"#\")".into() } else { format!("{m}(\"[0-9]+\")") };
            self.err("OP105", format!("`{m}` takes a pattern written in place, like `text.{like}`."), s).help = Some("To look for a text that comes from data, use `contains`, `split` or `replace`.".into());
            return Some((ret, String::new()));
        };
        let whole = m == "matches";
        let steps = match compiled(text, whole) {
            Ok((groups, _)) if m == "groups" && groups == 0 => {
                self.err("OP105", "`groups` gives what the parts in parentheses are, and this pattern has none.", p.s).help = Some("Write it like `\"([0-9]+)-([0-9]+)\"`, or use `find`.".into());
                1
            }
            Ok((_, steps)) => steps,
            Err((why, help)) => {
                self.err("OP105", format!("This pattern does not work: {why}."), p.s).help = help.map(Into::into);
                1
            }
        };
        let key = (text.to_string(), whole, steps);
        let n = self.patterns.iter().position(|p| *p == key).unwrap_or_else(|| {
            self.patterns.push(key);
            self.patterns.len() - 1
        });
        Some((ret, format!("rt::{m}(cx, {c}, &P{n}{to})")))
    }

    /// `key.sign("unsubscribe {id}")`, and whether something is that. The text is
    /// written in place, so that what is fixed in it and what is a value cannot
    /// pass for each other.
    fn signed(&mut self, c: &str, m: &str, a: &'p [Expr], s: Span) -> Option<Typed> {
        let (ret, count, like) = match m {
            "sign" => (Ty::Text, 1, "key.sign(\"unsubscribe {id}\")"),
            "verify" => (Ty::Bool, 2, "key.verify(\"unsubscribe {id}\", query.sig)"),
            _ => return None,
        };
        let parts = match a {
            [Expr { k: E::Str(parts), .. }, ..] if a.len() == count => parts,
            _ => {
                self.err("OP105", format!("`{m}` takes what is signed as a text written in place, like `{like}`."), s);
                self.visit(a);
                return Some((ret, String::new()));
            }
        };
        if !parts.iter().any(|p| matches!(p, Part::Lit(l) if l.chars().any(char::is_alphabetic))) {
            self.err("OP302", "This does not say what the signature is for.", a[0].s).help =
                Some("Put words in it, like `\"unsubscribe {id}\"`. Without them, it also fits everything else that signs the same value.".into());
        }
        let mut code = format!("rt::Signed::new({c})");
        for p in parts {
            match p {
                Part::Lit(l) => _ = write!(code, ".words({l:?})"),
                Part::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    self.printable(&t, e.s, "what is signed");
                    _ = write!(code, ".value(cx, {v})");
                }
            }
        }
        code += &a.get(1).map_or(".sign(cx)".into(), |sig| format!(".verify({})", self.want(sig, &Ty::Text)));
        Some((ret, code))
    }

    // ---- HTML and XML -------------------------------------------------------

    fn nodes(&mut self, nodes: &'p [Node], o: &str, c: &mut String, lit: &mut String) {
        for n in nodes {
            match n {
                Node::Text(t) => lit.push_str(t),
                Node::Ex(e) => {
                    self.from = e.s.0;
                    let (t, v) = self.expr(e, None);
                    if matches!(t, Ty::Html | Ty::Err) {
                        self.markup.insert(e.s);
                    }
                    if self.drawn == Some(true) && t == Ty::Html {
                        self.not_in_a_drawing(e);
                    }
                    flush(o, c, lit);
                    c.push_str(&lines::from(e.s.0));
                    let kind = if self.xml { "xml" } else { "html" };
                    if t == if self.xml { Ty::Xml } else { Ty::Html } {
                        _ = writeln!(c, "{{ let t = {v}; {o}.push_str(t.0); }}");
                    } else if self.xml && t == Ty::Html {
                        // Feeds take a page as text.
                        _ = writeln!(c, "{{ let t = {v}; Put::xml(&t.0, &mut {o}); }}");
                    } else if self.printable(&t, e.s, if self.xml { "XML" } else { "a page" }) {
                        _ = writeln!(c, "{{ let t = {v}; Put::{kind}(&t, &mut {o}); }}");
                    }
                }
                Node::For(l, kids) => {
                    let (each, it) = self.iter(l);
                    flush(o, c, lit);
                    c.push_str(&lines::from(l.over.s.0));
                    let (v, body) = self.looped(l, each, |g| g.inner(kids, o));
                    _ = write!(c, "for {v} in {it} {{ cx.tick();\n{body}}}\n");
                }
                Node::If(all, no) => {
                    flush(o, c, lit);
                    c.push_str(&all.first().map_or(String::new(), |a| lines::from(a.0.value().s.0)));
                    for (i, (cond, yes)) in all.iter().enumerate() {
                        let (open, y) = self.cond(cond, |g| g.inner(yes, o));
                        _ = write!(c, "{} {{\n{y}}} else ", later(i, cond, open));
                    }
                    let n = self.scoped(|g| g.inner(no, o));
                    _ = write!(c, "{{\n{n}}}\n");
                }
                Node::Elem { name, s, attrs, kids } if self.xml => self.xml_element(name, *s, attrs, kids, o, c, lit),
                Node::Elem { name, s, attrs, kids } => self.element(name, *s, attrs, kids, o, c, lit),
            }
        }
    }
    fn inner(&mut self, nodes: &'p [Node], o: &str) -> String {
        let (mut c, mut lit) = (String::new(), String::new());
        self.nodes(nodes, o, &mut c, &mut lit);
        flush(o, &mut c, &mut lit);
        c
    }

    /// XML has names of its own, and none of them have a meaning here.
    #[allow(clippy::too_many_arguments)]
    fn xml_element(&mut self, name: &str, s: Span, attrs: &'p [(String, Span, Attr)], kids: &'p [Node], o: &str, c: &mut String, lit: &mut String) {
        for (n, s) in std::iter::once((name, s)).chain(attrs.iter().map(|a| (a.0.as_str(), a.1))) {
            let part = |p: &str| p.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
            if n.split(':').count() > 2 || !n.split(':').all(part) {
                self.err("OP501", format!("`{n}` is not a name in XML."), s);
            }
        }
        _ = write!(lit, "<{name}");
        let mut seen = HashSet::new();
        for (n, ns, v) in attrs {
            if !seen.insert(n) {
                self.err("OP102", format!("`{n}` is set twice."), *ns);
            }
            _ = write!(lit, " {n}=\"");
            match v {
                Attr::Flag => _ = self.err("OP502", format!("In XML, `{n}` needs a value."), *ns),
                Attr::Str(parts) => self.attr_text(parts, *ns, o, c, lit),
                Attr::Ex(e) => self.attr_value(e, o, c, lit),
            }
            lit.push('"');
        }
        if kids.is_empty() {
            return lit.push_str("/>");
        }
        lit.push('>');
        self.nodes(kids, o, c, lit);
        _ = write!(lit, "</{name}>");
    }

    #[allow(clippy::too_many_arguments)]
    fn element(&mut self, name: &'p str, s: Span, attrs: &'p [(String, Span, Attr)], kids: &'p [Node], o: &str, c: &mut String, lit: &mut String) {
        let shape = drawn::is(name);
        let drawn = shape || name == "svg";
        match name {
            _ if self.drawn == Some(true) => self.shape(name, s),
            "guest" => return self.guest(s, attrs, kids, o, c, lit),
            "iframe" => return self.frame(s, attrs, kids, o, c, lit),
            _ => {}
        }
        if self.drawn.is_none() && name != "svg" && !ELEMENTS.contains(&format!(" {name} ")) {
            let help = match name {
                "script" => "Pages have no scripts of their own. Write `live` on the part that changes, or on a form that should not load a new page. A script of someone else runs in a `guest`.",
                "embed" | "object" => "Link to it instead.",
                "style" => "Use a top-level `style \"\"\"...\"\"\"` block.",
                "meta" => "`page(title, body)` writes these for you. What search engines and shared links show, and `hidden: true` to keep search engines away, goes in a third value: `page(title, body, PageInfo { hidden: true })`.",
                "html" | "head" | "body" | "title" => "`page(title, body)` writes this for you.",
                _ if shape => "It goes in an `<svg>`.",
                "link" => "`page(title, body)` links to the styles and the icon itself. Put CSS in a top-level `style \"\"\"...\"\"\"` block, and the icon in `public/favicon.svg`.",
                _ => "Check the spelling, or use a `div`.",
            };
            self.err("OP501", format!("<{name}> is not allowed."), s).help = Some(help.into());
        }
        let fixed = |n: &str| {
            attrs.iter().find(|a| a.0 == n).and_then(|a| match &a.2 {
                Attr::Str(p) => match p.as_slice() {
                    [Part::Lit(s)] => Some(s.as_str()),
                    _ => None,
                },
                _ => None,
            })
        };
        let post = name == "form" && fixed("method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
        if name == "img" && !attrs.iter().any(|a| a.0 == "alt") {
            self.err("OP505", "<img> needs `alt`, for people who cannot see it.", s).help = Some("Use `alt=\"\"` if it is only decoration.".into());
        }
        lit.push('<');
        lit.push_str(name);
        if name == "svg" && self.drawn.is_none() {
            lit.push_str(Self::heard(attrs, kids));
        }
        if name == "datalist" {
            self.lists.1.extend(spoken::id_in(attrs, "id"));
        }
        self.copies.1.extend(spoken::id_in(attrs, "id"));
        self.action = None;
        let mut seen = HashSet::new();
        for (n, ns, v) in attrs {
            if n == "live" {
                if !seen.insert(n) {
                    self.err("OP102", "`live` is set twice.", *ns);
                }
                if !matches!(v, Attr::Flag) {
                    self.err("OP507", "`live` has no value.", *ns).help = Some("Write only the word, like `<ul id=\"messages\" live>`.".into());
                } else if name != "form" && !attrs.iter().any(|a| a.0 == "id") {
                    self.err("OP507", "A part that changes by itself needs an `id`, to find it again in the new page.", *ns).help = Some("Give it one that nothing else on the page has, like `<ul id=\"messages\" live>`.".into());
                }
                self.live = true;
                _ = write!(lit, " data-op-live");
                flush(o, c, lit);
                _ = writeln!(c, "cx.live();");
                continue;
            }
            if n == "locate" {
                match v {
                    Attr::Str(parts) if name == "button" && !matches!(&parts[..], [Part::Lit(l)] if l.trim().is_empty()) && !parts.is_empty() => {
                        lit.push_str(" data-op-locate=\"");
                        self.attr_text(parts, *ns, o, c, lit);
                        lit.push('"');
                        flush(o, c, lit);
                        _ = writeln!(c, "cx.live();");
                    }
                    _ => self.err("OP507", "`locate` is for a button, and has what it says when this does not work.", *ns).help =
                        Some("Like `<button type=\"button\" locate=\"We could not find out where you are.\">Use my location</button>`.".into()),
                }
                continue;
            }
            if n == "copy" || n == "copied" {
                let words = |n: &str| attrs.iter().any(|a| a.0 == n && matches!(&a.2, Attr::Str(parts) if !parts.is_empty() && !matches!(&parts[..], [Part::Lit(l)] if l.trim().is_empty())));
                match v {
                    Attr::Str(parts) if name == "button" && words("copy") && words("copied") => {
                        _ = write!(lit, " data-op-{n}=\"");
                        self.attr_text(parts, *ns, o, c, lit);
                        lit.push('"');
                        if n == "copy" {
                            self.copies.0.extend(spoken::id_in(attrs, "copy").map(|id| (id, *ns)));
                            flush(o, c, lit);
                            _ = writeln!(c, "cx.live();");
                        }
                    }
                    // With both, one of them says it.
                    _ if n == "copied" && attrs.iter().any(|a| a.0 == "copy") => {}
                    _ => self.err("OP507", "`copy` is for a button. It has the id of what it copies, and `copied` has what the button says then.", *ns).help =
                        Some("Like `<code id=\"key\">{key}</code> <button type=\"button\" copy=\"key\" copied=\"Copied\">Copy</button>`.".into()),
                }
                continue;
            }
            if n == "local" || n == "since" {
                match v {
                    Attr::Ex(e) if name == "time" && !kids.is_empty() && attrs.iter().filter(|a| ["local", "since", "datetime"].contains(&a.0.as_str())).count() == 1 => {
                        let at = lines::from(e.s.0) + &self.want(e, &Ty::Time);
                        _ = write!(lit, " data-op-time=\"{n}\" datetime=\"");
                        flush(o, c, lit);
                        _ = writeln!(c, "cx.live(); {o}.push_str(({at}).iso(cx));");
                        lit.push('"');
                    }
                    _ => self.err("OP507", format!("`{n}` is for a `<time>`, has a moment, and stands there without `datetime`. In the element is what browsers without scripts show."), *ns).help =
                        Some(format!("Like `<time {n}={{r.created}}>{{r.created.date()}} {{r.created.time()}} UTC</time>`.")),
                }
                continue;
            }
            if n == "sortable" {
                match sorts(v) {
                    Some(name) => _ = write!(lit, " data-op-sort=\"{}\"", escape(name)),
                    None => self.err("OP507", "`sortable` says in which field the order is sent.", *ns).help = Some("Like `<ol sortable=\"tasks\">`, with `<input type=\"hidden\" name=\"tasks\" value={t.id}/>` in each item.".into()),
                }
                continue;
            }
            let known = if drawn { Self::draws(n) } else { ATTRS.contains(&format!(" {n} ")) } || n.starts_with("data-") && !n.starts_with("data-op-") || n.starts_with("aria-");
            if !known && drawn {
                self.not_drawn(n, *ns);
                continue;
            }
            // What does not belong in an `<svg>` has an error already, and maybe only a typo in its name.
            if !known && self.drawn.is_some() {
                continue;
            }
            if !known || n == "list" && name != "input" {
                let help = if n == "list" {
                    "Only an `<input>` suggests something from a list, like `<input name=\"city\" list=\"cities\"/>` with a `<datalist id=\"cities\">` on the page."
                } else if n.starts_with("on") {
                    "Pages have no scripts of their own. Write `live` on the part that changes, or on a form that should not load a new page."
                } else if n == "style" {
                    "Use `class` and a `style` block."
                } else if n == "enctype" {
                    "Leave it out. It is written for you when the route takes files."
                } else {
                    "Check the spelling, or use a `data-` attribute."
                };
                self.err("OP502", format!("The attribute `{n}` is not allowed."), *ns).help = Some(help.into());
                continue;
            }
            if !seen.insert(n) {
                self.err("OP102", format!("`{n}` is set twice."), *ns);
            }
            if n == "srcset" {
                self.srcset(v, *ns, lit);
                continue;
            }
            if drawn && ["fill", "stroke"].contains(&n.as_str()) {
                self.paint(n, v, *ns, o, c, lit);
                continue;
            }
            if n == "list" {
                self.lists.0.extend(fixed("list").map(|l| (l, *ns)));
            }
            if ADDRESSES.contains(&n.as_str()) {
                _ = write!(lit, " {n}=\"");
                match v {
                    Attr::Str(p) => self.link(p, *ns, if post { "POST" } else { "GET" }, n, o, c, lit),
                    Attr::Ex(e) => {
                        let v = lines::from(e.s.0) + &self.want(e, &Ty::Url);
                        flush(o, c, lit);
                        _ = writeln!(c, "{{ let t = {v}; rt::put_url(&mut {o}, t); }}");
                    }
                    Attr::Flag => _ = self.err("OP504", format!("`{n}` needs an address."), *ns),
                }
                lit.push('"');
                continue;
            }
            match v {
                Attr::Flag => _ = write!(lit, " {n}"),
                Attr::Str(parts) => {
                    _ = write!(lit, " {n}=\"");
                    self.attr_text(parts, *ns, o, c, lit);
                    lit.push('"');
                }
                Attr::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    let v = lines::from(e.s.0) + &v;
                    if t == Ty::Bool && FLAGS.contains(&format!(" {n} ")) {
                        flush(o, c, lit);
                        _ = writeln!(c, "if {v} {{ {o}.push_str(\" {n}\"); }}");
                    } else if t == Ty::Bool {
                        // For all others, being there and being true are not the same.
                        _ = write!(lit, " {n}=\"");
                        flush(o, c, lit);
                        _ = writeln!(c, "{o}.push_str(if {v} {{ \"true\" }} else {{ \"false\" }});");
                        lit.push('"');
                    } else if self.printable(&t, e.s, "an attribute") {
                        _ = write!(lit, " {n}=\"");
                        flush(o, c, lit);
                        _ = writeln!(c, "{{ let t = {v}; Put::html(&t, &mut {o}); }}");
                        lit.push('"');
                    }
                }
            }
        }
        let action = if name == "form" { self.action.take() } else { None };
        if action.and_then(|r| r.input.as_ref()).is_some_and(|i| i.cols.iter().any(is_file)) {
            lit.push_str(" enctype=\"multipart/form-data\"");
        }
        // Anywhere else, the first letter that someone types would lead them away.
        if let (true, false, Some(to), Some(loads::Place::Route(i))) = (name == "form" && seen.contains(&"live".to_string()), post, action, &self.here) {
            let here = &self.p.routes[*i];
            if here.method == "GET" && !std::ptr::eq(here, to) {
                self.err("OP507", format!("With `live`, this form changes the page while someone types, and `{}` is another page.", to.path), s).help =
                    Some("Let its `action` be the page itself, or leave out `live`.".into());
            }
        }
        if action.is_some_and(|r| r.work.is_some()) {
            lit.push_str(" data-op-work");
        }
        if drawn && kids.is_empty() {
            return lit.push_str("/>");
        }
        lit.push('>');
        if VOID.contains(&name) {
            if !kids.is_empty() {
                self.err("OP501", format!("<{name}> cannot contain anything."), s);
            }
            return;
        }
        // A browser leaves out a line break that comes right after these two. So one goes
        // before a value, which then keeps its own.
        if matches!(name, "textarea" | "pre") && matches!(kids.first(), Some(Node::Ex(_) | Node::For(..) | Node::If(..))) {
            lit.push('\n');
        }
        let around = self.drawn;
        if around != Some(false) && (around.is_some() || drawn) {
            self.drawn = Some(drawn);
        }
        self.nodes(kids, o, c, lit);
        self.drawn = around;
        _ = write!(lit, "</{name}>");
        if name == "form" {
            self.form(attrs, post, kids, action, s);
        }
    }
    fn attr_text(&mut self, parts: &'p [Part], s: Span, o: &str, c: &mut String, lit: &mut String) {
        for p in parts {
            match p {
                Part::Lit(t) => {
                    // As in the text of a page, `&amp;` and `&copy;` stay what they are.
                    let t = escaped(t).replace('"', "&quot;");
                    if let Some(name) = self.xml.then(|| foreign(&t)).flatten() {
                        self.err("OP501", format!("XML does not know `{name}`."), s).help = Some(XML_KNOWS.into());
                    }
                    lit.push_str(&t);
                }
                Part::Ex(e) => self.attr_value(e, o, c, lit),
            }
        }
    }
    fn attr_value(&mut self, e: &'p Expr, o: &str, c: &mut String, lit: &mut String) {
        let (t, v) = self.expr(e, None);
        if self.printable(&t, e.s, "an attribute") {
            flush(o, c, lit);
            _ = writeln!(c, "{{ let t = {}{v}; Put::{}(&t, &mut {o}); }}", lines::from(e.s.0), if self.xml { "xml" } else { "html" });
        }
    }
    /// `srcset="/small.jpg 480w, /large.jpg 1200w"`
    fn srcset(&mut self, v: &Attr, s: Span, lit: &mut String) {
        let Attr::Str(parts) = v else {
            self.err("OP504", "`srcset` is written in place, like `srcset=\"/small.jpg 480w, /large.jpg 1200w\"`.", s);
            return;
        };
        let [Part::Lit(all)] = &parts[..] else {
            self.err("OP504", "`srcset` cannot have values in it.", s).help = Some("Use `src=\"/photos/{id}.jpg\"`.".into());
            return;
        };
        let mut out = vec![];
        for one in all.split(',').map(str::trim) {
            let (address, size) = one.split_once(char::is_whitespace).map_or((one, ""), |(a, b)| (a, b.trim()));
            let number = size.strip_suffix(['w', 'x']).is_some_and(|n| n.parse::<f64>().is_ok_and(|n| n > 0.0));
            if !(size.is_empty() || number) {
                self.err("OP504", format!("`{size}` is not a size. Write a width like `480w`, or `2x`."), s);
            }
            out.push(format!("{} {size}", self.fixed_address(address, s)).trim().to_string());
        }
        _ = write!(lit, " srcset=\"{}\"", escape(&out.join(", ")));
    }
    /// The file that a fixed address leads to, with its version. Then browsers
    /// can keep it, and still get a new one.
    fn versioned(&self, address: &str) -> Option<String> {
        let (path, rest) = address.split_at(address.find(['?', '#']).unwrap_or(address.len()));
        let f = self.files.iter().find(|f| f.path == path)?;
        Some(if rest.starts_with('?') { address.into() } else { format!("{path}?v={}{rest}", f.version) })
    }
    /// Checks an address without values, and gives it as it has to be written.
    fn fixed_address(&mut self, address: &str, s: Span) -> String {
        self.plain_address(address, s);
        if let Some(a) = self.versioned(address) {
            return a;
        }
        if address.starts_with('/') && !address.starts_with("//") && !address.starts_with("/\\") {
            let path = address.split(['?', '#']).next().unwrap_or("").trim_start_matches('/');
            let segs: Vec<_> = path.split('/').filter(|_| !path.is_empty()).map(|p| (p.to_string(), vec![])).collect();
            if self.goes("GET", &segs).is_empty() {
                self.nowhere("GET", "address", address, s);
            }
        } else if !address.starts_with("https://") {
            self.err("OP504", format!("`{address}` is not a whole address."), s).help = Some("Start at the top of this site, like `/logo.png`, or with `https://`.".into());
        }
        address.into()
    }
    /// Says that an address leads to nothing.
    fn nowhere(&mut self, method: &str, place: &str, address: &str, s: Span) {
        let shown = if address.starts_with('/') { format!("`{method} {address}`") } else { format!("{method} route for this {place}") };
        let page = method == "GET" && place != "action";
        let some = |mut all: Vec<String>, empty: &str| {
            let more = all.len().saturating_sub(30);
            all.truncate(30);
            if more > 0 {
                all.push(format!("and {more} more"));
            }
            if all.is_empty() { empty.into() } else { all.join(", ") }
        };
        let routes = some(self.p.routes.iter().filter(|r| r.method == method).map(|r| r.path.clone()).collect(), "none");
        let files = some(self.files.iter().map(|f| f.path.clone()).collect(), "none, put them in a folder with that name next to the .opl files");
        let what = if page { "No route or file matches" } else { "No route matches" };
        let files = if page { format!(" Files in `public`: {files}.") } else { String::new() };
        self.err("OP503", format!("{what}: {shown}."), s).help = Some(format!("{method} routes: {routes}.{files}"));
    }

    /// Writes an address. Values become percent-encoded components, and a path
    /// has to lead to a route or a file that exists.
    #[allow(clippy::too_many_arguments)]
    fn link(&mut self, parts: &'p [Part], s: Span, method: &str, place: &str, o: &str, c: &mut String, lit: &mut String) {
        let first = match parts.first() {
            Some(Part::Lit(l)) => l.as_str(),
            _ => "",
        };
        // These do not end up in a page.
        let raw = ["redirect", "address", "step"].contains(&place);
        let page = method == "GET" && place != "action";
        let only = parts.len() == 1;
        let local = first.starts_with('/') && !first.starts_with("//") && !first.starts_with("/\\");
        let web = site(first, only).is_some();
        let outside = web || first.starts_with("mailto:");
        if !(local || (first.starts_with('#') && place == "href") || (outside && !raw && place != "action")) {
            let d = self.err("OP504", format!("This {place} must start with a fixed path, like \"/notes/{{id}}\"."), s);
            d.help = Some(match place {
                "redirect" => "It cannot leave this site. For that, use `redirect_outside`.".into(),
                "action" | "address" => "It cannot leave this site.".into(),
                _ => "For an address that comes from data, use `if let link = url.parse(text)` and `href={link}`.".to_string(),
            });
        }
        if first.starts_with("http://") && ["src", "poster"].contains(&place) {
            self.err("OP504", "Browsers do not load this from an `http://` address here.", s).help = Some("Use `https://`, or put the file in the folder `public`.".into());
        }
        if let Some(a) = self.versioned(first).filter(|_| only && page) {
            lit.push_str(&if raw { a } else { escape(&a) });
            return;
        }
        let mut whole = AddressPath::new(local || web, local, lit);
        // Split the path into segments, with `\0` for each value, and its type.
        let mut segs: Vec<(String, Vec<Ty>)> = vec![Default::default()];
        let mut in_path = local;
        // Names after `?` that get a list.
        let mut lists = vec![];
        // What was written since the last value.
        let mut before = "";
        for p in parts {
            match p {
                Part::Lit(l) => {
                    for ch in l.chars() {
                        in_path &= ch != '?' && ch != '#';
                        if in_path && ch == '/' {
                            segs.push(Default::default());
                        } else if in_path {
                            segs.last_mut().unwrap().0.push(ch);
                        }
                    }
                    self.plain_address(l, s);
                    whole.fixed(l, raw, o, c, lit);
                    before = l;
                }
                Part::Ex(e) => {
                    let (t, v) = self.expr(e, None);
                    let v = lines::from(e.s.0) + &v;
                    // The name of the parameter that this is the value of, like `&tag=`.
                    let name = before.rfind(['?', '&']).map(|n| &before[n + 1..]).filter(|n| !in_path && n.len() > 1 && n.find('=') == Some(n.len() - 1));
                    before = "";
                    if in_path && t == Ty::Token {
                        self.err("OP302", "A token does not go in the path of an address, because that is written to the log when a request fails.", e.s).help =
                            Some("What comes after `?` is not: `/reset?token={token}`, for a route with `query { token: Text max 100 }`.".into());
                    }
                    if in_path {
                        segs.last_mut().unwrap().0.push('\0');
                        segs.last_mut().unwrap().1.push(t.clone());
                    }
                    if let Ty::List(i) = &t {
                        if in_path && matches!(**i, Ty::Text | Ty::Email) {
                            whole.value(&t, o, c, lit);
                            _ = writeln!(c, "rt::put_path(&mut {o}, {v});");
                            continue;
                        }
                        let Some(name) = name else {
                            self.err("OP504", "A list in an address needs a name for its values.", e.s).help = Some("Write it like `/items?tag={tags}`, which becomes `tag=a&tag=b`.".into());
                            if in_path {
                                *segs.last_mut().unwrap().1.last_mut().unwrap() = Ty::Err;
                            }
                            continue;
                        };
                        lists.push(&name[..name.len() - 1]);
                        if self.clear(&t, e.s) && self.printable(i, e.s, "an address") {
                            flush(o, c, lit);
                            let and = if raw { "&" } else { "&amp;" };
                            _ = writeln!(c, "rt::put_all(&mut {o}, {v}, {:?});", format!("{and}{name}"));
                        }
                        continue;
                    }
                    if self.printable(&t, e.s, "an address") {
                        whole.value(self.in_address(&t), o, c, lit);
                        _ = writeln!(c, "{{ let t = {v}; Put::url(&t, &mut {o}); }}");
                    }
                }
            }
        }
        whole.end(o, c, lit);
        if !local {
            return;
        }
        // The first entry is what comes before the leading slash: nothing.
        segs.remove(0);
        if segs.len() == 1 && segs[0].0.is_empty() {
            segs.clear();
        }
        // Fixed segments win over parameters, as they do in the server.
        let mut found = self.goes(method, &segs);
        if place == "step" && found.is_empty() {
            // In a test, the first row of a table is always number 1.
            let fits = |r: &Route| r.segs.len() == segs.len() && r.segs.iter().zip(&segs).all(|(r, (text, values))| match r {
                Seg::Lit(l) => l == text,
                Seg::Param(p) => !values.is_empty() || !matches!(p.ty, Ty::Id(_) | Ty::Int) && !text.is_empty() || path_number(text).is_some(),
            });
            found = self.p.routes.iter().filter(|r| r.method == method && fits(r)).collect();
        }
        if let Some(r) = found.into_iter().min_by_key(|r| params(r)) {
            if ["action", "step"].contains(&place) {
                self.action = Some(r);
            }
            self.after(r, parts, &lists, place, s);
        } else if !(page && self.files.iter().any(|f| could_be(&f.path, &segs))) {
            if segs.iter().any(|(_, values)| values.iter().any(|v| matches!(v, Ty::List(_)))) {
                self.err("OP504", "A list only fits at the end of a path that takes all the rest, like `/docs/{path: [Text]}`.", s).help =
                    Some("For several values, write it like `/items?tag={tags}`, which becomes `tag=a&tag=b`.".into());
                return;
            }
            let path = self.src.get(s.0..s.1).unwrap_or("").trim_matches('"').to_string();
            self.nowhere(method, place, &path, s);
        }
    }

    /// Compares the names after `?` in an address with what the route takes.
    fn after(&mut self, r: &Route, parts: &[Part], lists: &[&str], place: &str, s: Span) {
        let address: String = parts.iter().map(|p| if let Part::Lit(l) = p { l } else { "\0" }).collect();
        let query = address.split('#').next().unwrap_or("").split_once('?').map_or("", |q| q.1);
        let names: Vec<&str> = query.split('&').filter(|p| !p.is_empty()).map(|p| p.split('=').next().unwrap_or(p)).collect();
        let fields = r.input.as_ref().filter(|i| i.kind == "query").map_or(&[][..], |i| &i.cols);
        let route = format!("`{} {}`", r.method, r.path);
        for (i, n) in names.iter().enumerate().filter(|(_, n)| !n.contains('\0')) {
            let Some(f) = fields.iter().find(|f| f.called() == *n) else {
                let known: Vec<_> = fields.iter().map(|f| f.called().to_string()).collect();
                self.unknown("OP506", &format!("query field on {route}"), n, s, &known);
                // The place is that of the whole address.
                self.diags.last_mut().unwrap().edit = None;
                continue;
            };
            if !matches!(f.ty, Ty::List(_)) && (lists.contains(n) || names[..i].contains(n)) {
                self.err("OP506", format!("This address can have several values for `{n}`, but {route} takes one."), s);
            }
        }
        // A form with this address adds its inputs to it.
        for f in fields.iter().filter(|f| place != "action" && needed(f) && !names.iter().any(|n| *n == f.called() || n.contains('\0'))) {
            self.err("OP506", format!("This address has no `{}`, which {route} requires.", f.called()), s);
        }
    }

    /// Compares a form's inputs with what the route it leads to expects.
    fn form(&mut self, attrs: &'p [(String, Span, Attr)], post: bool, kids: &'p [Node], route: Option<&'p Route>, s: Span) {
        let Some((_, at, Attr::Str(parts))) = attrs.iter().find(|a| a.0 == "action") else {
            self.err("OP503", "A form needs an `action`.", s);
            return;
        };
        if !post && parts.iter().any(|p| matches!(p, Part::Lit(l) if l.contains('?'))) {
            self.err("OP506", "Browsers replace what comes after `?` here with the inputs of the form.", *at).help =
                Some("Send it with a hidden input, like `<input type=\"hidden\" name=\"sort\" value={sort}>`.".into());
        }
        // An address that leads nowhere is an error of its own.
        let Some(route) = route else { return };
        let (method, empty) = (&route.method, vec![]);
        let (kind, fields) = route.input.as_ref().map_or(("", &empty), |i| (i.kind.as_str(), &i.cols));
        if kind == "body" {
            self.err("OP506", "This route expects JSON, which a form cannot send.", s).help = Some("Use `form { ... }` in the route.".into());
            return;
        }
        for (n, at) in sortables(kids) {
            let list = fields.iter().any(|f| f.called() == n && matches!(bare(&f.ty), Ty::List(_)));
            if !list {
                self.err("OP507", format!("`{method} {}` has no list named `{n}`, so the order gets lost.", route.path), at).help = Some(format!("Declare it there, like `form {{ {n}: [Id<Task>] max 200 }}`."));
            } else if !post || !attrs.iter().any(|a| a.0 == "live") {
                self.err("OP507", "This order is only sent by a form with `method=\"post\"` and `live`.", at).help = Some("Write `<form method=\"post\" action=\"...\" live>`.".into());
            }
        }
        let mut form = Sent { markup: &self.markup, open: false, off: HashSet::new() };
        let found = form.inputs(kids, false);
        let (open, off) = (form.open, form.off);
        if route.work.is_some() && !(post && attrs.iter().any(|a| a.0 == "live")) {
            self.err("OP506", format!("`{method} {}` needs `work`, which only a `live` form does.", route.path), *at).help = Some("Write `<form method=\"post\" action=\"...\" live>`.".into());
        }
        if let Some(at) = locates(kids) {
            for n in ["lat", "lng"] {
                if !open && !found.iter().any(|i| i.name == n) {
                    self.err("OP507", format!("`locate` fills in `lat` and `lng`, and this form has no `{n}`."), at).help = Some(format!("Add `<input type=\"hidden\" name=\"{n}\"/>`."));
                }
            }
        }
        for i in &found {
            let n = i.name;
            let Some(f) = fields.iter().find(|f| f.called() == n) else {
                let known: Vec<_> = fields.iter().map(|f| f.called().to_string()).collect();
                self.unknown("OP506", &format!("field on `{method} {}`", route.path), n, i.s, &known);
                continue;
            };
            let base = bare(&f.ty);
            if is_file(f) != (i.kind == "file") {
                let (msg, help) = match is_file(f) {
                    true => (format!("`{n}` is a file, so its input needs `type=\"file\"`."), None),
                    false => (format!("This input sends a file, but `{method} {}` takes {} there.", route.path, show(&f.ty)), Some("Declare it as `Image max 5000000` or `Upload max 5000000`.".into())),
                };
                self.err("OP506", msg, i.s).help = help;
                continue;
            }
            if *base == Ty::Secret && i.kind != "password" {
                self.err("OP302", format!("`{n}` is a Secret, so its input needs `type=\"password\"`."), i.s);
            }
            let item = if let Ty::List(t) = base { bare(t) } else { base };
            if i.kind == "number" && !i.step && matches!(item, Ty::Float | Ty::Decimal(1..)) {
                let step = if let Ty::Decimal(places) = item { format!("0.{:0>1$}", 1, *places as usize) } else { "any".into() };
                self.err("OP506", "Without a `step`, browsers only accept whole numbers here.", i.s).help = Some(format!("Add `step=\"{step}\"`."));
            }
            if *base == Ty::Bool {
                // A box is only sent when it is ticked, so what it sends has to mean yes.
                let box_ = i.kind == "checkbox";
                let wrong = match i.value {
                    Some(Some(v)) if parse::yes_or_no(v).is_none() => Some(format!("`{v}` is not a yes or a no")),
                    Some(v) if box_ && v.and_then(parse::yes_or_no) != Some(true) => Some("A ticked box has to send a yes".into()),
                    _ => None,
                };
                if let Some(wrong) = wrong {
                    let help = if box_ { "Leave out `value`. For a box that starts out ticked, use `checked`." } else { "Send `true` or `false`." };
                    self.err("OP506", format!("{wrong}, and `{n}` is a Bool."), i.s).help = Some(help.into());
                }
            }
            if let Ty::List(_) = base {
                if i.kind == "checkbox" && i.value.is_none() {
                    self.err("OP506", "Without a `value`, a ticked box only sends `on`.", i.s).help = Some("Say what it stands for, like `value={color}`.".into());
                }
            } else if i.several {
                self.err("OP506", format!("This form can send several values for `{n}`, but `{method} {}` takes one.", route.path), i.s).help =
                    Some(match base {
                        Ty::Bool => "Use one checkbox and no hidden input. A box that is not ticked counts as false.".into(),
                        t => format!("To take them all, declare a list: `{n}: [{}] max 20`.", show(t)),
                    });
            }
        }
        for f in fields {
            if !open && needed(f) && !found.iter().any(|i| i.name == f.called()) {
                let d = self.err("OP506", format!("This form has no input named `{}`, which `{method} {}` requires.", f.called(), route.path), s);
                if off.contains(f.called()) {
                    d.help = Some("Browsers leave out an input that is `disabled`. Use `readonly`, or add a hidden input.".into());
                }
            }
        }
    }
}

/// What `PageInfo` has, for the third value of `page`.
const PAGE_INFO: [(&str, Ty); 6] =
    [("description", Ty::Text), ("image", Ty::Url), ("language", Ty::Language), ("address", Ty::Url), ("feed", Ty::Url), ("hidden", Ty::Bool)];

/// Checks a pattern the way the runtime makes it. Gives how many groups it has,
/// and how many steps a search takes at worst for each letter. Or says what is
/// wrong, and maybe what helps.
fn compiled(text: &str, whole: bool) -> Result<(usize, u64), (String, Option<&'static str>)> {
    let why = |e: String| {
        // The first lines show the pattern again, and the last one the reason.
        let last = e.lines().last().unwrap_or("").trim_start_matches("error: ").trim_end_matches('.');
        (last.to_string(), None)
    };
    let build = |p: &str| regex::RegexBuilder::new(p).size_limit(parse::PATTERN_SIZE).build();
    let groups = build(text).and_then(|r| if whole { build(&parse::whole(text)) } else { Ok(r) }).map_err(|e| match e {
        regex::Error::CompiledTooBig(_) => ("it is too large".into(), Some("`\\w`, `\\d` and `.` stand for the letters and digits of all languages. `[a-z0-9_]` and `[0-9]` are much smaller.")),
        e => why(e.to_string()),
    })?;
    let steps = steps(&regex_syntax::parse(text).map_err(|e| why(e.to_string()))?);
    if steps > MOST_STEPS {
        return Err(("it repeats too much".into(), Some("Check the length on its own, with `text.len()`.")));
    }
    Ok((groups.captures_len() - 1, steps))
}
/// Most steps for each letter. Longer texts need a pattern with fewer.
const MOST_STEPS: u64 = 5000;
/// One step for every part of a pattern, as often as it is repeated.
fn steps(h: &regex_syntax::hir::Hir) -> u64 {
    use regex_syntax::hir::HirKind::*;
    let all = |l: &[regex_syntax::hir::Hir]| l.iter().map(steps).fold(0, u64::saturating_add);
    1u64.saturating_add(match h.kind() {
        Empty | Look(_) | Class(_) => 0,
        Literal(l) => l.0.len() as u64,
        Repetition(r) => steps(&r.sub).saturating_mul(r.max.unwrap_or(r.min).max(1).into()),
        Capture(c) => steps(&c.sub),
        Concat(l) | Alternation(l) => all(l),
    })
}

/// The other site that an address leads to, like `https://example.com`. There
/// is none if a value could still change it. `only` says that no values follow.
fn site(first: &str, only: bool) -> Option<&str> {
    let from = ["https://", "http://"].iter().find(|p| first.starts_with(**p))?.len();
    let end = first[from..].find(['/', '?', '#']).map_or(first.len(), |n| from + n);
    let clean = end > from && first[from..end].bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b));
    (clean && (only || end < first.len())).then(|| &first[..end])
}

/// The path of an address, while it is being written.
struct AddressPath {
    /// Whether what comes next still belongs to it.
    on: bool,
    /// Whether it is one of this site.
    here: bool,
    /// Where it starts in `lit`, until the first value.
    start: Option<usize>,
    /// Whether a value in it can be empty or `..`. An id, for one, cannot.
    open: bool,
}
impl AddressPath {
    fn new(on: bool, here: bool, lit: &str) -> Self {
        AddressPath { on, here, start: on.then_some(lit.len()), open: false }
    }
    /// Adds text that is written in place. The path ends at `?` or `#`.
    fn fixed(&mut self, l: &str, raw: bool, o: &str, c: &mut String, lit: &mut String) {
        let text = |l: &str| if raw { l.to_string() } else { escape(l) };
        let (path, rest) = l.split_at(l.find(['?', '#']).unwrap_or(l.len()));
        lit.push_str(&text(path));
        if !rest.is_empty() {
            self.end(o, c, lit);
            lit.push_str(&text(rest));
        }
    }
    /// Gets ready for a value of this type.
    fn value(&mut self, t: &Ty, o: &str, c: &mut String, lit: &mut String) {
        let start = self.start.take().map(|n| lit.len() - n);
        flush(o, c, lit);
        if let Some(n) = start {
            _ = writeln!(c, "let {o}_at = {o}.len() - {n};");
        }
        self.open |= !matches!(t, Ty::Id(_) | Ty::Int | Ty::Float | Ty::Decimal(_) | Ty::Date | Ty::TimeOfDay | Ty::Zone | Ty::Language | Ty::Enum(_));
    }
    fn end(&mut self, o: &str, c: &mut String, lit: &mut String) {
        self.start = None;
        if std::mem::take(&mut self.on) && self.open {
            flush(o, c, lit);
            _ = writeln!(c, "rt::end_path(&mut {o}, {o}_at, {});", self.here);
        }
    }
}
/// An `else if` has a line of its own. That of the first `if` is there already.
fn later(i: usize, c: &Cond, open: String) -> String {
    if i == 0 { open } else { open.replacen("if ", &format!("if {}", lines::from(c.value().s.0)), 1) }
}
fn flush(o: &str, c: &mut String, lit: &mut String) {
    if !lit.is_empty() {
        _ = writeln!(c, "{o}.push_str({lit:?});");
        lit.clear();
    }
}

/// How exact each segment is. Sorts fixed ones first, and those that take all
/// the rest of a path last.
fn params(r: &Route) -> Vec<u8> {
    r.segs.iter().map(|s| match s {
        Seg::Lit(_) => 0,
        s if s.is_rest() => 2,
        _ => 1,
    }).collect()
}

/// Whether a path has a segment for each one in the route, and `fits` each.
fn along<X>(r: &Route, segs: &[X], fits: impl Fn(&Seg, &X) -> bool) -> bool {
    let n = r.segs.len();
    let long = segs.len() == n || (segs.len() > n && r.segs.last().is_some_and(Seg::is_rest));
    long && segs.iter().enumerate().all(|(i, s)| fits(&r.segs[i.min(n - 1)], s))
}
fn goes_to(r: &Route, segs: &[(String, Vec<Ty>)]) -> bool {
    // A list can be the whole last segment, and only where the route has one.
    let list = |values: &[Ty]| values.iter().any(|v| matches!(v, Ty::List(_)));
    let last = segs.iter().position(|(text, values)| list(values) && text == "\0").is_none_or(|n| n + 1 == segs.len());
    last && along(r, segs, |r, (text, values)| match (r, values.as_slice()) {
        (Seg::Lit(l), []) => l == text,
        (s, _) if s.is_rest() => !list(values) || text == "\0",
        (_, v) if list(v) => false,
        (Seg::Param(Param { ty: Ty::Text, .. }), _) => true,
        (Seg::Param(Param { ty: Ty::Int, limits, .. }), []) => {
            let end = |l: &Option<String>| l.as_ref().and_then(|n| n.parse::<i64>().ok());
            path_number(text).is_some_and(|n| end(&limits.min).is_none_or(|min| min <= n) && end(&limits.max).is_none_or(|max| n <= max))
        }
        (Seg::Param(Param { ty, .. }), [v]) => text == "\0" && (ty == v || *v == Ty::Err),
        _ => false,
    })
}
/// Whether a file can be what an address leads to once it has its values.
fn could_be(path: &str, segs: &[(String, Vec<Ty>)]) -> bool {
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    parts.len() == segs.len() && parts.iter().zip(segs).all(|(part, (text, _))| {
        let mut fixed = text.split('\0');
        let Some(mut rest) = part.strip_prefix(fixed.next().unwrap_or("")) else { return false };
        let Some(end) = fixed.next_back() else { return rest.is_empty() };
        for f in fixed {
            let Some(n) = rest.find(f) else { return false };
            rest = &rest[n + f.len()..];
        }
        rest.ends_with(end)
    })
}

/// Where JSON comes from. Visitors can send anything, so there the program says
/// how long each text may be. All of an answer from a service has one limit.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum From {
    Request,
    /// A request that a service signed.
    Signed,
    Column,
    Service,
    /// The program itself, which gives it to a job.
    Job,
}

/// Largest file that a form can take or a program can give, in bytes, and all of them together.
const LARGEST_FILE: u64 = 25_000_000;
const LARGEST_FORM: u64 = 100_000_000;
/// Most records in a list that another service answers with.
const MOST_ANSWERS: usize = 10_000;
static NOTHING: Expr = Expr { k: E::None, s: (0, 0) };

/// Whether a form sends files for this field.
fn is_file(c: &Column) -> bool {
    let t = bare(&c.ty);
    matches!(if let Ty::List(t) = t { t } else { t }, Ty::Upload | Ty::Image)
}
/// How a test makes up a file.
const SAMPLES: &str = "Make one up: `sample_file(\"prices.csv\", \"desk;100\")` has a name and a text, and `sample_image(\"cat.png\")` is a small picture.";
/// A text without any values in it.
pub(crate) fn literal(e: &Expr) -> Option<&str> {
    match &e.k {
        E::Str(parts) => match &parts[..] {
            [] => Some(""),
            [Part::Lit(l)] => Some(l),
            _ => None,
        },
        _ => None,
    }
}
/// Rust for the way in which a service signs what it sends.
fn signer(how: &str, header: bool, time: Option<&str>) -> Option<String> {
    match (how, time) {
        (_, Some(t)) => (asked::is_header(how) && asked::is_header(t) && t != how).then(|| format!("Timed({how:?}, {t:?})")),
        _ if header => asked::is_header(how).then(|| format!("Header({how:?})")),
        ("stripe", _) => Some("Stripe".into()),
        ("slack", _) => Some("Slack".into()),
        ("standard", _) => Some("Standard".into()),
        _ => None,
    }
}
/// Whether `e` is a setting.
fn server_says(e: &Expr) -> bool {
    matches!(&e.k, E::Field(b, ..) if matches!(&b.k, E::Name(n) if n == "settings"))
}

/// Whether a form or an address is refused without this field.
fn needed(f: &Column) -> bool {
    match &f.ty {
        Ty::Opt(_) | Ty::Bool => false,
        Ty::List(_) => f.limits.min.as_ref().is_some_and(|n| n != "0"),
        _ => true,
    }
}

/// A name for which a form sends something.
struct Input<'p> {
    name: &'p str,
    s: Span,
    kind: &'p str,
    /// What it sends, if it says so, and if that is written in place.
    value: Option<Option<&'p str>>,
    /// Whether it says which numbers it takes.
    step: bool,
    /// Whether the form can send more than one value with this name.
    several: bool,
    /// One of many is sent, like with radio buttons.
    choice: bool,
}
/// What a form sends, as far as the program shows it.
struct Sent<'a, 'p> {
    /// The values in pages that are markup themselves.
    markup: &'a HashSet<Span>,
    /// Whether some of the form comes from elsewhere, so that a missing input
    /// cannot be proven.
    open: bool,
    /// Inputs that browsers leave out, because they are `disabled`.
    off: HashSet<&'p str>,
}
impl<'p> Sent<'_, 'p> {
    /// The named inputs, each name once for every place it comes up in. `off` says
    /// that something around them is `disabled`.
    fn inputs(&mut self, nodes: &'p [Node], off: bool) -> Vec<Input<'p>> {
        let mut out: Vec<Input> = vec![];
        // Adds what comes after or inside of what is already there.
        let add = |out: &mut Vec<Input<'p>>, more: Vec<Input<'p>>| {
            for mut new in more {
                for old in out.iter_mut().filter(|old| old.name == new.name && !(old.choice && new.choice)) {
                    (old.several, new.several) = (true, true);
                }
                out.push(new);
            }
        };
        for n in nodes {
            match n {
                Node::Text(_) => {}
                Node::Ex(e) => self.open |= self.markup.contains(&e.s),
                Node::For(_, kids) => {
                    let mut all = self.inputs(kids, off);
                    all.iter_mut().for_each(|i| i.several |= !i.choice);
                    add(&mut out, all);
                }
                Node::If(turns, no) => {
                    // Only one of them is there.
                    let mut all: Vec<_> = turns.iter().flat_map(|t| self.inputs(&t.1, off)).collect();
                    all.extend(self.inputs(no, off));
                    let old = out.len();
                    for new in all {
                        let twice = out[..old].iter().any(|i| i.name == new.name && !(i.choice && new.choice));
                        out[..old].iter_mut().filter(|i| i.name == new.name).for_each(|i| i.several |= twice);
                        out.push(Input { several: new.several || twice, ..new });
                    }
                }
                Node::Elem { name, attrs, kids, .. } => {
                    let get = |k: &str| attrs.iter().find(|a| a.0 == k);
                    let text = |k: &str| {
                        get(k).map(|a| match &a.2 {
                            Attr::Str(p) => match p.as_slice() {
                                [Part::Lit(s)] => (Some(s.as_str()), a.1),
                                _ => (None, a.1),
                            },
                            _ => (None, a.1),
                        })
                    };
                    let off = off || get("disabled").is_some_and(|a| !matches!(a.2, Attr::Ex(_)));
                    if ["input", "textarea", "select", "button", "guest"].contains(&name.as_str()) {
                        let kind = if name == "guest" { "hidden" } else { text("type").and_then(|t| t.0).unwrap_or("text") };
                        match text("name") {
                            Some((Some(n), _)) if off => _ = self.off.insert(n),
                            // These only do something with a script.
                            _ if ["button", "reset"].contains(&kind) => {}
                            Some((Some(n), s)) => {
                                let new = Input {
                                    name: n,
                                    s,
                                    kind,
                                    value: text("value").map(|v| v.0),
                                    step: get("step").is_some(),
                                    several: (name == "select" || kind == "file") && get("multiple").is_some(),
                                    choice: name == "button" || (name == "input" && ["radio", "submit", "image"].contains(&kind)),
                                };
                                add(&mut out, vec![new]);
                            }
                            Some((None, _)) => self.open |= !off,
                            None => {}
                        }
                    }
                    let inner = self.inputs(kids, off);
                    add(&mut out, inner);
                }
            }
        }
        out
    }
}

/// The field that a `sortable` names.
fn sorts(v: &Attr) -> Option<&str> {
    match v {
        Attr::Str(p) => match &p[..] {
            [Part::Lit(name)] if !name.is_empty() => Some(name),
            _ => None,
        },
        _ => None,
    }
}
/// The number in a path, as the server reads it: `7` and `-7`, but not `+7`, `007` or `-0`.
fn path_number(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    text.parse().ok().filter(|_| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && (!digits.starts_with('0') || text == "0"))
}
/// Where a form has a button that fills in where someone is.
fn locates(nodes: &[Node]) -> Option<Span> {
    nodes.iter().find_map(|n| match n {
        Node::Elem { attrs, kids, .. } => attrs.iter().find(|a| a.0 == "locate").map(|a| a.1).or_else(|| locates(kids)),
        Node::For(_, kids) => locates(kids),
        Node::If(all, no) => all.iter().map(|a| &a.1).chain([no]).find_map(|k| locates(k)),
        Node::Text(_) | Node::Ex(_) => None,
    })
}
/// All of those in a form, and where they are.
fn sortables(nodes: &[Node]) -> Vec<(&str, Span)> {
    let mut out = vec![];
    for n in nodes {
        match n {
            Node::Text(_) | Node::Ex(_) => {}
            Node::For(_, kids) => out.extend(sortables(kids)),
            Node::If(turns, no) => out.extend(turns.iter().flat_map(|t| sortables(&t.1)).chain(sortables(no))),
            Node::Elem { attrs, kids, .. } => {
                out.extend(attrs.iter().filter(|a| a.0 == "sortable").filter_map(|a| Some((sorts(&a.2)?, a.1))));
                out.extend(sortables(kids));
            }
        }
    }
    out
}

fn awaits(u: &Uses) -> bool {
    u.names.iter().any(|(n, _)| ["db.read", "db.write", "auth", "cookies", "http.read", "http.write", "mail", "jobs", "programs"].contains(&n.as_str()))
}

// ---- whole program ------------------------------------------------------------

/// Points `Row` at an enum where that is what the name means.
fn settle(t: &mut Ty, enums: &HashSet<String>) {
    match t {
        Ty::Row(n) if enums.contains(n) => *t = Ty::Enum(n.clone()),
        Ty::List(t) | Ty::Opt(t) => settle(t, enums),
        Ty::Map(k, v) => {
            settle(k, enums);
            settle(v, enums);
        }
        _ => {}
    }
}
fn settle_all(p: &mut Program, src: &str) {
    if src.contains("PageInfo") {
        let col = |(name, ty): (&str, Ty)| Column {
            name: name.into(), s: (0, 0), ty: opt(ty), end: 0, limits: Limits::default(), items: Limits::default(), unique: false, cascade: false, free: None, default: None, other: None, kept: None,
        };
        let cols = PAGE_INFO.map(col).into();
        p.tables.push(Table {
            name: "PageInfo".into(), s: (0, 0), other: None, theirs: false, place: None, key: Key::default(), owner: None, nobody: None, rules: vec![], cols,
            indexes: vec![], uniques: vec![], gone: vec![], stored: false, end: 0,
        });
    }
    let enums: HashSet<String> = p.enums.iter().map(|e| e.name.clone()).collect();
    fn stmts(b: &mut [Stmt], e: &HashSet<String>) {
        for s in b {
            match s {
                Stmt::Let { ty: Some(t), .. } => settle(t, e),
                Stmt::If(all, no) => {
                    all.iter_mut().for_each(|a| stmts(&mut a.1, e));
                    stmts(no, e);
                }
                Stmt::For(_, body) => stmts(body, e),
                _ => {}
            }
        }
    }
    p.tables.iter_mut().flat_map(|t| &mut t.cols).chain(&mut p.settings).for_each(|c| settle(&mut c.ty, &enums));
    p.guests.iter_mut().filter_map(|g| g.takes.as_mut()).for_each(|t| settle(&mut t.0, &enums));
    for f in &mut p.funcs {
        f.params.iter_mut().for_each(|p| settle(&mut p.2, &enums));
        settle(&mut f.ret, &enums);
        stmts(&mut f.body, &enums);
    }
    for r in &mut p.routes {
        if let Some(Takes { cols, of: Some((name, _)), .. }) = &mut r.input {
            *cols = p.tables.iter().find(|t| t.name == *name && !t.stored).map_or(vec![], |t| t.cols.clone());
        }
        r.input.iter_mut().flat_map(|i| &mut i.cols).for_each(|c| settle(&mut c.ty, &enums));
        stmts(&mut r.body, &enums);
    }
    for (s, _) in p.first.iter_mut().flat_map(|f| &mut f.1) {
        stmts(std::slice::from_mut(s), &enums);
    }
    for c in p.tests.iter_mut().flat_map(|t| &mut t.1) {
        if let Check::Do(s, _) = c {
            stmts(std::slice::from_mut(s), &enums);
        }
    }
}

/// The function that reads one value from text.
fn from_text(t: &Ty) -> String {
    match t {
        Ty::Text => "rt::in_text".into(),
        Ty::Secret => "rt::in_secret".into(),
        Ty::SecretKey => "rt::in_key".into(),
        Ty::PrivateKey => "rt::in_private_key".into(),
        Ty::Int => "rt::in_int".into(),
        Ty::Id(_) => "rt::in_id".into(),
        Ty::Float => "rt::in_float".into(),
        Ty::Decimal(n) => format!("rt::in_decimal::<{n}>"),
        Ty::Email => "|s| rt::in_email(cx.arena, s)".into(),
        Ty::Date => "rt::in_date".into(),
        Ty::TimeOfDay => "rt::in_time_of_day".into(),
        Ty::Zone => "rt::in_zone".into(),
        Ty::Language => "rt::in_language".into(),
        Ty::Enum(e) => format!("rt::in_choice::<E_{e}>"),
        Ty::Upload => "rt::in_upload".into(),
        Ty::Image => "rt::in_image".into(),
        _ => "rt::in_bool".into(),
    }
}
/// Rust that reads one field of a form or an address.
fn from_form(c: &Column) -> String {
    let (n, input) = (c.called(), if is_file(c) { "files" } else { "input" });
    match &c.ty {
        Ty::Bool => format!("rt::ticked(input, {n:?})?"),
        Ty::List(t) => format!("rt::several(cx.arena, {input}, {n:?}, {}, {})?", c.limits.max.as_deref().unwrap_or("i64::MAX"), from_text(t)),
        Ty::Opt(t) => format!("rt::maybe({input}, {n:?}, {})?", from_text(t)),
        t => format!("rt::need({input}, {n:?}, {})?", from_text(t)),
    }
}
/// The function that reads one value from JSON.
pub(crate) fn from_json(t: &Ty, l: &Limits) -> String {
    match t {
        Ty::Opt(t) => from_json(t, l),
        Ty::List(t) => format!("|j| j.list({}, {})", l.max.as_deref().unwrap_or("i64::MAX"), from_json(t, &Limits::default())),
        Ty::Row(n) => format!("T_{n}::read"),
        Ty::Bool => "Json::bool".into(),
        Ty::Int => "Json::int".into(),
        Ty::Id(_) => "Json::id".into(),
        Ty::Time => "Json::time".into(),
        Ty::Ended => "Ended::read".into(),
        Ty::TimeOfDay => "Json::time_of_day".into(),
        Ty::Email => "Json::email".into(),
        Ty::Float => "|j| rt::in_float(j.number()?)".into(),
        Ty::Decimal(n) => format!("|j| rt::in_decimal::<{n}>(j.number_or_text()?)"),
        t => format!("|j| {}(j.text()?)", from_text(t)),
    }
}
/// Rust that reads a whole record from JSON.
fn reader(name: &str, cols: &[Column]) -> String {
    let places: String = cols.iter().map(|c| format!("let mut c_{} = None; ", c.name)).collect();
    let arms: String = cols.iter().map(|c| format!("{1:?} => j.member(&mut c_{0}, {1:?}, {2}), ", c.name, c.called(), from_json(&c.ty, &c.limits))).collect();
    let fields: String = cols.iter().map(|c| match c.ty {
        Ty::Opt(_) => format!("c_{0}: c_{0}.flatten(), ", c.name),
        _ => format!("c_{0}: rt::given({1:?}, c_{0})?, ", c.name, c.called()),
    }).collect();
    format!("impl<'a> {name}<'a> {{\nfn read(j: &mut Json<'a>) -> Result<Self, Bad> {{ {places}j.object(|j, n| match n {{ {arms}_ => j.skip() }})?; Ok(Self {{ _p: PhantomData, {fields}}}) }}\n}}\n")
}

/// Rust that checks the limits of the value `v`. `None` if it has none.
pub(crate) fn limit(t: &Ty, l: &Limits, items: &Limits, v: &str) -> Option<String> {
    let any = l.min.is_some() || l.max.is_some();
    let size = |most: &str| format!("{v}, {}, {}", l.min.as_deref().unwrap_or("0"), l.max.as_deref().unwrap_or(most));
    let range = |n: &dyn Fn(&str) -> String| {
        let one = |l: &Option<String>| l.as_ref().map_or("None".into(), |l| format!("Some({})", n(l)));
        format!("rt::check_range({v}, {}, {})", one(&l.min), one(&l.max))
    };
    match t {
        Ty::Opt(t) => limit(t, l, items, "v").map(|c| format!("{v}.map_or(Ok(()), |v| {c})")),
        Ty::List(t) => {
            let count = any.then(|| format!("rt::check_count({})", size("i64::MAX")));
            let each = limit(t, items, &Limits::default(), "v").map(|c| format!("rt::check_each({v}, |v| {c})"));
            match (count, each) {
                (Some(a), Some(b)) => Some(format!("{a}.and_then(|_| {b})")),
                (a, b) => a.or(b),
            }
        }
        Ty::Row(_) => Some(format!("{v}.check()")),
        Ty::Secret => Some(format!("rt::check_secret({})", size(LONGEST_SECRET))),
        Ty::Upload | Ty::Image => Some(format!("rt::check_size({})", size("i64::MAX"))),
        Ty::SecretKey => Some(format!("rt::check_key({v}, {}, {})", l.min.clone().unwrap_or(SHORTEST_KEY.to_string()), l.max.as_deref().unwrap_or(LONGEST_SECRET))),
        _ if !any => None,
        Ty::Text => Some(format!("rt::check_len({})", size("i64::MAX"))),
        Ty::Int => Some(range(&|n| format!("{n}i64"))),
        Ty::Float => Some(range(&|n| format!("{n}f64"))),
        Ty::Decimal(places) => Some(range(&|n| format!("Decimal::<{places}>({})", parse::decimal(n, *places).unwrap_or(0)))),
        _ => None,
    }
}
/// Rust that checks all limits of a record.
fn checker(name: &str, cols: &[Column]) -> String {
    let all: String = cols.iter().filter_map(|c| {
        let given = Limits { min: Some("1".into()), max: Some(LONGEST_GIVEN.into()) };
        let limits = if *bare(&c.ty) == Ty::SecretKey { &given } else { &c.limits };
        let l = limit(&c.ty, limits, &c.items, &format!("self.c_{}", c.name))?;
        Some(format!("rt::at({:?}, {l})?; ", c.called()))
    }).collect();
    format!("impl {name}<'_> {{ fn check(&self) -> Result<(), Bad> {{ {all}Ok(()) }} }}\n")
}

/// `id` is the type of one, for the row of a table. `equal` says whether two of
/// these can be compared.
fn structure(name: &str, cols: &[Column], id: Option<Ty>, equal: bool) -> String {
    let derive = if equal { ", PartialEq" } else { "" };
    let mut s = format!("#[derive(Clone, Copy{derive})]\npub struct {name}<'a> {{ _p: PhantomData<&'a ()>, ");
    if let Some(t) = id {
        _ = write!(s, "c_id: {}, ", rust(&t));
    }
    for c in cols {
        _ = write!(s, "c_{}: {}, ", c.name, rust(&c.ty));
    }
    s + "}\n"
}

pub fn check(p: &mut Program, src: &str, files: &[Public], place: &dyn Fn(usize) -> String, within: &dyn Fn(usize) -> String) -> (Made, Vec<Diag>) {
    settle_all(p, src);
    let p = &*p;
    let mut by_path: HashMap<_, Paths> = HashMap::new();
    for (i, r) in p.routes.iter().enumerate() {
        by_path.entry(r.method.as_str()).or_default().add(&r.segs, i);
    }
    let mut g = Gen {
        p,
        // The first of a name counts, as it does for whoever reads the program.
        by_table: p.tables.iter().rev().map(|t| (t.name.as_str(), t)).collect(),
        by_column: p.tables.iter().rev().flat_map(|t| t.cols.iter().rev().map(|c| ((t.name.as_str(), c.name.as_str()), c))).collect(),
        by_func: p.funcs.iter().rev().map(|f| (f.name.as_str(), f)).collect(),
        ordered: vec![],
        by_setting: p.settings.iter().enumerate().rev().map(|(i, c)| (c.name.as_str(), i)).collect(),
        receivers: vec![],
        texted: HashSet::new(),
        by_service: p.services.iter().enumerate().rev().map(|(i, v)| (v.name.as_str(), i)).collect(),
        by_program: p.programs.iter().enumerate().rev().map(|(i, v)| (v.name.as_str(), i)).collect(),
        by_path,
        src,
        files,
        diags: vec![],
        queries: vec![],
        numbers: HashMap::new(),
        here: None,
        bodies: BTreeMap::new(),
        sent: HashSet::new(),
        compared: HashSet::new(),
        patterns: vec![],
        grouped: HashSet::new(),
        strange: HashSet::new(),
        far: HashSet::new(),
        readable: BTreeSet::new(),
        taken: BTreeSet::new(),
        leaves: BTreeSet::new(),
        frames: BTreeSet::new(),
        full: false,
        xml: false,
        markup: HashSet::new(),
        from: 0,
        action: None,
        live: false,
        keeps: p.routes.iter().any(|r| matches!(Gen::keeps(r), Some(Ok(())))),
        kept: vec![None; p.routes.len()],
        drawn: None,
        lists: (vec![], vec![]),
        copies: (vec![], vec![]),
        mails: false,
        mailing: HashSet::new(),
        running: HashSet::new(),
        goes_on: HashSet::new(),
        picks: None,
        moved: None,
        answered: None,
        unsaid: HashSet::new(),
        tokens: calls(p, "auth", "token") || calls(p, "auth", "redeem"),
        purposes: vec![],
        unused: false,
        sending: None,
        names: Names::default(),
        needs: vec![],
        rights: HashMap::new(),
        reach: HashMap::new(),
        place: None,
        account: None,
        writes: false,
        turns: vec![],
        copied: vec![],
        used: BTreeMap::new(),
        meant: BTreeSet::new(),
        called: BTreeSet::new(),
        lacks: HashMap::new(),
        calls: HashMap::new(),
        spare: vec![],
        loops: 0,
        count: 0,
        ret: Ret::Test,
        adds: false,
    };
    g.declarations();
    g.guests();
    let mut out = String::from(
        "// Generated by oplang. Edit the .opl source instead.\n#![forbid(unsafe_code)]\n#![allow(warnings, arithmetic_overflow, unconditional_panic)]\nuse rt::*;\nuse std::marker::PhantomData;\n\n",
    );

    for e @ Enum { name: n, choices: vs, .. } in &p.enums {
        let arms: String = vs.iter().map(|v| format!("E_{n}::V_{} => {:?}, ", v.name, v.text())).collect();
        let back: String = vs.iter().map(|v| format!("{:?} => Some(E_{n}::V_{}), ", v.text(), v.name)).collect();
        let all: String = vs.iter().map(|v| format!("V_{}, ", v.name)).collect();
        _ = write!(out, "#[derive(Clone, Copy, PartialEq)]\npub enum E_{n} {{ {all}}}\nimpl Choice for E_{n} {{\nfn name(self) -> &'static str {{ match self {{ {arms}}} }}\nfn parse(s: &str) -> Option<Self> {{ match s {{ {back}_ => None }} }}\n}}\n");
        if let Some(v) = vs.first() {
            _ = writeln!(out, "impl Blank for E_{n} {{ const BLANK: Self = E_{n}::V_{}; }}", v.name);
        }
        if e.has_steps() {
            let then = |v: &Choice| v.then.iter().map(|t| format!("E_{n}::V_{}, ", t.0)).collect::<String>();
            let next: String = vs.iter().map(|v| format!("E_{n}::V_{} => &[{}], ", v.name, then(v))).collect();
            _ = writeln!(out, "impl E_{n} {{ fn next(self) -> &'static [Self] {{ match self {{ {next}}} }} }}");
        }
    }

    g.late();
    g.texts();
    for f in &p.funcs {
        g.here = Some(loads::Place::Func(f.name.clone()));
        g.writes = f.uses.names.iter().any(|u| u.0 == "db.write");
        g.names = Names::default();
        if f.job.is_some() {
            g.job_code(f, &mut out);
            continue;
        }
        g.ret = Ret::Func { ty: f.ret.clone(), awaits: awaits(&f.uses) };
        let mut params = String::new();
        for (n, s, t) in &f.params {
            let v = g.declare(n, *s, t.clone(), false);
            _ = write!(params, ", {v}: {}", rust(t));
        }
        let body = g.block(&f.body);
        if f.ret != Ty::Unit && !Gen::returns(&f.body) {
            g.err("OP110", format!("`{}` can end without returning {}.", f.name, show(&f.ret)), f.end);
        }
        g.check_effects(&f.uses, &format!("`{}`", f.name), Some(&f.name));
        let (kw, ret, tail) = match awaits(&f.uses) {
            true => ("async fn", format!("Result<{}, Stop>", rust(&f.ret)), "Ok(())"),
            false => ("fn", rust(&f.ret), ""),
        };
        let tail = if f.ret == Ty::Unit { tail } else { "" };
        g.done(&body);
        _ = write!(out, "{kw} f_{}<'a>(cx: &'a Ctx<'a>{params}) -> {ret} {{\n{body}{tail}}}\n", f.name);
    }

    for (i, r) in p.routes.iter().enumerate() {
        g.route(i, r, &mut out);
    }
    g.both_ends();
    g.flow();
    g.confirmed();
    g.indexes();
    g.spoken();
    g.suggested();
    let first = g.first_rows(within);
    g.dispatch(&mut out);
    out.push_str(&first.0);

    // The rows that a test adds, and the people that it makes up, are not in the program
    // that goes online. That one is built without all of this.
    const ONLY_TESTS: &str = "#[cfg(debug_assertions)]\n";
    // What a test knows of the page that it opened last.
    const SEEN: [(&str, Ty, &str); 4] = [("status", Ty::Int, "0i64"), ("text", Ty::Text, "\"\""), ("html", Ty::Text, "\"\""), ("leads_to", Ty::Text, "\"\"")];
    let (mut names, mut turns, mut bodies) = (String::new(), String::new(), String::new());
    for (i, (name, lines)) in p.tests.iter().enumerate() {
        g.ret = Ret::Test;
        g.writes = true;
        g.names = Names::default();
        g.here = Some(loads::Place::Test(i));
        let mut b = String::new();
        let first = lines.iter().find_map(|a| if let Check::Step { s, .. } | Check::Say { s, .. } | Check::End { s, .. } | Check::Lost { s, .. } = a { Some(*s) } else { None });
        if let Some(s) = first {
            b.push_str("let w = w.as_mut().expect(\"a test that opens pages has a server\");\n");
            for (n, ty, none) in SEEN {
                let v = g.declare(n, s, ty, false);
                _ = writeln!(b, "let mut {v} = {none};");
            }
        }
        // Rows that no page has shown yet, and where the first of them comes from.
        let mut unseen = None;
        for a in lines {
            // What ends the test there says which line it was.
            let mut at = |s: Span, text: &str| _ = writeln!(b, "at = {:?};", format!("{}: {text}", place(s.0)));
            match a {
                Check::Assert(e) => {
                    at(e.s, &one_line(src, &p.comments, e.s));
                    let c = g.want(e, &Ty::Bool);
                    let (mut asked, mut sought) = (vec![], vec![]);
                    crate::walk::expr(e, &mut |e| match &e.k {
                        E::Name(n) if SEEN.iter().any(|s| s.0 == n) => asked.push(n),
                        E::Str(parts) => sought.extend(parts.iter().filter_map(|p| if let Part::Lit(l) = p { Some(l) } else { None })),
                        _ => {}
                    });
                    let why = if first.is_none() || asked.is_empty() { "untrue()".into() } else { format!("unlike(&rt::Seen {{ status: v_status, text: v_text, html: v_html, leads_to: v_leads_to }}, &{asked:?}, &{sought:?})") };
                    _ = writeln!(b, "if !({c}) {{ return Err(rt::{why}); }}");
                }
                Check::Step { who, method, to, fields, s } => {
                    at(*s, &one_line(src, &p.comments, (s.0, to.s.1)));
                    g.visit_page(who, method, to, fields, *s, &mut b);
                    unseen = None;
                }
                Check::Say { who, lines, s } => {
                    at(*s, &one_line(src, &p.comments, (s.0, lines.s.1)));
                    g.says(who, lines, *s, &mut b);
                    unseen = Some(*s);
                }
                Check::End { who, code, with, s } => {
                    at(*s, &one_line(src, &p.comments, (s.0, code.s.1)));
                    g.ends(who, code, with, *s, &mut b);
                    unseen = Some(*s);
                }
                Check::First(s) => {
                    at(*s, "first_rows");
                    if p.first.is_none() {
                        g.err("OP101", "This program has no `first_rows`.", *s);
                    } else if !std::ptr::eq(a, &lines[0]) {
                        g.err("OP204", "`first_rows` is the first line of a test, because these rows only come into an empty database.", *s);
                    } else if first.is_some() {
                        b.push_str("w.first_rows::<Program>()?;\n");
                    }
                    unseen = Some(*s);
                }
                Check::Lost { who, s } => {
                    at(*s, &one_line(src, &p.comments, *s));
                    g.loses(who, *s, &mut b);
                    unseen = Some(*s);
                }
                Check::Do(line, s) => {
                    at(*s, &one_line(src, &p.comments, *s).chars().take(200).collect::<String>());
                    g.adds = true;
                    let code = g.stmt(line);
                    g.adds = false;
                    b.push_str(&code);
                    let used = std::mem::take(&mut g.used);
                    unseen = unseen.or(used.iter().find(|u| u.0.starts_with("db.")).map(|u| *u.1));
                    for (e, s) in used.into_iter().filter(|u| !IN_TESTS.contains(&u.0)) {
                        g.err("OP204", format!("A test cannot use `{e}`. Before it opens a page, it only works out values and adds rows."), s);
                    }
                }
            }
            for (e, s) in std::mem::take(&mut g.used) {
                g.err("OP204", format!("An `assert` cannot use `{e}`. It looks at what a page says, or at a function that only computes."), s);
            }
        }
        if let Some(s) = unseen {
            g.err("OP204", "No page is opened after this, so nothing shows whether this is right.", s).help = Some("Open one, like `as ann get \"/\"`, and look at its `text`.".into());
        }
        _ = write!(names, "({:?}, {}), ", flat(name), first.is_some());
        _ = write!(turns, "{i} => test_{i}(cx, w).await, ");
        let body = format!(
            "{ONLY_TESTS}async fn test_{i}<'a>(cx: &'a Ctx<'a>, w: &mut Option<rt::World>) -> Result<(), String> {{\nlet mut at = \"\";\nlet done: Result<(), Stop> = async {{\n{b}Ok(())\n}}.await;\ndone.map_err(|why| rt::ended(at, why))\n}}\n"
        );
        g.done(&body);
        bodies.push_str(&body);
    }
    g.tested();
    if !names.is_empty() {
        _ = write!(out, "{ONLY_TESTS}const TESTS: &'static [(&'static str, bool)] = &[{names}];\n{ONLY_TESTS}async fn test<'a>(cx: &'a Ctx<'a>, n: usize, w: &mut Option<rt::World>) -> Result<(), String> {{ match n {{ {turns}_ => Ok(()) }} }}\n");
    }
    out.push_str("}\n");
    out.push_str(&first.1);
    out.push_str(&bodies);
    for (i, (text, whole, steps)) in g.patterns.iter().enumerate() {
        _ = writeln!(out, "static P{i}: LazyLock<Pattern> = LazyLock::new(|| rt::pattern({text:?}, {whole}, {steps}));");
    }
    for (i, c) in p.settings.iter().enumerate() {
        _ = writeln!(out, "static S{i}: Setting<{}> = Setting::new();", rust(&c.ty).replace("'a", "'static"));
    }
    for (i, v) in p.services.iter().enumerate() {
        _ = writeln!(out, "static V{i}: Service = Service::new({:?});", v.name);
    }
    for (i, v) in p.programs.iter().enumerate() {
        _ = writeln!(out, "static G{i}: Runs = Runs::new({:?}, {}, {}, More {{ input: {}, terminal: {}, memory: {}, processors: {}, gives: &{:?}, fresh: {} }});",
            v.name, v.most * 60, v.silent * 60, v.input, v.terminal, v.memory, v.processors, v.gives.iter().map(|g| (&g.0, g.2)).collect::<Vec<_>>(), v.env.iter().any(|e| matches!(e.2.k, E::Name(_))));
    }
    for t in &p.tables {
        let (name, of) = (&t.name, Ty::Row(t.name.clone()));
        let id = (t.stored && t.key.kind != Kind::None).then(|| Ty::Id(t.name.clone()));
        let equal = g.no_equal(&of).is_none() && g.needs_whole(name, false);
        out.push_str(&structure(&format!("T_{name}"), &t.cols, id.clone(), equal));
        if t.stored {
            let key = match t.key.kind {
                Kind::Uuid => "Uuid",
                Kind::Text => "&'a str",
                _ => "i64",
            };
            _ = writeln!(out, "pub type K_{name}<'a> = {key};");
            if name == "User" && id.is_some() {
                out.push_str("impl Someone for T_User<'_> { fn who(&self) -> Who { rt::who(self.c_id) } }\n");
            }
        } else if g.readable.contains(&(name.clone(), From::Column)) {
            let blank: String = t.cols.iter().map(|c| format!("c_{}: Blank::BLANK, ", c.name)).collect();
            _ = writeln!(out, "impl Blank for T_{name}<'_> {{ const BLANK: Self = Self {{ _p: PhantomData, {blank}}}; }}");
        }
        if g.no_json(&of).is_none() && g.needs_whole(name, true) {
            let id = if id.is_some() { vec![("id", "id")] } else { vec![] };
            let mut body = String::new();
            // What the database calls a column is nobody else's business.
            for (i, (n, sent)) in id.into_iter().chain(t.cols.iter().map(|c| (c.name.as_str(), if t.stored { &c.name } else { c.called() }))).enumerate() {
                let lead = if i == 0 { "{" } else { "," };
                let sent = sent.replace('\\', "\\\\").replace('"', "\\\"");
                _ = write!(body, "o.push_str({:?}); self.c_{n}.json(o, exact); ", format!("{lead}\"{sent}\":"));
            }
            let open = if body.is_empty() { "o.push('{'); " } else { "" };
            _ = writeln!(out, "impl ToJson for T_{name}<'_> {{ fn json(&self, o: &mut Buf, exact: bool) {{ {open}{body}o.push('}}'); }} }}");
        }
    }
    let seen = g.loads(&mut out);
    out = unmarked(&out);
    debug_assert!(!out.contains(['\u{2}', '\u{3}']), "What stands for a record is still in here");
    // A form can have files in it, and they never come from JSON.
    let json: BTreeSet<&String> = g.readable.iter().map(|r| &r.0).chain(g.taken.iter().filter(|t| t.1 == "body").map(|t| &t.0)).collect();
    for t in &p.tables {
        let name = format!("T_{}", t.name);
        if json.contains(&t.name) {
            out.push_str(&reader(&name, &t.cols));
        }
        if json.contains(&t.name) || g.taken.iter().any(|x| x.0 == t.name) {
            out.push_str(&checker(&name, &t.cols));
        }
    }
    let (mut out, made) = lines::taken(&out, within);
    _ = writeln!(out, "static MADE: rt::Made = {made};\nfn main() -> std::process::ExitCode {{ rt::main::<Program>(&MADE) }}");
    g.unneeded();
    g.diags.sort_by_key(|d| d.span);
    g.diags.dedup_by(|a, b| a.span == b.span && a.msg == b.msg);
    let programs = !p.programs.is_empty();
    let given = g.who_gives();
    let jobs = programs || p.funcs.iter().any(|f| f.job.is_some());
    // Also a function that is never called can take such a key.
    let signs = out.contains("PrivateKey<");
    (Made { seen, given, answers: g.kept, rust: out, jobs, programs, patterns: !g.patterns.is_empty(), signs, outside: g.mails || !p.services.is_empty(), stores: jobs || g.mails || p.tables.iter().any(|t| t.stored && t.place.is_none()), away: !p.databases.is_empty(), kept: p.tables.iter().flat_map(|t| &t.cols).find_map(|c| c.kept).map(|k| k.0) }, g.diags)
}
/// Finds what has the same `id` as something else on the page, where one of the two is
/// `live`. Only one of the ways through an `if` is there. Gives whether it is in a `for`.
fn twins<'p>(nodes: &'p [Node], turns: bool, seen: &mut Vec<(&'p str, bool)>, wrong: &mut Vec<(&'p str, Span, bool)>) {
    for n in nodes {
        match n {
            Node::Elem { attrs, kids, .. } => {
                let live = attrs.iter().any(|a| a.0 == "live");
                let id = attrs.iter().find_map(|a| match &a.2 {
                    Attr::Str(parts) if a.0 == "id" => if let [Part::Lit(id)] = &parts[..] { Some((id.as_str(), a.1)) } else { None },
                    _ => None,
                });
                if let Some((id, s)) = id {
                    if turns && live || seen.iter().any(|x| x.0 == id && (x.1 || live)) {
                        wrong.push((id, s, turns && live));
                    }
                    seen.push((id, live));
                }
                twins(kids, turns, seen, wrong);
            }
            Node::For(_, kids) => twins(kids, true, seen, wrong),
            Node::If(all, no) => {
                let before = seen.len();
                let mut after = vec![];
                for kids in all.iter().map(|a| &a.1).chain([no]) {
                    twins(kids, turns, seen, wrong);
                    after.extend(seen.drain(before..));
                }
                seen.append(&mut after);
            }
            Node::Text(_) | Node::Ex(_) => {}
        }
    }
}
/// Says that a page reads the account of who is signed in, if it does more with that
/// than to look for what is theirs. Otherwise it would change with every new account.
fn shows(body: &[Stmt], who: &str, q: usize) -> String {
    let is = |e: &Expr| matches!(&e.k, E::Name(n) if n == who);
    let (mut more, mut only) = (false, vec![]);
    for s in body {
        crate::walk::stmt_if(s, &mut |e| {
            match &e.k {
                E::Db(_, q) => only.extend(q.whom.iter().filter_map(|w| w.who.as_ref()).filter(|w| is(w)).map(|w| w.s)),
                E::Field(on, n, _) if n == "id" && is(on) => return false,
                _ => more |= is(e) && !only.contains(&e.s),
            }
            true
        });
    }
    if more { format!("cx.shows(&Q{q});\n") } else { String::new() }
}

/// Whether the program calls `auth.token(...)`, for example.
fn calls(p: &Program, ns: &str, name: &str) -> bool {
    let mut found = false;
    for s in p.routes.iter().flat_map(|r| &r.body).chain(p.funcs.iter().flat_map(|f| &f.body)) {
        crate::walk::stmt(s, &mut |e| found |= matches!(&e.k, E::Call(f, _) if matches!(&f.k, E::Field(b, m, _) if m == name && matches!(&b.k, E::Name(n) if n == ns))));
    }
    found
}

/// What a setting is called on the server. There, names like `NAME` and `HOST`
/// already mean something else.
pub fn env_name(n: &str) -> String {
    format!("APP_{}", n.to_ascii_uppercase())
}

impl<'p> Gen<'p> {
    /// Rust that reads the settings when the server starts.
    fn settings(&mut self, out: &mut String) {
        out.push_str("fn settings(cx: &Settings) {\n");
        for (i, c) in self.p.settings.iter().enumerate() {
            let base = bare(&c.ty);
            let default = match &c.default {
                None if c.ty != *base => "Some(None)".into(),
                None => "None".into(),
                Some(Expr { k: E::Str(parts), .. }) if *base == Ty::Email => {
                    let text = if let [Part::Lit(l)] = &parts[..] { l.as_str() } else { "" };
                    format!("Some({:?})", parse::small(text).collect::<String>())
                }
                // Whatever is wrong with it, `columns` has said.
                Some(e) => format!("Some({})", self.quiet(|g| g.want(e, base))),
            };
            // Where a database is can be long, and nobody has to guess it.
            let far = self.p.databases.iter().any(|d| d.setting.0 == c.name);
            let limits = if far { Limits { min: Some("1".into()), max: c.limits.max.clone().or_else(|| Some("2000".into())) } } else { c.limits.clone() };
            let check = limit(base, &limits, &Limits::default(), "v").map_or(String::new(), |l| format!(" {l}?;"));
            let v = if c.ty == *base { "v" } else { "Some(v)" };
            let name = env_name(&c.name);
            let call = match base {
                Ty::SecretKey if far => format!("address(&S{i}, {name:?}"),
                Ty::SecretKey => format!("key(&S{i}, {name:?}"),
                Ty::PrivateKey => format!("private_key(&S{i}, {name:?}"),
                _ => format!("read(&S{i}, {name:?}, {default}"),
            };
            _ = writeln!(out, "cx.{call}, |s| {{ let v = ({})(s)?;{check} Ok({v}) }});", from_text(base));
        }
        out.push_str("}\n");
    }

    /// What a setting that has to be given is in a test. That never depends on the server.
    fn made_up(&self, n: usize, c: &Column) -> Option<(String, String)> {
        if c.default.is_some() || c.ty != *bare(&c.ty) {
            return None;
        }
        let end = |l: &Option<String>| l.as_ref().and_then(|l| l.parse::<f64>().ok());
        let (min, max) = (end(&c.limits.min), end(&c.limits.max));
        // One that has to be longer than any setting can be is a mistake, which has been said.
        let min = min.map(|m| if matches!(c.ty, Ty::Text | Ty::SecretKey) { m.min(LONGEST_SETTING) } else { m });
        let long = |usual: f64| usual.max(min.unwrap_or(0.0)).min(max.unwrap_or(f64::MAX)) as usize;
        let value = match &c.ty {
            Ty::Text if self.p.services.iter().any(|s| server_says(&s.address) && matches!(&s.address.k, E::Field(_, n, _) if *n == c.name)) => {
                // The address of a service, which is one that nobody ever has.
                let all = ["https://test.invalid", "https://a.invalid", "https://a"];
                let fits = all.into_iter().find(|a| max.is_none_or(|m| a.len() as f64 <= m))?;
                format!("{fits}{}", "/".chars().chain("a".chars().cycle()).take((min.unwrap_or(0.0) as usize).saturating_sub(fits.len())).collect::<String>())
            }
            // Where a program is. A test never starts one, but it has to be a path.
            Ty::Text if self.p.programs.iter().any(|r| matches!(&r.path.k, E::Field(_, n, _) if server_says(&r.path) && *n == c.name)) => "/test".chars().chain("test".chars().cycle()).take(long(5.0)).collect(),
            Ty::Text => "test".chars().cycle().take(long(4.0)).collect(),
            // Each another one, or a mistake with two of them would work.
            Ty::SecretKey => char::from(b'a' + (n % 26) as u8).to_string().repeat(long(32.0)),
            // The runtime makes a key for this when it is a test.
            Ty::PrivateKey => "made up for a test".into(),
            Ty::Email => "test@example.com".into(),
            Ty::Bool => "false".into(),
            Ty::Date => "2026-01-01".into(),
            Ty::TimeOfDay => "12:00".into(),
            Ty::Zone => "Europe/Paris".into(),
            Ty::Language => "en".into(),
            Ty::Enum(e) => self.p.choices(e)?.first()?.name.clone(),
            // The end that is nearest to 1, as it was written.
            _ if min.is_some_and(|m| m > 1.0) => c.limits.min.clone()?,
            _ if max.is_some_and(|m| m < 1.0) => c.limits.max.clone()?,
            _ => "1".into(),
        };
        Some((env_name(&c.name), value))
    }

    /// Someone in a test opens a page or sends a form.
    fn visit_page(&mut self, who: &str, method: &str, to: &'p Expr, fields: &'p [(String, Span, Expr)], s: Span, b: &mut String) {
        let method = method.to_uppercase();
        b.push_str("{ let mut o = cx.buf();\n");
        self.action = None;
        match &to.k {
            E::Str(parts) if matches!(parts.first(), Some(Part::Lit(_))) => {
                let mut lit = String::new();
                self.link(parts, to.s, &method, "step", "o", b, &mut lit);
                flush("o", b, &mut lit);
            }
            _ => {
                let v = self.want(to, &Ty::Text);
                _ = writeln!(b, "o.push_str({v});");
            }
        }
        let input = self.action.take().map(|r| (r, r.input.as_ref()));
        let sends = |i: &Takes| i.kind == "form" || i.kind == "body";
        let takes = |n: &str| input.and_then(|i| i.1).filter(|i| sends(i)).and_then(|i| i.cols.iter().find(|c| c.called() == n));
        let json = input.is_some_and(|i| i.1.is_some_and(|i| i.kind == "body"));
        b.push_str(if json { "let mut all = cx.buf();\n" } else { "let mut all: Vec<(&str, &str)> = vec![];\n" });
        let files = input.and_then(|i| i.1).is_some_and(|i| sends(i) && i.cols.iter().any(is_file));
        if files {
            b.push_str("let mut files: Vec<(&str, Upload)> = vec![];\n");
        }
        let mut given = HashSet::new();
        for (n, at, e) in fields {
            if let Some((r, i)) = input {
                let Some(c) = takes(n) else {
                    let known: Vec<_> = i.iter().filter(|i| sends(i)).flat_map(|i| &i.cols).map(|c| c.called().to_string()).collect();
                    self.unknown("OP506", &format!("field on `{} {}`", r.method, r.path), n, *at, &known);
                    continue;
                };
                if is_file(c) {
                    let (t, v) = self.expr(e, None);
                    let sent = match &t {
                        Ty::Upload | Ty::Image => format!("files.push(({n:?}, {v}));"),
                        Ty::List(i) if matches!(**i, Ty::Upload | Ty::Image | Ty::Never) => format!("files.extend(({v}).iter().map(|u| ({n:?}, *u)));"),
                        Ty::Err => String::new(),
                        _ => {
                            self.err("OP105", format!("`{n}` is a file, this is {}.", show(&t)), e.s).help = Some(SAMPLES.into());
                            String::new()
                        }
                    };
                    _ = writeln!(b, "{sent}");
                    continue;
                }
                if json {
                    if !given.insert(n) {
                        self.err("OP506", format!("`{n}` is sent twice."), *at);
                    }
                    // Nobody can see a Secret, so a test writes it as text.
                    let of = if *bare(&c.ty) == Ty::Secret { &Ty::Text } else { &c.ty };
                    let v = self.want(e, of);
                    self.sendable(of, e.s);
                    let lead = if given.len() == 1 { "" } else { "," };
                    _ = writeln!(b, "all.push_str({:?}); {{ let t: {} = {v}; ToJson::json(&t, &mut all, false); }}", format!("{lead}\"{}\":", n.replace('\\', "\\\\").replace('"', "\\\"")), rust(of));
                    continue;
                }
            }
            // A Float has fewer digits than a Decimal can have, so those go as they are written.
            let written = match &e.k {
                E::Float(n) => Some(n.clone()),
                E::Neg(x) => if let E::Float(n) = &x.k { Some(format!("-{n}")) } else { None },
                _ => None,
            };
            if let Some(digits) = written.filter(|_| takes(n).is_some_and(|c| matches!(bare(&c.ty), Ty::Decimal(_)))) {
                _ = writeln!(b, "all.push(({n:?}, {digits:?}));");
                continue;
            }
            let (t, v) = self.expr(e, None);
            let (each, item) = match &t {
                Ty::List(i) => (format!("for t in {v}.iter().copied()"), (**i).clone()),
                t => (format!("for t in [{v}]"), t.clone()),
            };
            if t == Ty::Bool && input.is_none_or(|_| takes(n).is_some_and(|c| *bare(&c.ty) == Ty::Bool)) {
                // What a box sends that is checked. One that is not sends nothing.
                _ = writeln!(b, "if {v} {{ all.push(({n:?}, \"on\")); }}");
            } else if t == Ty::List(Box::new(Ty::Never)) {
                // A list without values sends nothing.
            } else if self.printable(&item, e.s, "a field") {
                _ = writeln!(b, "{each} {{ let mut o = cx.buf(); Put::text(&t, &mut o); all.push(({n:?}, o.into_bump_str())); }}");
            }
        }
        if let Some((r, Some(i))) = input.filter(|i| i.1.is_some_and(&sends)) {
            // JSON has to say more than a form, where a list that is empty is not there.
            let needed = |c: &Column| if json { !matches!(c.ty, Ty::Opt(_)) } else { needed(c) };
            for c in i.cols.iter().filter(|c| needed(c) && !fields.iter().any(|f| f.0 == c.called())) {
                self.err("OP506", format!("`{} {}` also needs `{}`.", r.method, r.path, c.called()), s);
            }
        }
        let signer = input.and_then(|i| match &i.0.access {
            Some(Access::SignedBy { how, header, time, key: Expr { k: E::Field(_, n, _), .. }, .. }) => signer(how, *header, time.as_deref()).map(|by| format!("Some((Signer::{by}, {:?}))", env_name(n))),
            _ => None,
        });
        let (sent, signer) = (if json { "Json(&all)" } else if files { "Files(&all, &files)" } else { "Form(&all)" }, signer.unwrap_or("None".into()));
        _ = writeln!(b, "let seen = w.step(cx, {who:?}, {method:?}, &o, Sends::{sent}, {signer}).await?; (v_status, v_text, v_html, v_leads_to) = (seen.status, seen.text, seen.html, seen.leads_to); }}");
    }

    /// What `migrate` puts into a new database: for the rest of `impl App`, and a function.
    fn first_rows(&mut self, place: &dyn Fn(usize) -> String) -> (String, String) {
        let (p, src) = (self.p, self.src);
        let Some((s, lines)) = &p.first else { return Default::default() };
        (self.ret, self.writes, self.names, self.here) = (Ret::Test, true, Names::default(), Some(loads::Place::First));
        let mut b = String::new();
        for (line, s) in lines {
            _ = writeln!(b, "at = {:?};", format!("{}: {}", place(s.0), one_line(src, &p.comments, *s).chars().take(200).collect::<String>()));
            self.adds = true;
            let code = self.stmt(line);
            self.adds = false;
            b.push_str(&code);
            for (e, s) in std::mem::take(&mut self.used).into_iter().filter(|u| u.0 != "secrets" && !IN_TESTS.contains(&u.0)) {
                self.err("OP204", format!("`first_rows` cannot use `{e}`. It only works out values and adds rows, and nobody visits the site yet."), s);
            }
        }
        // All that they fill, also in functions, and whether they ask for a setting.
        let (mut next, mut seen, mut tables, mut settings) = (lines.iter().map(|l| &l.0).collect::<Vec<_>>(), HashSet::new(), vec![], false);
        while let Some(line) = next.pop() {
            crate::walk::stmt(line, &mut |e| match &e.k {
                E::Name(n) if n == "settings" => settings = true,
                E::Call(c, _) => if let E::Name(n) = &c.k {
                    next.extend(self.by_func.get(n.as_str()).filter(|f| seen.insert(&f.name)).iter().flat_map(|f| &f.body));
                },
                E::Db(op, q) if op == "insert" => tables.extend(self.table(&q.table).filter(|t| t.stored).map(|t| (t, e.s))),
                _ => {}
            });
        }
        if tables.is_empty() {
            self.err("OP204", "This adds no rows.", *s).help = Some("Add some, like `db.insert(Page { title: \"Welcome\" })`, or leave out `first_rows`.".into());
        }
        if let Some((t, s)) = tables.iter().find(|t| t.0.theirs || t.0.place.is_some()) {
            self.err("OP204", format!("Another program takes care of `{}`, so this one does not put the first rows in it.", t.name), *s);
        }
        let mut names: Vec<String> = tables.iter().map(|t| t.0.sql()).collect();
        names.sort();
        names.dedup();
        let code = format!("async fn first<'a>(cx: &'a Ctx<'a>) -> Result<(), String> {{\nlet mut at = \"\";\nlet done: Result<(), Stop> = async {{\n{b}Ok(())\n}}.await;\ndone.map_err(|why| rt::ended(at, why))\n}}\n");
        self.done(&code);
        (format!("const FIRST: &'static [&'static str] = &{names:?};\nconst FIRST_ASKS: bool = {settings};\nasync fn first<'a>(cx: &'a Ctx<'a>) -> Result<(), String> {{ first(cx).await }}\n"), code)
    }

    /// Tests run without a server, so a setting without a default has no value
    /// there. Looks in the tests, and in every function that they reach.
    fn tested(&mut self) {
        let p = self.p;
        let open: HashSet<&str> = p.settings.iter().filter(|c| c.default.is_none() && !matches!(c.ty, Ty::Opt(_) | Ty::SecretKey | Ty::PrivateKey)).map(|c| c.name.as_str()).collect();
        if open.is_empty() {
            return;
        }
        let funcs: HashMap<&str, &'p Func> = p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
        // Functions to look in, and where the test calls the first of them.
        let (mut next, mut seen, mut found) = (vec![], HashSet::new(), vec![]);
        let mut look = |e: &'p Expr, by: Option<(&'p Func, Span)>, next: &mut Vec<(&'p Func, Span)>| match &e.k {
            E::Field(b, n, _) if matches!(&b.k, E::Name(s) if s == "settings") && open.contains(n.as_str()) => found.push((n, by, e.s)),
            E::Call(c, _) => if let E::Name(n) = &c.k {
                next.extend(funcs.get(n.as_str()).filter(|f| seen.insert(&f.name)).map(|f| (*f, by.map_or(e.s, |b| b.1))));
            },
            _ => {}
        };
        p.tests.iter().flat_map(|t| &t.1).for_each(|c| crate::walk::check(c, &mut |e| look(e, None, &mut next)));
        while let Some((f, at)) = next.pop() {
            f.body.iter().for_each(|s| crate::walk::stmt(s, &mut |e| look(e, Some((f, at)), &mut next)));
        }
        for (n, by, s) in found {
            let (what, s) = match by {
                None => (format!("`settings.{n}` has"), s),
                Some((f, at)) => (format!("`{}` reads `settings.{n}`, which has", f.name), at),
            };
            self.err("OP204", format!("{what} no value in a test, because no server sets it."), s).help =
                Some("Give it a default, or let the function take the value as a parameter.".into());
        }
    }

    fn people(&self) -> People {
        self.people_for(None)
    }
    /// The same, for a token that is about this.
    fn people_for(&self, about: Option<&[Part]>) -> People {
        let Some(t) = self.table("User") else {
            // That there is none has been said.
            return People { table: String::new(), id: String::new(), key: "", password: String::new(), email: String::new(), others: String::new(), typed: "" };
        };
        let of = |c: &str| format!("u.\"{}\"", t.column(c));
        let key = sql::pg_key(t.key.kind);
        // A token that went to a number is worth nothing once that is another one.
        let others = self.receivers.iter().filter(|(why, c)| about.is_some_and(|about| picked::alike(why, about)) && t.cols.iter().any(|x| x.name == *c)).map(|(_, c)| *c);
        let others = others.collect::<BTreeSet<_>>().into_iter().map(|c| format!(" || ' ' || coalesce({}::text, '')", of(c))).collect();
        match t.theirs {
            // There, both can be missing. Then nothing fits the password.
            true => People {
                table: t.sql(), id: of("id"), key, password: format!("coalesce({}::text, '{NO_PASSWORD}')", of("password")), email: format!("coalesce({}::text, '')", of("email")), others, typed: "$1",
            },
            false => People { table: t.sql(), id: "u.id".into(), key, password: of("password"), email: of("email"), others, typed: "$1::text" },
        }
    }
    /// Adds a query that gives someone from there.
    fn user(&mut self, sql: String) -> usize {
        match self.table("User") {
            Some(t) => self.rows_of(sql, t, "u."),
            None => self.query(sql),
        }
    }
    /// The query that finds the user behind a session.
    fn session(&mut self) -> usize {
        let u = self.people();
        self.user(format!("SELECT {COLUMNS} FROM op_session s JOIN {} u ON {} = s.user_id WHERE s.token = $1 AND s.expires > now() AND s.password = {}", u.table, u.id, u.now()))
    }

    fn route(&mut self, i: usize, r: &'p Route, out: &mut String) {
        self.ret = Ret::Route;
        self.writes = r.uses.names.iter().any(|u| u.0 == "db.write");
        self.here = Some(loads::Place::Route(i));
        self.names = Names::default();
        let mut params = String::new();
        for (i, seg) in r.segs.iter().enumerate() {
            if let Seg::Param(Param { name, s, ty: t, end, limits }) = seg {
                self.check_type(t, *s);
                let rest = matches!(t, Ty::List(t) if **t == Ty::Text);
                if rest && i + 1 < r.segs.len() {
                    self.err("OP103", "A list takes all the rest of a path, so nothing can follow it.", *s);
                } else if !rest && !matches!(t, Ty::Id(_) | Ty::Int | Ty::Text | Ty::Err) {
                    self.err("OP103", "A path parameter is an Id, Int or Text, or `[Text]` for all the rest of the path.", *s);
                } else {
                    self.limits(limits, t, *s);
                    self.any_number(name, t, limits, *s, *end);
                }
                let v = self.declare(name, *s, t.clone(), false);
                let last = name.rsplit('_').next().unwrap_or(name);
                // A `key` alone is mostly the name of something.
                if *t == Ty::Text && like_a_key(last) && !["key", "keys", "pass"].contains(&name.as_str()) && !is_open(name) {
                    self.secret_in_path(name, *s);
                }
                _ = write!(params, ", {v}: {}", rust(t));
            }
        }
        let what = format!("`{} {}`", r.method, r.path);
        let mut body = String::new();
        if let Some(s) = r.work {
            if r.method == "GET" || !matches!(r.access, Some(Access::Public(_))) {
                self.err("OP300", "`work` is for what anyone can send, so for a POST with `access public`.", s).help = Some("Leave it out here.".into());
            }
            body.push_str("cx.worked()?;\n");
        }
        match &r.access {
            None => {
                self.err("OP300", format!("{what} does not say who may use it."), r.s).help =
                    Some("Add `access public`, `access signed_in(user)`, or `access signed_by(...)` for what another service sends.".into());
            }
            Some(Access::Public(None) | Access::SignedBy { .. }) => {}
            Some(Access::Public(Some((n, s)))) => {
                self.needs_user(*s);
                let v = self.declare(n, *s, opt(Ty::SignedIn), false);
                let q = self.session();
                body.push_str(&shows(&r.body, n, q));
                _ = writeln!(body, "let {v}: Option<T_User<'a>> = cx.session(&Q{q}, R{q}).await?;");
            }
            Some(Access::SignedIn(n, s, when)) => {
                self.needs_user(*s);
                let v = self.declare(n, *s, Ty::SignedIn, false);
                let q = self.session();
                body.push_str(&shows(&r.body, n, q));
                _ = writeln!(body, "let {v}: T_User<'a> = cx.session(&Q{q}, R{q}).await?.ok_or(Stop::SignIn)?;");
                if let Some(e) = when {
                    let c = self.want(e, &Ty::Bool);
                    for (e, s) in std::mem::take(&mut self.used) {
                        self.err("OP204", format!("An access rule cannot use `{e}`."), s);
                    }
                    _ = writeln!(body, "if !({c}) {{ return Err(Stop::Forbidden); }}");
                }
            }
        }
        if let Some(Access::SignedBy { how, header, time, s, key }) = &r.access {
            let by = signer(how, *header, time.as_deref()).unwrap_or_else(|| {
                if time.as_ref() == Some(how) {
                    self.err("OP300", "The signature and the time are in two headers.", *s).help = Some("Leave out the second one if the service signs no time.".into());
                } else if *header {
                    self.err("OP300", "The name of a header has small letters here, like `\"x-hub-signature-256\"`.", *s);
                } else {
                    self.err("OP300", format!("There is no way of signing called `{how}`."), *s).help =
                        Some("Use `stripe`, `slack`, `standard` for standardwebhooks.com, or the header that has the signature, like `signed_by(\"x-hub-signature-256\", settings.github_key)`. If the time is signed too, name its header after that: `signed_by(\"x-signature\", \"x-timestamp\", settings.hook_key)`.".into());
                }
                String::new()
            });
            if !server_says(key) {
                self.err("OP300", "The key comes from `settings`.", key.s).help = Some("Declare it like `settings { hook_key: SecretKey }`, and write `settings.hook_key` here.".into());
            }
            let key = self.want(key, &Ty::SecretKey);
            // The line itself says that it uses this key.
            self.used.clear();
            if r.method == "GET" {
                self.err("OP300", "A service signs what it sends, and GET sends nothing.", *s).help = Some("Use POST.".into());
            }
            if r.input.as_ref().is_some_and(|i| i.cols.iter().any(is_file)) {
                self.err("OP300", "What a service signs cannot have files in it.", *s);
            }
            _ = writeln!(body, "cx.signed_by(Signer::{by}, {key})?;");
        }
        if let Some((n, per, s)) = &r.limit {
            if matches!(r.access, Some(Access::SignedBy { .. })) {
                self.err("OP300", "A service sends what it has to say, however often that is. What this refuses is lost.", *s).help = Some("Leave out the `limit`.".into());
            }
            _ = writeln!(body, "cx.limited({i}, {n}, rt::Per::{per:?}, {})?;", matches!(r.access, Some(Access::SignedIn(..))));
        }
        if let Some(Takes { kind, s, cols, of }) = &r.input {
            let (ty, name) = match of {
                None => (Ty::Input(i), format!("In{i}")),
                Some((n, ns)) => {
                    let known = self.table(n);
                    if known.is_some_and(|t| t.stored) {
                        self.err("OP403", format!("{n} is a table, so people could fill in every column of it."), *ns).help =
                            Some("Declare a `type` with the fields that they may choose, and use that.".into());
                    } else {
                        self.check_type(&Ty::Row(n.clone()), *ns);
                    }
                    // Everything about it is an error of its own already.
                    let t = if known.is_some_and(|t| !t.stored) { Ty::Row(n.clone()) } else { Ty::Err };
                    (t, format!("T_{n}"))
                }
            };
            // Once for each type, and not for each route that takes it.
            let signed = matches!(r.access, Some(Access::SignedBy { .. }));
            if of.as_ref().is_none_or(|o| self.taken.insert((o.0.clone(), kind.clone(), signed))) {
                self.columns(cols, kind, signed);
                for c in cols.iter().filter(|c| kind == "query" && *bare(&c.ty) == Ty::Secret) {
                    self.err("OP302", "A Secret in the address would end up in logs and history.", c.s).help = Some("Use a POST form.".into());
                }
            }
            if (r.method == "GET") != (kind == "query") {
                self.err("OP103", format!("`{kind}` does not work on {}.", r.method), *s).help =
                    Some("GET routes take `query`, others take `form` or `body`.".into());
            }
            if of.is_none() {
                out.push_str(&(structure(&name, cols, None, false) + &checker(&name, cols)));
                if kind == "body" {
                    out.push_str(&reader(&name, cols));
                }
            }
            let read = if kind == "body" {
                format!("cx.json_body({name}::read)?")
            } else {
                let fields: String = cols.iter().map(|c| format!("c_{}: {}, ", c.name, from_form(c))).collect();
                let number = |n: &Option<String>| n.as_ref().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
                let most = cols.iter().filter(|c| is_file(c)).map(|c| match bare(&c.ty) {
                    Ty::List(_) => number(&c.limits.max).saturating_mul(number(&c.items.max)),
                    _ => number(&c.limits.max),
                }).fold(0, u64::saturating_add);
                if most > LARGEST_FORM {
                    self.err("OP306", format!("This form can send {} MB at once.", most.div_ceil(1_000_000)), *s).help = Some(format!("Lower the limits, so that all files together are at most {} MB.", LARGEST_FORM / 1_000_000));
                }
                let input = if cols.iter().any(is_file) { format!("(input, files) = cx.upload({most}).await?") } else { format!("input = cx.{kind}()?") };
                format!("{{ let {input}; {name} {{ _p: PhantomData, {fields}}} }}")
            };
            let v = format!("v_{kind}");
            if self.find(kind).is_some() {
                self.err("OP102", format!("`{kind}` already exists here."), *s);
            }
            self.names.add(kind, Var { ty, code: v.clone(), var: false, token: false, number: None, made: false, known: false, seen: None, rows: false, at: s.0 });
            _ = writeln!(body, "let {v} = {read}; {v}.check()?;");
        }
        // After everything that counts or refuses a request, and before all that costs time.
        if matches!(Self::keeps(r), Some(Ok(()))) {
            let fields: Vec<&str> = r.input.iter().flat_map(|i| &i.cols).map(|c| c.called()).collect();
            _ = writeln!(body, "if KEEP_{i} {{ if let Some(kept) = cx.kept({i}, &{fields:?}).await {{ return Ok(kept); }} }}");
        }
        self.no_programs(r);
        if jobs::uses(&r.uses, "mail") || self.texting(&r.body) || self.led(&r.body, &self.mailing).is_some_and(|(n, _)| self.by_func.get(n).is_some_and(|f| jobs::uses(&f.uses, "http.write"))) || jobs::uses(&r.uses, "jobs") && self.led(&r.body, &self.mailing).is_some() {
            match &r.access {
                Some(Access::Public(_)) => body.push_str("cx.anyone_mails()?;\n"),
                Some(Access::SignedIn(who, s, Some(e))) if self.picks.get_or_insert_with(|| Picks::new(self.p)).picked(who, *s, e) => body.push_str("cx.some_mail();\n"),
                _ => {}
            }
        }
        body.push_str(&self.block(&r.body));
        if !Self::returns(&r.body) {
            self.err("OP110", format!("{what} can end without a reply."), r.end).help = Some("Return `page(...)`, `redirect(...)` or `json(...)`.".into());
        }
        if r.method == "GET" {
            for e in CHANGES {
                if let Some(s) = self.used.get(e).copied() {
                    self.err("OP303", format!("A GET route cannot use `{e}`, because any link could trigger it."), s).help = Some("Use a POST route and a form.".into());
                }
            }
        }
        self.check_effects(&r.uses, &what, None);
        self.unused_fields(r, &what);
        self.done(&body);
        _ = write!(out, "async fn r_{i}<'a>(cx: &'a Ctx<'a>{params}) -> Result<Reply<'a>, Stop> {{\n{body}}}\n");
    }

    /// Finds fields that a route takes and does nothing with. Whoever fills one in thinks
    /// that it is saved.
    fn unused_fields(&mut self, r: &'p Route, what: &str) {
        let Some(Takes { kind, cols, of, s }) = &r.input else { return };
        let mut used = HashSet::new();
        if self.fields_of(&r.body, kind, &mut used, &mut HashSet::new()) {
            return;
        }
        for c in cols.iter().filter(|c| !used.contains(c.name.as_str())) {
            let at = if of.is_some() { *s } else { c.s };
            self.err("OP108", format!("{what} takes `{}` and does nothing with it.", c.name), at).help = Some(if of.is_some() {
                format!("Use `{kind}.{}`, or give this route a `type` without it.", c.name)
            } else {
                format!("Use `{kind}.{}`, or take it out here and in the page that sends it.", c.name)
            });
        }
    }
    /// Which fields of `name` these lines ask for, also in the functions that get it.
    /// Says whether they need all of it.
    fn fields_of(&self, body: &'p [Stmt], name: &str, used: &mut HashSet<&'p str>, seen: &mut HashSet<(&'p str, usize)>) -> bool {
        let it = |e: &Expr| matches!(&e.k, E::Name(n) if n == name);
        let (mut all, mut given) = (false, vec![]);
        for s in body {
            crate::walk::stmt_if(s, &mut |e| match &e.k {
                E::Name(_) => {
                    all |= it(e);
                    true
                }
                E::Field(on, n, _) if it(on) => {
                    used.insert(n.as_str());
                    false
                }
                E::Call(f, args) if args.iter().any(it) => {
                    let func = if let E::Name(n) = &f.k { self.by_func.get(n.as_str()).copied() } else { None };
                    let Some(func) = func else { return true };
                    given.extend(args.iter().enumerate().filter(|(_, a)| it(a)).map(|(i, _)| (func, i)));
                    // What else it gets can have fields in it.
                    args.iter().filter(|a| !it(a)).for_each(|a| crate::walk::expr_if(a, &mut |e| match &e.k {
                        E::Field(on, n, _) if it(on) => {
                            used.insert(n.as_str());
                            false
                        }
                        _ => {
                            all |= it(e);
                            true
                        }
                    }));
                    false
                }
                _ => true,
            });
        }
        all || given.into_iter().any(|(f, i)| match f.params.get(i) {
            Some((n, ..)) if seen.insert((&f.name, i)) => self.fields_of(&f.body, n, used, seen),
            _ => false,
        })
    }

    /// The route table, the schema, and the rest of `impl App`.
    fn dispatch(&mut self, out: &mut String) {
        let p = self.p;
        let shape = |r: &Route| -> Vec<String> {
            r.segs.iter().map(|s| match s {
                Seg::Lit(l) => l.clone(),
                s => if s.is_rest() { "{*}" } else { "{}" }.into(),
            }).collect()
        };
        let mut seen = HashSet::new();
        for r in &p.routes {
            if !seen.insert((r.method.clone(), shape(r))) {
                self.err("OP305", format!("Another route already handles `{} {}`.", r.method, r.path), r.s);
            }
            if r.path.starts_with("/_op") {
                self.err("OP305", "Paths starting with `/_op` are reserved.", r.s);
            }
            if r.method == "GET" && self.files.iter().any(|f| f.path == r.path) {
                self.err("OP305", format!("The file `public{}` already has this address.", r.path), r.s);
            }
        }
        let mut order: Vec<usize> = (0..p.routes.len()).collect();
        // Fixed segments win over parameters, so /notes/new beats /notes/{id}.
        order.sort_by_key(|i| params(&p.routes[*i]));
        let style = self.style();
        let mut head = match style.as_str() {
            "" => String::new(),
            s => format!("<link rel=\"stylesheet\" href=\"/_op/style.css?v={}\">", version(s.as_bytes())),
        };
        for f in ["/favicon.ico", "/favicon.png", "/favicon.svg"].iter().filter_map(|f| self.versioned(f)) {
            _ = write!(head, "<link rel=\"icon\" href=\"{f}\"{}>", if f.contains(".ico") { " sizes=\"32x32\"" } else { "" });
        }
        let (guests, ready) = self.guests_made();
        let mut files: Vec<(String, String)> = self.files.iter().map(|f| {
            (f.path.clone(), format!("File {{ path: {0:?}, kind: {1:?}, version: {2:?}, data: include_bytes!({3:?}) }},\n", f.path, f.kind, f.version, format!("../../public{}", f.path)))
        }).chain(ready).collect();
        // The server looks them up by their place.
        files.sort();
        let files: String = files.into_iter().map(|f| f.1).collect();
        let offline = p.routes.iter().any(|r| r.method == "GET" && r.path == "/offline" && matches!(r.access, Some(Access::Public(_))));
        if offline {
            _ = write!(head, "<script type=\"module\">{JOIN}</script>");
        }
        // After a form, Chrome also stops redirects to sites that are not in here.
        let form: String = self.leaves.iter().map(|l| format!(" {l}")).collect();
        let policy = format!("default-src 'none'; style-src 'self'; img-src 'self' https:; media-src 'self' https:; font-src 'self'; form-action 'self'{form}; base-uri 'none'; frame-ancestors 'none'");
        let shown: String = self.frames.iter().map(|l| format!(" {l}")).collect();
        let (policy, mut live_policy) = if shown.is_empty() { (policy.clone(), policy) } else { (format!("{policy}; frame-src{shown}"), format!("{policy}; frame-src{shown}")) };
        // A cage cannot leave this site either.
        if !p.guests.is_empty() {
            live_policy = if shown.is_empty() { format!("{live_policy}; frame-src 'self'") } else { format!("{live_policy} 'self'") };
        }
        // Only our own script, only if it is there word for word, and only on pages that need it.
        let live_policy = format!("{live_policy}; script-src 'sha256-{}'{}; connect-src 'self'", PRINT.trim(), if offline { format!(" 'sha256-{}'; worker-src 'self'", JOIN_PRINT.trim()) } else { String::new() });
        let policy = if offline { format!("{policy}; script-src 'sha256-{}'; worker-src 'self'", JOIN_PRINT.trim()) } else { policy };
        let login = p.routes.iter().any(|r| r.method == "GET" && r.path == "/login");
        let login = if login { "Some(\"/login\")" } else { "None" };
        let zones = self.queries.iter().any(|q| q.sql.split("AT TIME ZONE ").skip(1).any(|z| !z.starts_with("'UTC'")));
        let mut tables = sql::schema(p, None);
        if p.tables.iter().any(|t| t.stored && t.cols.iter().any(|c| *bare(&c.ty) == Ty::File)) || p.programs.iter().any(|v| !v.gives.is_empty()) {
            tables.push_str("rt::FILES_TABLE,\n");
        }
        if let Some(t) = self.table("User").filter(|_| self.tokens) {
            _ = writeln!(tables, "rt::tokens_table!({:?}, {}),", sql::pg_key(t.key.kind), sql::refs(t, !t.theirs));
        }
        if self.mails {
            tables.push_str("rt::MAIL_TABLE,\n");
        }
        if !p.programs.is_empty() || p.funcs.iter().any(|f| f.job.is_some()) {
            tables.push_str("rt::JOBS_TABLE,\n");
        }
        if !p.programs.is_empty() {
            tables.push_str("rt::PROGRAMS_TABLE,\n");
        }
        if p.first.is_some() {
            tables.push_str("rt::FIRST_TABLE,\n");
        }
        // Only the database can say whether these go with a table of someone else.
        let theirs = p.tables.iter().any(|t| t.theirs && t.place.is_none());
        let of = |away: Option<usize>| self.queries.iter().enumerate().filter(|q| q.1.away == away).map(|(i, _)| format!("&Q{i}, ")).collect::<String>();
        let queries = if theirs { of(None) } else { String::new() };
        let made_up: Vec<_> = p.settings.iter().enumerate().filter_map(|(n, c)| self.made_up(n, c)).collect();
        let gone: Vec<&String> = p.gone.iter().map(|g| &g.0).collect();
        _ = write!(out, "const HEAD: &str = {head:?};\nstruct Program;\nimpl App for Program {{\nconst STYLE: File = File {{ path: \"/_op/style.css\", kind: \"text/css; charset=utf-8\", version: {:?}, data: {style:?}.as_bytes() }};\nconst LOGIN: Option<&'static str> = {login};\nconst ZONES: bool = {zones};\nconst FULL: bool = {};\nconst SCRIPTED: bool = {};\nconst LIVE: &'static [Follow] = FOLLOWS;\nconst MADE_UP: &'static [(&'static str, &'static str)] = &{made_up:?};\nconst POLICY: &'static str = {policy:?};\nconst LIVE_POLICY: &'static str = {live_policy:?};\nconst PATTERNS: usize = {};\nconst MAIL: bool = {};\nconst CALLS: bool = {};\nconst FILES: &'static [File] = &[\n{files}];\nconst NEEDS: &'static Needs = &Needs {{ tables: &[\n{tables}], gone: &{gone:?}, queries: &[{queries}] }};\n", version(style.as_bytes()), self.full, self.live, self.patterns.len(), self.mails, !p.services.is_empty());
        if !p.databases.is_empty() {
            let all: String = p.databases.iter().enumerate().map(|(n, d)| {
                format!("Away {{ name: {:?}, setting: {:?}, tables: &[\n{}], asks: &[{}] }},\n", d.name, env_name(&d.setting.0), sql::schema(p, Some(n)), of(Some(n)))
            }).collect();
            let keys: String = p.databases.iter().filter_map(|d| self.by_setting.get(d.setting.0.as_str())).map(|i| format!("S{i}.find(), ")).collect();
            _ = write!(out, "const AWAY: &'static [Away] = &[\n{all}];\nfn addresses() -> Vec<Option<SecretKey<'static>>> {{ vec![{keys}] }}\n");
        }
        if p.funcs.iter().any(|f| f.name == "error_page") {
            out.push_str("fn error_page<'a>(cx: &'a Ctx<'a>, status: i64, message: &'a str) -> Option<Reply<'a>> { Some(f_error_page(cx, status, message)) }\n");
        }
        if !p.guests.is_empty() {
            _ = writeln!(out, "const GUESTS: &'static [Guest] = &[{guests}];");
        }
        if let Some(visits) = self.visits() {
            out.push_str(&visits);
        }
        if offline {
            _ = writeln!(out, "const OFFLINE: Option<&'static str> = Some({:?});", version(self.src.as_bytes()));
        }
        if !p.settings.is_empty() {
            self.settings(out);
        }
        if !p.services.is_empty() {
            self.services(out);
        }
        if !p.programs.is_empty() {
            self.programs(out);
        }
        self.jobs(out);
        out.push_str("async fn handle<'a>(cx: &'a Ctx<'a>) -> Result<Reply<'a>, Stop> {\nmatch (cx.method(), cx.path()?) {\n");
        for i in order {
            let r = &p.routes[i];
            let (mut pat, mut parse, mut args, mut when) = (vec![], String::new(), String::new(), vec![]);
            for (n, s) in r.segs.iter().enumerate() {
                match s {
                    Seg::Lit(l) => pat.push(format!("{l:?}")),
                    Seg::Param(Param { ty: ty @ Ty::List(_), limits, .. }) => {
                        pat.push(format!("p{n} @ .."));
                        when.push(format!("!p{n}.is_empty() && p{n}.iter().all(|p| !p.is_empty())"));
                        when.extend(limit(ty, limits, &Limits::default(), &format!("p{n}")).map(|fits| format!("{fits}.is_ok()")));
                        _ = write!(args, ", p{n}");
                    }
                    Seg::Param(Param { ty, limits, .. }) => {
                        // What does not fit can still belong to another route.
                        let other = matches!(ty, Ty::Id(t) if p.key(t) != Kind::Number);
                        let is = match ty {
                            Ty::Text => format!("!p{n}.is_empty()"),
                            _ if other => format!("rt::in_id::<{}>(p{n}).is_ok()", rust(ty)),
                            _ => format!("rt::in_path(p{n}).is_some()"),
                        };
                        when.push(match limit(ty, limits, &Limits::default(), "v") {
                            None => is,
                            Some(fits) if *ty == Ty::Text => format!("{is} && {{ let v: &str = p{n}; {fits}.is_ok() }}"),
                            Some(fits) => format!("rt::in_path(p{n}).is_some_and(|v| {fits}.is_ok())"),
                        });
                        pat.push(format!("p{n}"));
                        if other {
                            _ = write!(parse, "let p{n} = rt::in_id::<{}>(p{n}).map_err(|_| Stop::NotFound)?; ", rust(ty));
                        } else if *ty != Ty::Text {
                            _ = write!(parse, "let p{n} = rt::in_path(p{n}).ok_or(Stop::NotFound)?; ");
                        }
                        _ = write!(args, ", p{n}");
                    }
                }
            }
            let when = if when.is_empty() { String::new() } else { format!(" if {}", when.join(" && ")) };
            if p.visits.is_some() && r.method == "GET" {
                // Without the limits, or a page would count as another one when they change.
                let path: String = r.segs.iter().map(|s| match s {
                    Seg::Lit(l) => format!("/{l}"),
                    Seg::Param(p) => format!("/{{{}}}", p.name),
                }).collect();
                _ = write!(parse, "cx.route.set({:?}); ", if path.is_empty() { "/" } else { &path });
            }
            _ = writeln!(out, "(&Method::{}, [{}]){when} => {{ {parse}r_{i}(cx{args}).await }}", r.method, pat.join(", "));
        }
        out.push_str("_ => Err(Stop::NotFound),\n}\n}\n");
    }
    /// All `style` blocks together. The addresses in them have to lead somewhere.
    fn style(&mut self) -> String {
        let mut out = String::new();
        for &(from, to) in &self.p.styles {
            let mut at = from;
            // CSS makes no difference between large and small letters here.
            let low = self.src[from..to].to_ascii_lowercase();
            if let Some(n) = low.find("@import") {
                self.err("OP504", "Browsers do not load other styles here.", (from + n, from + n + 7)).help =
                    Some("Copy the CSS into a `style` block. For letters, put the file in the folder `public`: `@font-face { font-family: \"Inter\"; src: url(\"/inter.woff2\") }`.".into());
            }
            for (n, name) in low.match_indices("image-set(") {
                // Only those between its own parentheses, and not in `url("...")`.
                let depth = |c: char, d: &mut usize| match c {
                    '(' => { *d += 1; Some(*d) }
                    ')' => { *d = d.checked_sub(1)?; Some(*d) }
                    _ => Some(*d),
                };
                let inner = low[n + name.len()..].char_indices().scan(0, |d, (i, c)| depth(c, d).map(|d| (i, c, d)));
                if let Some((i, ..)) = inner.into_iter().find(|(_, c, d)| *d == 0 && matches!(c, '"' | '\'')) {
                    let at = from + n + name.len() + i;
                    self.err("OP504", "Without `url(...)`, this address is not checked.", (at, at + 1)).help = Some("Write `image-set(url(\"/logo.png\") 1x, url(\"/logo-large.png\") 2x)`.".into());
                }
            }
            while let Some(n) = low[at - from..].find("url(") {
                let start = at + n + 4;
                let font = low[at - from..start - from].rsplit('}').next().is_some_and(|b| b.contains("@font-face"));
                let rest = &self.src[start..to];
                let inner = rest.trim_start().trim_start_matches(['"', '\'']);
                let from = start + rest.len() - inner.len();
                let end = from + inner.find(['"', '\'', ')', ' ', '\n']).unwrap_or(inner.len());
                out.push_str(&self.src[at..from]);
                let (address, s) = (&self.src[from..end], (from, end));
                if font && !address.starts_with('/') {
                    self.err("OP504", "Browsers only load fonts from this site here.", s).help = Some("Put the file in the folder `public`, and write `url(\"/name.woff2\")`.".into());
                } else if address.starts_with("data:") {
                    self.err("OP504", "Browsers do not load `data:` addresses here.", s).help = Some("Put the file in the folder `public`, and write `url(\"/name.svg\")`.".into());
                } else if !address.starts_with('#') {
                    out.push_str(&self.fixed_address(address, s));
                } else {
                    out.push_str(address);
                }
                at = end;
            }
            out.push_str(self.src[at..to].trim_end());
            out.push('\n');
        }
        out.trim().into()
    }
}

/// A short text that changes with the content.
pub fn version(data: &[u8]) -> String {
    format!("{:x}", data.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)))
}
