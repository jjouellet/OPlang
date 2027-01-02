//! Source text to syntax tree. Strings and HTML are read straight from the
//! characters, everything else through one token of lookahead.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

pub type Span = (usize, usize);

/// A problem, in a form a program can act on.
#[derive(Debug, Clone)]
pub struct Diag {
    pub code: &'static str,
    pub msg: String,
    pub span: Span,
    pub help: Option<String>,
    /// Replacing this span with this text fixes the problem.
    pub edit: Option<(Span, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    Text,
    Email,
    Time,
    Date,
    TimeOfDay,
    Zone,
    /// A language that people read, like Dutch.
    Language,
    /// An exact number, with how many decimals it has.
    Decimal(u32),
    Url,
    Html,
    Xml,
    Reply,
    /// What a visitor types that nobody may see, like a password.
    Secret,
    /// A key that only the server knows: a setting, or what a service answered.
    SecretKey,
    /// A private RSA key that only the server knows. It can only sign.
    PrivateKey,
    Password,
    /// What `auth.token` gives: whoever has it gets into that account. A program
    /// cannot name this type.
    Token,
    /// A file in a form.
    Upload,
    /// The same, if it is a picture.
    Image,
    /// A file that the database keeps.
    File,
    /// What another service answered.
    HttpAnswer,
    /// How a program ended that a job has started.
    Ended,
    Id(String),
    /// A table row or a declared `type`.
    Row(String),
    Enum(String),
    /// The person making the request. Only an `access` line creates one.
    SignedIn,
    /// The `form`, `query` or `body` of route number N.
    Input(usize),
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Opt(Box<Ty>),
    Unit,
    /// Inside `Opt`, the type of `none` before anything narrows it.
    Never,
    /// Already reported. Fits everywhere, to avoid follow-on errors.
    Err,
}

/// A line of a test.
#[derive(Debug, Clone)]
pub enum Check {
    Assert(Expr),
    /// `as ann post "/notes" { title: "A" }`
    Step { who: String, method: &'static str, to: Expr, fields: Vec<(String, Span, Expr)>, s: Span },
    /// `as agent say ["Hello"]`, for a program that no test really starts.
    Say { who: String, lines: Expr, s: Span },
    /// `as agent end 0 { errors: "", "out.txt": "what is in it" }`. The errors have no name here.
    End { who: String, code: Expr, with: Vec<(Option<String>, Span, Expr)>, s: Span },
    /// `as agent lost`: the worker that ran it is gone.
    Lost { who: String, s: Span },
    /// Something that comes before that, like `db.insert(Note { ... })`.
    Do(Stmt, Span),
    /// `first_rows`: what a new site has in its database.
    First(Span),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub s: Span,
    pub k: E,
}
#[derive(Debug, Clone)]
pub enum Part {
    Lit(String),
    Ex(Expr),
}
#[derive(Debug, Clone)]
pub enum Cond {
    If(Expr),
    Let(String, Span, Expr),
}
impl Cond {
    pub fn value(&self) -> &Expr {
        match self {
            Cond::If(e) | Cond::Let(_, _, e) => e,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Or, And, Eq, Ne, Lt, Le, Gt, Ge, In, Contains, Else, Add, Sub, Mul, Div, Rem,
}
#[derive(Debug, Clone)]
pub enum E {
    Int(i64),
    /// The digits as written, because a Decimal needs them exactly.
    Float(String),
    Bool(bool),
    None,
    Str(Vec<Part>),
    Name(String),
    /// `.title` inside a query.
    Col(String),
    Field(Box<Expr>, String, Span),
    Call(Box<Expr>, Vec<Expr>),
    Try(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Rec(String, Vec<(String, Span, Expr)>),
    List(Vec<Expr>),
    /// `{key: value, ...}`
    Map(Vec<(Expr, Expr)>),
    Comp(Box<Comp>),
    /// `all(x > 0 for x in list)`, or `any(...)` if this has `false`: whether that is
    /// true for each of them, or for one at least.
    Holds(bool, Box<Comp>),
    /// `if a { x } else if b { y } else { z }`: each condition with its value, and
    /// the last one.
    If(Vec<(Cond, Expr)>, Box<Expr>),
    Match(Box<Expr>, Vec<Arm>),
    Html(Vec<Node>),
    /// The same marks, where XML is expected.
    Xml(Vec<Node>),
    Db(String, Box<Query>),
}
/// `x in list`, or `key, value in table`.
#[derive(Debug, Clone)]
pub struct Loop {
    pub names: Vec<(String, Span)>,
    pub over: Expr,
}
/// `[value for x in list if cond order a, b desc group key]`, which makes a
/// list, or a table of lists if it is grouped. Or `{key: value for x in list}`.
/// With more than one `for`, each runs inside the one before it.
#[derive(Debug, Clone)]
pub struct Comp {
    pub key: Option<Expr>,
    pub value: Expr,
    pub turns: Vec<Loop>,
    pub cond: Option<Expr>,
    pub order: Vec<(Expr, bool)>,
    pub group: Option<Expr>,
}
/// The enum and its choice, or `None` for `else`. Then where it is, and its value.
pub type Arm = (Option<(String, String)>, Span, Expr);
#[derive(Debug, Clone)]
pub struct Query {
    pub table: String,
    pub ts: Span,
    /// The name that says which rows, and what that stands for:
    /// `let found = Note for user where ...`.
    pub named: Vec<(String, Span)>,
    pub any_owner: Option<Span>,
    /// `for user`, or `for everyone`.
    pub whom: Option<Whom>,
    /// What `db.sum(Table .column)` and its kind work on.
    pub of: Option<Expr>,
    /// The type `db.group` fills. Its fields are in `fields`.
    pub into: Option<(String, Span)>,
    pub filter: Option<Expr>,
    pub fields: Vec<(String, Span, Expr)>,
    /// `set .address.city = "Ghent"`, which changes one value in a column.
    pub paths: Vec<Path>,
    /// Where it says `set`.
    pub set: Option<Span>,
    /// `.title, .author.name desc`: each with whether it runs downwards.
    pub order: Vec<(Expr, bool)>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
    /// `offset n max 10_000`: how many rows it can pass over, and where that goes.
    pub reach: Option<(String, Span)>,
    pub reach_at: usize,
    /// `lock` keeps others from changing these rows until this request is done.
    pub lock: Option<Span>,
    pub end: usize,
}
/// `for user to change`: only rows with which this person may do that. Or
/// `with query.code`: what is open to whoever knows that code.
#[derive(Debug, Clone)]
pub struct Whom {
    pub s: Span,
    /// `None` for everyone, also who is not signed in.
    pub who: Option<Expr>,
    pub code: Option<Expr>,
    /// What comes after `to`, and where that is with the `to`.
    pub to: Option<(May, Span)>,
}
#[derive(Debug, Clone)]
pub struct Path {
    /// The column first, then the fields inside it. Two or more.
    pub names: Vec<(String, Span)>,
    pub value: Expr,
}
#[derive(Debug, Clone)]
pub enum Attr {
    Flag,
    Str(Vec<Part>),
    Ex(Expr),
}
#[derive(Debug, Clone)]
pub enum Node {
    /// Literal text, already safe to emit.
    Text(String),
    Elem { name: String, s: Span, attrs: Vec<(String, Span, Attr)>, kids: Vec<Node> },
    Ex(Expr),
    For(Loop, Vec<Node>),
    /// Every `if` and `else if`, and what comes after the last `else`.
    If(Vec<(Cond, Vec<Node>)>, Vec<Node>),
}
#[derive(Debug, Clone)]
pub enum Stmt {
    Let { name: String, s: Span, ty: Option<Ty>, e: Expr, var: bool },
    /// `let found = Note for user where ...`, and its condition. Every query that
    /// uses the name has all of this in it, and the last value says that none does.
    Rows(String, Span, Option<Expr>, bool),
    Set(String, Span, Expr),
    /// Every `if` and `else if`, and what comes after the last `else`.
    If(Vec<(Cond, Vec<Stmt>)>, Vec<Stmt>),
    For(Loop, Vec<Stmt>),
    Return(Span, Option<Expr>),
    Ex(Expr),
}

/// `min` and `max`, as written. For text they are about its length, for a list
/// about how many there are.
#[derive(Debug, Clone, Default)]
pub struct Limits {
    pub min: Option<String>,
    pub max: Option<String>,
}
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub s: Span,
    pub ty: Ty,
    /// Where its type ends.
    pub end: usize,
    pub limits: Limits,
    /// For each item of a list: `[Text max 30]`.
    pub items: Limits,
    pub unique: bool,
    pub cascade: bool,
    /// Where it says `in any order`: what its enum says about the order does not count
    /// here, because this only notes something.
    pub free: Option<Span>,
    pub default: Option<Expr>,
    /// What others call it, like `kind: Text as "type"`: whoever sends it, or in a
    /// table the database.
    pub other: Option<(String, Span)>,
    /// For the passwords of another program.
    pub kept: Option<(Kept, Span)>,
}
/// How another program keeps passwords: `password: Password bcrypt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Bcrypt,
    Pbkdf2,
}
impl Kept {
    pub fn word(self) -> &'static str {
        match self {
            Kept::Bcrypt => "bcrypt",
            Kept::Pbkdf2 => "pbkdf2",
        }
    }
}
impl Column {
    /// Its name in JSON and in forms, or in the database.
    pub fn called(&self) -> &str {
        self.other.as_ref().map_or(&self.name, |o| &o.0)
    }
}
/// `uses a, b`. The span covers the clause, or is empty where one would go.
#[derive(Debug, Clone)]
pub struct Uses {
    pub names: Vec<(String, Span)>,
    pub s: Span,
}
#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub s: Span,
    pub params: Vec<(String, Span, Ty)>,
    pub ret: Ty,
    pub uses: Uses,
    pub body: Vec<Stmt>,
    pub end: Span,
    /// Set for a `job`, which nobody calls: something starts it, or the clock does.
    pub job: Option<Job>,
}
#[derive(Debug, Clone)]
pub struct Job {
    pub every: Option<Every>,
}
/// When a job runs by itself.
#[derive(Debug, Clone)]
pub struct Every {
    pub s: Span,
    pub often: Often,
}
#[derive(Debug, Clone)]
pub enum Often {
    /// So many minutes apart.
    Minutes(i64),
    /// At a time on some days, as the clocks in a zone show it.
    Days { on: Days, at: Expr, zone: Expr },
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Days {
    All,
    /// Monday to Friday.
    Work,
    /// One day of the week. Monday is 1.
    Week(i64),
    /// One day of the month.
    Month(i64),
}
impl Func {
    /// When it runs by itself, if it is a job that does.
    pub fn every(&self) -> Option<&Every> {
        self.job.as_ref()?.every.as_ref()
    }
    pub fn kind(&self) -> &'static str {
        if self.job.is_some() { "job" } else { "function" }
    }
}
#[derive(Debug, Clone)]
pub enum Seg {
    Lit(String),
    Param(Param),
}
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub s: Span,
    /// A list of Text takes all that is left of the path.
    pub ty: Ty,
    /// Where its type ends.
    pub end: usize,
    pub limits: Limits,
}
impl Seg {
    pub fn is_rest(&self) -> bool {
        matches!(self, Seg::Param(Param { ty: Ty::List(_), .. }))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Per {
    Minute,
    Hour,
    Day,
}
impl Per {
    pub fn word(self) -> &'static str {
        match self {
            Per::Minute => "minute",
            Per::Hour => "hour",
            Per::Day => "day",
        }
    }
}
#[derive(Debug, Clone)]
pub enum Access {
    /// The name, if any, is an optional: `none` for people not signed in.
    Public(Option<(String, Span)>),
    SignedIn(String, Span, Option<Expr>),
    /// How a service signs what it sends, or the header that has the signature,
    /// and the key.
    /// `time` is the header with the time that is signed too.
    SignedBy { how: String, header: bool, time: Option<String>, s: Span, key: Expr },
}
/// A database of another program: `database shop mysql settings.shop_db`.
#[derive(Debug, Clone)]
pub struct Elsewhere {
    pub name: String,
    pub s: Span,
    /// The setting with its address.
    pub setting: (String, Span),
}
/// Another service that the program calls.
#[derive(Debug, Clone)]
pub struct Service {
    pub name: String,
    pub s: Span,
    pub address: Expr,
    /// What every call says.
    pub headers: Vec<(String, Span, Expr)>,
    /// For one that sends messages to people: which field says to whom.
    pub to: Option<(String, Span)>,
}
/// A program of the server that jobs start.
#[derive(Debug, Clone)]
pub struct Runs {
    pub name: String,
    pub s: Span,
    pub path: Expr,
    /// All that is in its environment.
    pub env: Vec<(String, Span, Expr)>,
    /// How many minutes it may take, and how many it may say nothing.
    pub most: i64,
    pub silent: i64,
    /// Whether it gets something to read, and whether it has a terminal.
    pub input: bool,
    pub terminal: bool,
    /// Megabytes and processors, or 0 for no limit.
    pub memory: i64,
    pub processors: i64,
    /// The files that it makes, and how many bytes each can have.
    pub gives: Vec<(String, Span, i64)>,
    /// How often one whose worker is gone can be started again, or 0.
    pub again: i64,
}
/// What a program gets if it does not say so.
pub const MOST_MINUTES: i64 = 60;
pub const SILENT_MINUTES: i64 = 10;
/// A script of someone else, which only runs in a cage.
#[derive(Debug, Clone)]
pub struct Guest {
    pub name: String,
    pub s: Span,
    /// Its file in `public`.
    pub script: (String, Span),
    /// Whether it needs an address of its own.
    pub own: bool,
    /// Whether it has colors for a light page and for a dark one, and where it says so.
    pub both: Option<Span>,
    /// What a page gives it.
    pub takes: Option<(Ty, Span)>,
    /// The only sites that it may reach.
    pub reaches: Vec<(String, Span)>,
}
/// What a route takes besides its path.
#[derive(Debug, Clone)]
pub struct Takes {
    /// `form`, `query` or `body`.
    pub kind: String,
    pub s: Span,
    pub cols: Vec<Column>,
    /// The `type` that has these fields, if they are not written in the route.
    pub of: Option<(String, Span)>,
}
#[derive(Debug, Clone)]
pub struct Route {
    pub method: String,
    pub path: String,
    pub segs: Vec<Seg>,
    pub s: Span,
    pub access: Option<Access>,
    /// Whether the browser has to do some work first, so that programs do not send it.
    pub work: Option<Span>,
    /// `limit 5 per hour`: how often each visitor or account may, and in which time.
    pub limit: Option<(u32, Per, Span)>,
    pub input: Option<Takes>,
    pub uses: Uses,
    pub body: Vec<Stmt>,
    pub end: Span,
}
/// Columns, each with whether it runs downwards.
pub type Index = Vec<(String, Span, bool)>;
/// What someone may do with a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum May {
    Read,
    Change,
    Add,
    Delete,
}
impl May {
    pub fn word(self) -> &'static str {
        match self {
            May::Read => "read",
            May::Change => "change",
            May::Add => "add",
            May::Delete => "delete",
        }
    }
}
/// `read, change .title, .text by Share.person where .can_edit`: a line in a table
/// that lets others do something, next to the owner of a row.
#[derive(Debug, Clone)]
pub struct Rule {
    pub s: Span,
    pub may: Vec<May>,
    /// The columns after `change`.
    pub cols: Vec<(String, Span)>,
    /// And after `read`, if that is not about the whole row.
    pub reads: Vec<(String, Span)>,
    pub by: By,
    pub takes: Option<Need>,
    pub when: Option<Expr>,
}
/// `by .album to change .title`: what people have to be allowed to do with the row
/// that a line goes by. Without columns, that is reading all of it, or changing
/// something in it.
#[derive(Debug, Clone)]
pub struct Need {
    pub may: May,
    pub cols: Vec<(String, Span)>,
    pub s: Span,
}
#[derive(Debug, Clone)]
pub enum By {
    /// Also who is not signed in.
    Everyone,
    SignedIn,
    /// `by User where .is_staff`: whoever has an account like that.
    Account(Span),
    /// The person in this column, or whoever may do that with the row that it
    /// points to. Or whoever knows the code that is in it.
    Column(String, Span),
    /// The people in a column of another table, in rows for the same thing.
    Table { name: String, s: Span, person: String, ps: Span },
}
/// What the ids of a table are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The database numbers the rows.
    Number,
    /// The database gives each row one that nobody can guess.
    Uuid,
    /// Whoever adds a row gives it one.
    Text,
    /// The rows have none.
    None,
}
/// `id: Uuid as "customer_id"`. A table without such a line has numbers.
#[derive(Debug, Clone)]
pub struct Key {
    pub kind: Kind,
    /// What the database calls it.
    pub name: String,
    pub limits: Limits,
    /// Where that line is, if there is one.
    pub s: Option<Span>,
}
impl Default for Key {
    fn default() -> Key {
        Key { kind: Kind::Number, name: "id".into(), limits: Limits::default(), s: None }
    }
}
#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub s: Span,
    /// What the database calls it, if that is something else: `as "document"`.
    pub other: Option<(String, Span)>,
    /// Whether another program made it and takes care of it: `existing "customers"`.
    /// We only add, change and delete rows there.
    pub theirs: bool,
    /// In which other database it is: `in shop`.
    pub place: Option<(String, Span)>,
    pub key: Key,
    pub owner: Option<(String, Span)>,
    /// Where it says `owned by nobody`.
    pub nobody: Option<Span>,
    pub rules: Vec<Rule>,
    pub cols: Vec<Column>,
    pub indexes: Vec<Index>,
    /// Columns that together may hold each combination only once.
    pub uniques: Vec<Index>,
    /// `drop .phone`: columns that it had, which go with all that is in them.
    pub gone: Vec<(String, Span)>,
    /// False for a plain `type`.
    pub stored: bool,
    /// Where its `}` is.
    pub end: usize,
}
impl Table {
    /// Whether an insert can find its place taken.
    pub fn can_clash(&self) -> bool {
        !self.uniques.is_empty() || self.key.kind == Kind::Text || self.cols.iter().any(|c| c.unique)
    }
    /// Its name in the database. One of others can have that of a schema before it.
    pub fn called(&self) -> String {
        self.other.as_ref().map_or_else(|| crate::check::table_name(&self.name), |o| o.0.clone())
    }
    /// That, as SQL, and what stands before a column of it.
    pub fn sql(&self) -> String {
        format!("\"{}\"", self.called().replace('.', "\".\""))
    }
    pub fn short(&self) -> String {
        format!("\"{}\"", self.called().rsplit('.').next().unwrap_or_default())
    }
    /// What the database calls a column.
    pub fn column(&self, name: &str) -> &str {
        if name == "id" {
            return &self.key.name;
        }
        self.cols.iter().find(|c| c.name == name).map_or("", Column::called)
    }
}
impl Program {
    /// The number of the other database that a table is in, if it is not in ours.
    pub fn away(&self, t: &Table) -> Option<usize> {
        let (name, _) = t.place.as_ref()?;
        self.databases.iter().position(|d| d.name == *name)
    }
}
/// One of the choices of an enum.
#[derive(Debug, Clone)]
pub struct Choice {
    pub name: String,
    pub s: Span,
    /// What others call it, like `Paid as "paid"`.
    pub other: Option<(String, Span)>,
    /// What a row can get after it, like `Submitted then Approved or Rejected`.
    pub then: Vec<(String, Span)>,
}
impl Choice {
    /// What it is outside of the program: in the database, in JSON, in forms and
    /// on pages.
    pub fn text(&self) -> &str {
        self.other.as_ref().map_or(&self.name, |o| &o.0)
    }
}
#[derive(Debug, Clone)]
pub struct Enum {
    pub name: String,
    pub s: Span,
    /// Where it says `in any order`: each choice may follow every other one.
    pub free: Option<Span>,
    pub choices: Vec<Choice>,
}
impl Enum {
    /// Whether it says which choice may follow which.
    pub fn has_steps(&self) -> bool {
        self.choices.iter().any(|c| !c.then.is_empty())
    }
}
#[derive(Debug, Default)]
pub struct Program {
    pub tables: Vec<Table>,
    pub enums: Vec<Enum>,
    /// What the server has to say when the program starts.
    pub settings: Vec<Column>,
    pub services: Vec<Service>,
    pub programs: Vec<Runs>,
    pub databases: Vec<Elsewhere>,
    pub guests: Vec<Guest>,
    /// The table that visits are counted in, and for how many days.
    pub visits: Option<(String, Span, i64)>,
    pub funcs: Vec<Func>,
    pub routes: Vec<Route>,
    pub tests: Vec<(String, Vec<Check>)>,
    /// `first_rows { ... }`: what `migrate` puts into a new database.
    pub first: Option<(Span, Vec<(Stmt, Span)>)>,
    /// Where the text of each `style` block is.
    pub styles: Vec<Span>,
    /// `drop table Draft`: tables that it had, by their names in the database, which
    /// go with all that is in them.
    pub gone: Vec<(String, Span)>,
    /// Where each table, route and so on is, from its first word to its last.
    pub items: Vec<Span>,
    /// Where its comments are, from the first to the last.
    pub comments: Vec<Span>,
    /// Where each enum is in `enums`, and the names of its choices. Made when
    /// the first one is looked up: a program can have thousands of them, and
    /// each use would look at all.
    known: OnceCell<HashMap<String, (usize, HashSet<String>)>>,
    /// What pages get from the database, which the compiler finds out.
    pub seen: Vec<Seen>,
    /// For each route whether the server keeps what it answers, to give it to others too:
    /// the tables whose changes end that, or why it does not. None where that is no question.
    pub answers: Vec<Option<Result<Vec<String>, String>>>,
    /// For each route what it asks for that a line in a table lets people give who may not
    /// have it themselves.
    pub given: Vec<Vec<String>>,
    /// The same for the ids of each table.
    keys: OnceCell<HashMap<String, Kind>>,
}
/// A column that a route gets out of the database, of rows that are not only for
/// some people.
#[derive(Debug)]
pub struct Seen {
    /// Which route.
    pub route: usize,
    pub table: String,
    pub col: String,
    pub by: Sight,
}
/// For whom a query finds rows, apart from people who have a right to them by their account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sight {
    /// Also without an account.
    pub anyone: bool,
    /// But only for whoever brings the code that is in the row.
    pub code: bool,
    /// The table does not say whose its rows are.
    pub loose: bool,
}
impl Program {
    fn known(&self, name: &str) -> Option<&(usize, HashSet<String>)> {
        // The first of a name counts, as it does for whoever reads the program.
        let all = || self.enums.iter().enumerate().rev().map(|(i, e)| (e.name.clone(), (i, e.choices.iter().map(|c| c.name.clone()).collect()))).collect();
        self.known.get_or_init(all).get(name)
    }
    pub fn find_enum(&self, name: &str) -> Option<&Enum> {
        self.known(name).map(|k| &self.enums[k.0])
    }
    /// The choices of an enum, if there is one with that name.
    pub fn choices(&self, name: &str) -> Option<&[Choice]> {
        self.find_enum(name).map(|e| &e.choices[..])
    }
    pub fn has_choice(&self, name: &str, choice: &str) -> bool {
        self.known(name).is_some_and(|k| k.1.contains(choice))
    }
    /// What the ids of a table are.
    pub fn key(&self, table: &str) -> Kind {
        let all = || self.tables.iter().rev().filter(|t| t.stored).map(|t| (t.name.clone(), t.key.kind)).collect();
        self.keys.get_or_init(all).get(table).copied().unwrap_or(Kind::Number)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum T {
    Id(String),
    Int(i64),
    Float(String),
    /// An opening quote. The parser reads the rest.
    Quote,
    Sym(&'static str),
    End,
}

const ITEMS: [&str; 16] = ["first_rows", "table", "type", "enum", "settings", "service", "program", "database", "guest", "visits", "fn", "job", "route", "style", "test", "drop"];
const WEEK: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
const RESERVED: [&str; 21] = [
    "let", "var", "if", "else", "for", "in", "return", "match", "true", "false", "none", "and", "or", "not", "contains",
    "table", "type", "enum", "fn", "route", "where",
];
pub const VOID: [&str; 8] = ["br", "hr", "img", "input", "col", "wbr", "source", "track"];
const MAX_DEPTH: usize = 100;
const MAX_CHAIN: usize = 500;
/// In one `[x for a in b for x in a]`.
const MAX_LOOPS: usize = 5;
/// Most decimals a Decimal can be declared with. Multiplying may double them.
pub const MAX_PLACES: u32 = 12;

/// The word for what someone may do with a row.
fn may(word: &str) -> Option<May> {
    [May::Read, May::Change, May::Add, May::Delete].into_iter().find(|m| m.word() == word)
}
/// What another word for that means.
fn meant(word: &str) -> Option<May> {
    Some(match word {
        "view" | "see" | "select" | "list" | "get" | "show" => May::Read,
        "update" | "edit" | "write" | "modify" | "set" => May::Change,
        "create" | "insert" | "append" | "post" => May::Add,
        "remove" | "destroy" => May::Delete,
        _ => return None,
    })
}
/// The lines of a table that are not columns.
#[derive(Default)]
struct Lines {
    indexes: Vec<Index>,
    uniques: Vec<Index>,
    rules: Vec<Rule>,
    key: Key,
    gone: Vec<(String, Span)>,
}

/// Rows that have a name, and whether a query uses that.
struct Rows {
    name: String,
    s: Span,
    used: bool,
    q: Query,
}

pub struct Parser<'s> {
    src: &'s str,
    pos: usize,
    tok: T,
    /// Span of `tok`, and the end of the token before it.
    at: Span,
    prev: usize,
    depth: usize,
    /// Whether elements are XML here.
    xml: bool,
    /// The names that rows have here.
    rows: Vec<Rows>,
    comments: Vec<Span>,
    /// The names of the program's own types, once someone has asked for them.
    declared: std::cell::OnceCell<std::collections::HashSet<&'s str>>,
    /// Where each file of the program starts.
    files: Vec<usize>,
    pub diags: Vec<Diag>,
}
type P<T> = Result<T, ()>;
/// The conditions of an `if`, each with what belongs to it, and what comes after
/// a last `else`.
type Branches<X> = (Vec<(Cond, X)>, Option<X>);

impl<'s> Parser<'s> {
    pub fn new(src: &'s str) -> Self {
        Parser { src, pos: 0, tok: T::End, at: (0, 0), prev: 0, depth: 0, xml: false, rows: vec![], comments: vec![], declared: Default::default(), files: vec![], diags: vec![] }
    }
    /// A program in several files, one after the other in the text.
    pub fn files(mut self, starts: Vec<usize>) -> Self {
        self.files = starts;
        self
    }

    fn rest(&self) -> &'s str {
        &self.src[self.pos..]
    }
    /// What stands right before and right after these characters.
    fn around(&self, s: Span) -> [Option<char>; 2] {
        [self.src[..s.0].chars().next_back(), self.src[s.1..].chars().next()]
    }
    fn diag(&mut self, code: &'static str, msg: impl Into<String>, span: Span, help: Option<&str>, edit: Option<(Span, &str)>) {
        let edit = edit.map(|(s, t)| (s, t.to_string()));
        self.diags.push(Diag { code, msg: msg.into(), span, help: help.map(Into::into), edit });
    }
    fn fail<X>(&mut self, msg: impl Into<String>) -> P<X> {
        let at = self.at;
        self.diag("OP001", msg, at, None, None);
        Err(())
    }

    /// Moves on to the next token.
    fn next(&mut self) {
        self.prev = self.at.1;
        while !self.token() {}
    }
    /// Reads one token. False if there was only a character that cannot start one.
    fn token(&mut self) -> bool {
        loop {
            let r = self.rest();
            let t = r.trim_start();
            self.pos += r.len() - t.len();
            if t.starts_with("//") {
                let end = self.pos + t.find('\n').unwrap_or(t.len());
                self.comments.push((self.pos, end));
                self.pos = end;
            } else if t.starts_with(';') {
                let s = (self.pos, self.pos + 1);
                let [before, after] = self.around(s);
                let gap = if [before, after].iter().all(|c| c.is_some_and(in_word)) { " " } else { "" };
                self.diag("OP002", "OPlang has no semicolons.", s, Some("Remove it."), Some((s, gap)));
                self.pos += 1;
            } else {
                break;
            }
        }
        let (r, start) = (self.rest(), self.pos);
        let len = |f: fn(char) -> bool| r.find(|c| !f(c)).unwrap_or(r.len());
        let (tok, n) = match r.chars().next() {
            None => (T::End, 0),
            Some('"') => (T::Quote, 1),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let n = len(|c| c.is_ascii_alphanumeric() || c == '_');
                (T::Id(r[..n].into()), n)
            }
            Some(c) if c.is_ascii_digit() => {
                let mut n = len(|c| c.is_ascii_digit() || c == '_');
                let mut b = r[n..].chars();
                let float = b.next() == Some('.') && b.next().is_some_and(|c| c.is_ascii_digit());
                if float {
                    let f = &r[n + 1..];
                    n += 1 + f.find(|c: char| !c.is_ascii_digit() && c != '_').unwrap_or(f.len());
                }
                let digits = r[..n].replace('_', "");
                let tok = match float {
                    true => digits.parse().ok().filter(|v: &f64| v.is_finite()).map(|_| T::Float(digits)),
                    false => digits.parse().ok().map(T::Int),
                };
                let tok = tok.unwrap_or_else(|| {
                    self.diag("OP001", "This number is too large.", (start, start + n), None, None);
                    T::Int(0)
                });
                (tok, n)
            }
            Some(c) => {
                const SYMS: [&str; 28] = [
                    "===", "!==", "&&", "||", "??", "->", "=>", "==", "!=", "<=", ">=", "{", "}", "(", ")", "[", "]", ",",
                    ":", ".", "=", "<", ">", "?", "+", "-", "*", "/",
                ];
                if let Some(s) = SYMS.iter().find(|s| r.starts_with(**s)) {
                    let (tok, instead) = match *s {
                        "&&" => (T::Id("and".into()), "and"),
                        "||" => (T::Id("or".into()), "or"),
                        "===" => (T::Sym("=="), "=="),
                        "!==" => (T::Sym("!="), "!="),
                        s => (T::Sym(s), ""),
                    };
                    if !instead.is_empty() {
                        let sp = (start, start + s.len());
                        // Unlike a sign, a word needs space on both sides.
                        let gap = self.around(sp).map(|c| if matches!(tok, T::Id(_)) && c.is_some_and(|c| !c.is_whitespace()) { " " } else { "" });
                        self.diag("OP002", format!("Write `{instead}`, not `{s}`."), sp, None, Some((sp, &format!("{}{instead}{}", gap[0], gap[1]))));
                    }
                    (tok, s.len())
                } else if c == '%' {
                    (T::Sym("%"), 1)
                } else if c == '!' {
                    let sp = (start, start + 1);
                    let not = if self.around(sp)[0].is_some_and(in_word) { " not " } else { "not " };
                    self.diag("OP002", "Write `not`, not `!`.", sp, None, Some((sp, not)));
                    (T::Id("not".into()), 1)
                } else {
                    let sp = (start, start + c.len_utf8());
                    let help = (c == '\'').then_some("Text uses double quotes.");
                    // About the others, `program` has said enough.
                    if !unseen(c) {
                        self.diag("OP001", format!("Unexpected character `{c}`."), sp, help, None);
                    }
                    self.pos += c.len_utf8();
                    return false;
                }
            }
        };
        self.pos = start + n;
        self.tok = tok;
        self.at = (start, start + n);
        true
    }

    fn is(&self, s: &str) -> bool {
        match &self.tok {
            T::Id(i) => i == s,
            T::Sym(y) => *y == s,
            _ => false,
        }
    }
    fn eat(&mut self, s: &str) -> bool {
        let y = self.is(s);
        if y {
            self.next();
        }
        y
    }
    fn found(&self) -> String {
        match &self.tok {
            T::End => "the end of the file".into(),
            T::Quote => "text".into(),
            _ => format!("`{}`", &self.src[self.at.0..self.at.1]),
        }
    }
    fn expect(&mut self, s: &str) -> P<()> {
        if self.eat(s) {
            return Ok(());
        }
        let f = self.found();
        self.fail(format!("Expected `{s}`, found {f}."))
    }
    /// Checks for `s` without reading past it, to continue with raw characters.
    fn expect_raw(&mut self, s: &str) -> P<()> {
        if self.is(s) {
            self.pos = self.at.1;
            return Ok(());
        }
        let f = self.found();
        self.fail(format!("Expected `{s}`, found {f}."))
    }
    fn ident(&mut self, what: &str) -> P<(String, Span)> {
        let at = self.at;
        match self.tok.clone() {
            T::Id(n) if !RESERVED.contains(&n.as_str()) => {
                self.next();
                Ok((n, at))
            }
            T::Id(n) => self.fail(format!("`{n}` is a reserved word and cannot be {what}.")),
            _ => {
                let f = self.found();
                self.fail(format!("Expected {what}, found {f}."))
            }
        }
    }
    fn cased(&mut self, upper: bool, what: &str) -> P<(String, Span)> {
        let (n, s) = self.ident(what)?;
        if n.starts_with(|c: char| c.is_ascii_uppercase()) != upper {
            let how = if upper { "an uppercase" } else { "a lowercase" };
            self.diag("OP003", format!("{what} must start with {how} letter: `{n}`."), s, None, None);
        }
        Ok((n, s))
    }
    fn deeper<X>(&mut self, f: impl FnOnce(&mut Self) -> P<X>) -> P<X> {
        if self.depth >= MAX_DEPTH {
            return self.fail("This is nested too deeply.");
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    // ---- items --------------------------------------------------------------

    pub fn program(mut self) -> (Program, Vec<Diag>) {
        let mut p = Program::default();
        let src = self.src;
        // On its own, `\r` ends a line for some editors, but not for us.
        let alone = src.match_indices('\r').filter(|r| !src[r.0..].starts_with("\r\n")).map(|r| (r.0, '\r'));
        for (at, c) in unseen_in(src).chain(alone) {
            let (s, n) = ((at, at + c.len_utf8()), c as u32);
            let on_a_page = if c.is_control() { String::new() } else { format!(" Where a page needs it, write `&#{n};`.") };
            let help = format!("Take it out. With it, a program can look different from what it does.{on_a_page}");
            // Not a line break, which would make a program of the rest of a comment.
            let instead = if c.is_whitespace() { " " } else { "" };
            self.diag("OP001", format!("Nobody can see this character: U+{n:04X}."), s, Some(&help), Some((s, instead)));
        }
        self.next();
        while self.tok != T::End {
            let (first, said) = (self.at, self.diags.len());
            let failed = self.item(&mut p).is_err();
            p.items.push((first.0, self.prev.max(first.1)));
            // Where this got to. In the next file, it stopped at something that is
            // not there, like a `}`, and the next file would get the blame. After
            // an item that is whole, a message can be about the word that follows it.
            let far = self.diags[said..].iter().map(|d| d.span.0).max().unwrap_or(0);
            let reached = self.prev.saturating_sub(1).max(if failed { far.max(self.at.0) } else { 0 });
            if let Some(&file) = self.files.iter().find(|f| first.0 < **f && **f <= reached) {
                let here: Vec<Diag> = self.diags.drain(said..).filter(|d| d.span.0 < file).collect();
                let known = here.iter().any(|d| d.code == "OP001");
                self.diags.extend(here);
                if !known {
                    self.diag("OP001", "What starts here is not finished where its file ends.", first, Some("Look for a `{`, a `(` or a text that is not closed. Every file is whole on its own."), None);
                }
                // Nothing of the next file is read yet, and that is where the last word ended.
                (self.depth, self.xml, self.pos, self.at) = (0, false, file, (file, file));
                self.comments.truncate(self.comments.partition_point(|c| c.0 < self.pos));
                self.next();
            } else if failed {
                // Carry on at the next line that starts an item.
                self.depth = 0;
                self.xml = false;
                let from = self.at.0.max(self.prev);
                let next = self.src[from..].match_indices('\n').map(|(i, _)| from + i + 1).find(|&i| {
                    ITEMS.iter().any(|k| self.src[i..].strip_prefix(k).is_some_and(|r| r.starts_with([' ', '\n'])))
                });
                self.pos = next.unwrap_or(self.src.len());
                // That can be a step back, and then comments come by again.
                self.comments.truncate(self.comments.partition_point(|c| c.0 < self.pos));
                self.next();
            }
        }
        p.comments = self.comments;
        (p, self.diags)
    }

    fn item(&mut self, p: &mut Program) -> P<()> {
        let kind = match &self.tok {
            T::Id(k) if ITEMS.contains(&k.as_str()) => k.clone(),
            _ => {
                let f = self.found();
                return self.fail(format!("Expected table, type, enum, settings, service, program, database, guest, visits, fn, job, route, style or test, found {f}."));
            }
        };
        self.next();
        match kind.as_str() {
            "table" | "type" => {
                let stored = kind == "table";
                let (name, s) = self.cased(true, "a type name")?;
                let theirs = stored && self.is("existing");
                let mut other = None;
                if theirs || stored && self.is("as") {
                    self.next();
                    let at = self.at;
                    other = Some((self.plain("its name in the database")?, at));
                }
                let mut place = None;
                if stored && self.is("in") {
                    if !theirs {
                        return self.fail(format!("Only a table that another program takes care of can be in another database: `table {name} existing \"its name there\" in ...`."));
                    }
                    self.next();
                    place = Some(self.cased(false, "the name of a database")?);
                }
                let (mut owner, from) = (None, self.at.0);
                if stored && self.eat("owned") {
                    self.expect("by")?;
                    owner = Some(self.cased(false, "a column name")?);
                    if let Some(word) = ["as", "existing"].into_iter().find(|w| self.is(w)) {
                        return self.fail(format!("What the database calls it comes first: `table {name} {word} \"...\" owned by ...`."));
                    }
                }
                let mut lines = Lines::default();
                let cols = self.columns(stored.then_some(&mut lines), false)?;
                // Unless there is a column with that name.
                let nobody = owner.take_if(|o| o.0 == "nobody" && cols.iter().all(|c| c.name != "nobody")).map(|o| (from, o.1 .1));
                let Lines { indexes, uniques, rules, key, gone } = lines;
                p.tables.push(Table { name, s, other, theirs, place, key, owner, nobody, rules, cols, indexes, uniques, gone, stored, end: self.prev - 1 });
            }
            "enum" => {
                let (name, s) = self.cased(true, "a type name")?;
                let free = self.any_order()?;
                self.expect("{")?;
                let mut choices = vec![];
                while !self.eat("}") {
                    let (name, s) = self.cased(true, "a choice")?;
                    let mut other = None;
                    if self.eat("as") {
                        let at = self.at;
                        other = Some((self.plain("the text that others use")?, at));
                    }
                    choices.push(Choice { name, s, other, then: self.then()? });
                    self.eat(",");
                }
                if choices.is_empty() {
                    self.diag("OP001", "An enum needs at least one choice.", s, None, None);
                }
                p.enums.push(Enum { name, s, free, choices });
            }
            "drop" => {
                self.expect("table")?;
                let (name, s) = self.cased(true, "a type name")?;
                let (mut at, mut called) = (s, crate::check::table_name(&name));
                if self.eat("as") {
                    at = self.at;
                    called = self.plain("its name in the database")?;
                }
                p.gone.push((called, at));
            }
            "settings" => p.settings.extend(self.columns(None, true)?),
            "service" => {
                let (name, s) = self.cased(false, "a name for the service")?;
                let address = self.expr()?;
                let mut headers = vec![];
                if self.eat("{") {
                    while !self.eat("}") {
                        let at = self.at;
                        let name = self.plain("the name of a header")?;
                        self.expect(":")?;
                        headers.push((name, at, self.expr()?));
                        self.eat(",");
                    }
                }
                let mut to = None;
                if self.eat("sends") {
                    self.expect("to")?;
                    let at = self.at;
                    to = Some((self.plain("the field that says to whom, like \"to\"")?, at));
                }
                p.services.push(Service { name, s, address, headers, to });
            }
            "program" => {
                let (name, s) = self.cased(false, "a name for the program")?;
                let path = self.expr()?;
                let mut env = vec![];
                if self.eat("{") {
                    while !self.eat("}") {
                        let at = self.at;
                        let name = self.plain("a name in its environment")?;
                        self.expect(":")?;
                        env.push((name, at, self.expr()?));
                        self.eat(",");
                    }
                }
                let mut v = Runs { name, s, path, env, most: MOST_MINUTES, silent: 0, input: false, terminal: false, memory: 0, processors: 0, gives: vec![], again: 0 };
                let mut had = vec![];
                while let Some(word) = ["max", "silent", "input", "terminal", "memory", "processors", "gives", "again"].into_iter().find(|w| self.is(w)) {
                    if had.contains(&word) {
                        return self.fail(format!("`{word}` is there twice."));
                    }
                    had.push(word);
                    self.next();
                    match word {
                        "max" => v.most = self.minutes()?,
                        "silent" => v.silent = self.minutes()?,
                        "input" => v.input = true,
                        "terminal" => v.terminal = true,
                        "memory" => v.memory = self.megabytes()?,
                        "processors" => {
                            let T::Int(n @ 1..=1024) = self.tok else { return self.fail("Expected how many processors it can keep busy, from 1 to 1024, like `processors 2`.") };
                            self.next();
                            v.processors = n;
                        }
                        "again" => {
                            let T::Int(n @ 1..=100) = self.tok else { return self.fail("Expected how often it can be started again, from 1 to 100, like `again 2 times`.") };
                            self.next();
                            if !self.eat("time") {
                                self.expect("times")?;
                            }
                            v.again = n;
                        }
                        _ => loop {
                            let at = self.at;
                            let name = self.plain("the name of a file that it makes")?;
                            self.expect("max")?;
                            let T::Int(n @ 1..) = self.tok else { return self.fail("Expected how many bytes this file can have, like `gives \"out.mp4\" max 5_000_000`.") };
                            self.next();
                            v.gives.push((name, at, n));
                            if !self.eat(",") {
                                break;
                            }
                        },
                    }
                }
                if v.silent == 0 {
                    v.silent = SILENT_MINUTES.min(v.most);
                }
                p.programs.push(v);
            }
            "visits" => {
                let (table, s) = self.cased(true, "the table that they are counted in")?;
                self.expect("keep")?;
                let at = self.at;
                let days = match self.tok {
                    T::Int(n) if (1..=3660).contains(&n) => n,
                    _ => return self.fail("Expected a number of days, from 1 to 3660, like `visits Visit keep 90 days`."),
                };
                self.next();
                self.expect("days")?;
                if p.visits.is_some() {
                    self.diag("OP102", "Visits are counted in one table.", at, None, None);
                }
                p.visits = Some((table, s, days));
            }
            "guest" => {
                let (name, s) = self.cased(false, "a name for the guest")?;
                let at = self.at;
                let script = (self.plain("the address of its script")?, at);
                let own = self.eat("own");
                if own {
                    self.expect("address")?;
                }
                let at = self.at;
                let both = if self.eat("light") {
                    self.expect("and")?;
                    self.expect("dark")?;
                    Some(at)
                } else {
                    None
                };
                let at = self.at;
                let takes = if self.eat("takes") { Some((self.ty()?, at)) } else { None };
                let mut reaches = vec![];
                if self.eat("reaches") {
                    loop {
                        let at = self.at;
                        reaches.push((self.plain("a site")?, at));
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                p.guests.push(Guest { name, s, script, own, both, takes, reaches });
            }
            "database" => {
                let (name, s) = self.cased(false, "a name for the database")?;
                let like = format!("Its address comes from a setting, because there is a password in it: `settings {{ {name}_db: SecretKey }}` and `database {name} mysql settings.{name}_db`.");
                if !self.is("mysql") {
                    let (f, at) = (self.found(), self.at);
                    let edit = ["mariadb", "MySQL", "MariaDB"].iter().any(|w| self.is(w)).then_some((at, "mysql"));
                    let help = if edit.is_some() { "Write `mysql`, which is for MySQL and for MariaDB.".into() } else { format!("Only MySQL and MariaDB can be another database here. {like}") };
                    self.diag("OP001", format!("Expected `mysql`, found {f}."), at, Some(&help), edit);
                    return Err(());
                }
                self.next();
                if !self.is("settings") {
                    let (f, at) = (self.found(), self.at);
                    self.diag("OP001", format!("Expected `settings`, found {f}."), at, Some(&like), None);
                    return Err(());
                }
                self.next();
                self.expect(".")?;
                let setting = self.ident("the name of a setting")?;
                p.databases.push(Elsewhere { name, s, setting });
            }
            "fn" => {
                let (name, s) = self.cased(false, "a function name")?;
                let params = self.params()?;
                let ret = if self.eat("->") { self.ty()? } else { Ty::Unit };
                let uses = self.uses()?;
                let (body, end) = self.with_xml(is_xml(&ret), |p| p.body())?;
                p.funcs.push(Func { name, s, params, ret, uses, body, end, job: None });
            }
            "job" => {
                let (name, s) = self.cased(false, "the name of a job")?;
                let params = if self.is("(") { self.params()? } else { vec![] };
                if self.is("->") {
                    return self.fail("A job gives nothing back, because nobody waits for it. Leave out the `->`, and save what comes out of it in a table.");
                }
                let every = if self.is("every") { Some(self.every()?) } else { None };
                let uses = self.uses()?;
                let (body, end) = self.body()?;
                p.funcs.push(Func { name, s, params, ret: Ty::Unit, uses, body, end, job: Some(Job { every }) });
            }
            "route" => {
                let r = self.route()?;
                p.routes.push(r);
            }
            "style" => {
                if self.tok != T::Quote || !self.src[self.at.0..].starts_with("\"\"\"") {
                    return self.fail("Expected CSS between `\"\"\"` marks.");
                }
                let from = self.at.0 + 3;
                let Some(n) = self.src[from..].find("\"\"\"") else {
                    return self.fail("This style block has no closing `\"\"\"`.");
                };
                p.styles.push((from, from + n));
                // The closing marks are the last word. Without that, nobody
                // would notice when this went on into the next file.
                (self.pos, self.at) = (from + n + 3, (from + n, from + n + 3));
                self.next();
            }
            "first_rows" => {
                let s = (self.prev - "first_rows".len(), self.prev);
                self.expect("{")?;
                let mut all = vec![];
                while !self.eat("}") {
                    if !self.works() {
                        let f = self.found();
                        return self.fail(format!("Expected something that adds rows or gets them ready, like `db.insert(...)` or `let`, found {f}."));
                    }
                    all.push(self.ready()?);
                }
                if p.first.is_some() {
                    self.diag("OP102", "A program has one `first_rows`.", s, Some("Put all of them in one. They are added in the order in which they are there."), None);
                }
                p.first = Some((s, all));
            }
            _ => {
                let name = self.plain("a test name")?;
                self.expect("{")?;
                let mut asserts = vec![];
                while !self.eat("}") {
                    if self.eat("assert") {
                        asserts.push(Check::Assert(self.expr()?));
                        continue;
                    }
                    if self.is("first_rows") {
                        let s = self.at;
                        self.next();
                        asserts.push(Check::First(s));
                        continue;
                    }
                    if !self.eat("as") {
                        asserts.push(self.before_a_page()?);
                        continue;
                    }
                    let (who, _) = self.cased(false, "a name for a visitor")?;
                    let s = self.at;
                    if self.eat("say") {
                        asserts.push(Check::Say { who, lines: self.expr()?, s });
                        continue;
                    }
                    if self.eat("lost") {
                        asserts.push(Check::Lost { who, s: (s.0, self.prev) });
                        continue;
                    }
                    if self.eat("end") {
                        let (code, mut with) = (self.expr()?, vec![]);
                        if self.eat("{") {
                            while !self.eat("}") {
                                let at = self.at;
                                let name = if self.eat("errors") { None } else { Some(self.plain("`errors`, or the name of a file that it made")?) };
                                self.expect(":")?;
                                with.push((name, at, self.expr()?));
                                self.eat(",");
                            }
                        }
                        asserts.push(Check::End { who, code, with, s });
                        continue;
                    }
                    let method = ["get", "post", "put", "patch", "delete"].into_iter().find(|m| self.eat(m));
                    let Some(method) = method else {
                        return self.fail("Expected `get`, `post`, `put`, `patch` or `delete`, or for a program `say`, `end` or `lost`.");
                    };
                    let (to, mut fields) = (self.expr()?, vec![]);
                    if self.eat("{") {
                        while !self.eat("}") {
                            // One that comes from someone else, like `type`, goes in quotes.
                            let at = self.at;
                            let (name, s) = if self.tok == T::Quote { (self.plain("the name of a field")?, at) } else { self.cased(false, "the name of a field")? };
                            self.expect(":")?;
                            fields.push((name, s, self.expr()?));
                            self.eat(",");
                        }
                    }
                    asserts.push(Check::Step { who, method, to, fields, s });
                }
                p.tests.push((name, asserts));
            }
        }
        Ok(())
    }

    /// Whether a line starts here that works something out or adds rows, and not with a
    /// word that nobody knows.
    fn works(&self) -> bool {
        let next = self.src[self.at.1..].trim_start();
        match &self.tok {
            T::Id(n) if ["let", "var", "const", "if", "for"].contains(&n.as_str()) => true,
            // `db.insert(...)`, `add(...)` and `n = 1`.
            T::Id(n) => n != "return" && next.starts_with(['.', '(', '=']),
            _ => false,
        }
    }
    fn ready(&mut self) -> P<(Stmt, Span)> {
        let (from, known) = (self.at.0, self.rows.len());
        let done = self.stmt()?;
        self.rows.truncate(known);
        Ok((done, (from, self.prev)))
    }
    /// A line of a test that gets something ready: a value, or rows.
    fn before_a_page(&mut self) -> P<Check> {
        if !self.works() {
            let f = self.found();
            return self.fail(format!("Expected `assert`, someone who opens a page, like `as ann get \"/\"`, or something that comes before that, like `let` or `db.insert(...)`, found {f}."));
        }
        let (done, s) = self.ready()?;
        Ok(Check::Do(done, s))
    }

    /// `(id: Id<Order>, day: Date)`
    fn params(&mut self) -> P<Vec<(String, Span, Ty)>> {
        self.expect("(")?;
        let mut params = vec![];
        while !self.eat(")") {
            let (n, ps) = self.cased(false, "a parameter name")?;
            self.expect(":")?;
            params.push((n, ps, self.ty()?));
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        Ok(params)
    }
    /// How long a program may take: `90 minutes` or `2 hours`.
    fn minutes(&mut self) -> P<i64> {
        const LIKE: &str = "Expected how long, from 1 minute to 24 hours, like `max 90 minutes` or `silent 5 minutes`.";
        let T::Int(n) = self.tok else { return self.fail(LIKE) };
        self.next();
        let n = if self.eat("hours") || n == 1 && self.eat("hour") { n.saturating_mul(60) } else if self.eat("minutes") || n == 1 && self.eat("minute") { n } else { return self.fail(LIKE) };
        if (1..=24 * 60).contains(&n) { Ok(n) } else { self.fail(LIKE) }
    }
    /// How much memory a program can have: `512 MB` or `2 GB`.
    fn megabytes(&mut self) -> P<i64> {
        const LIKE: &str = "Expected how much memory it can have, from 16 MB to 1024 GB, like `memory 512 MB` or `memory 2 GB`.";
        let T::Int(n) = self.tok else { return self.fail(LIKE) };
        self.next();
        let n = if self.eat("GB") { n.saturating_mul(1024) } else if self.eat("MB") { n } else { return self.fail(LIKE) };
        if (16..=1024 * 1024).contains(&n) { Ok(n) } else { self.fail(LIKE) }
    }
    /// `every 10 minutes`, or `every monday at time_of_day("07:00") in zone("Europe/Paris")`.
    fn every(&mut self) -> P<Every> {
        const LIKE: &str = "Write it like `every 10 minutes`, `every hour`, `every day at time_of_day(\"07:00\") in zone(\"Europe/Paris\")`, or `every weekday`, `every monday` or `every month on day 1`, each with `at` and `in`.";
        let from = self.at.0;
        self.next();
        let count = if let T::Int(n) = self.tok { Some((n, self.at)) } else { None };
        if count.is_some() {
            self.next();
        }
        let s = self.at;
        let T::Id(word) = self.tok.clone() else {
            let f = self.found();
            self.diag("OP001", format!("Expected how often this runs, found {f}."), s, Some(LIKE), None);
            return Err(());
        };
        self.next();
        let small = word.to_ascii_lowercase();
        let n = count.map_or(1, |c| c.0);
        let unit = small.strip_suffix('s').unwrap_or(&small);
        let on = match unit {
            "minute" | "hour" => {
                let minutes = if unit == "hour" { n.saturating_mul(60) } else { n };
                if !(1..=24 * 60).contains(&minutes) {
                    let at = count.map_or(s, |c| c.1);
                    self.diag("OP103", "This is from 1 minute to 24 hours.", at, Some("For once a day, or less often, say on which days and at what time. ".trim_end()), None);
                    return Err(());
                }
                return Ok(Every { s: (from, self.prev), often: Often::Minutes(minutes) });
            }
            _ if count.is_some() || unit == "second" || unit == "week" || unit == "year" => {
                let (what, help) = match unit {
                    "second" => ("Nothing runs more often than once a minute.", "Write `every minute`. What has to happen at once is started where it is needed: `jobs.start(...)`."),
                    "week" => ("This does not say on which day.", "Write `every monday at ... in ...`, or another day."),
                    "day" => ("A job runs every day, or on some days.", "Write `every day at ... in ...`, and see in the job whether this is one of the days."),
                    _ => ("This is no way to say how often a job runs.", LIKE),
                };
                self.diag("OP001", what, (from, s.1), Some(help), None);
                return Err(());
            }
            "day" => Days::All,
            "weekday" => Days::Work,
            "month" => {
                self.expect("on")?;
                self.expect("day")?;
                let T::Int(day) = self.tok else {
                    let f = self.found();
                    return self.fail(format!("Expected a day of the month, like 1, found {f}."));
                };
                if !(1..=28).contains(&day) {
                    let at = self.at;
                    self.diag("OP103", "This is a day that every month has, so from 1 to 28.", at, Some("For the last day, run it every day, and see in the job whether tomorrow is the first: `if today.plus_days(1).day() != 1 { return }`."), None);
                }
                self.next();
                Days::Month(day)
            }
            _ => match WEEK.iter().position(|d| small.strip_suffix('s').unwrap_or(&small) == *d) {
                Some(i) => {
                    if word != WEEK[i] {
                        self.diag("OP002", format!("Write `{}`, not `{word}`.", WEEK[i]), s, None, Some((s, WEEK[i])));
                    }
                    Days::Week(i as i64 + 1)
                }
                None => {
                    self.diag("OP001", format!("`{word}` does not say how often this runs."), s, Some(LIKE), None);
                    return Err(());
                }
            },
        };
        if !self.is("at") {
            let f = self.found();
            return self.fail(format!("Expected the time of day, like `at time_of_day(\"07:00\") in zone(\"Europe/Paris\")`, found {f}."));
        }
        self.next();
        let at = self.unary()?;
        if !self.is("in") {
            let f = self.found();
            return self.fail(format!("Expected the time zone, like `in zone(\"Europe/Paris\")`, found {f}. It is not 7 o'clock everywhere at the same moment."));
        }
        self.next();
        let zone = self.unary()?;
        Ok(Every { s: (from, self.prev), often: Often::Days { on, at, zone } })
    }

    /// `then Approved or Rejected`, after a choice.
    fn then(&mut self) -> P<Vec<(String, Span)>> {
        let mut out = vec![];
        if ["->", "=>"].iter().any(|w| self.is(w)) {
            let (at, sign) = (self.at, self.found());
            self.diag("OP002", format!("Write `then`, not {sign}."), at, None, Some((at, "then")));
            self.tok = T::Id("then".into());
        }
        if !self.eat("then") {
            return Ok(out);
        }
        loop {
            out.push(self.cased(true, "a choice")?);
            if self.is("and") {
                let at = self.at;
                self.diag("OP002", "Write `or`, not `and`. A row has one choice at a time.", at, None, Some((at, "or")));
                self.tok = T::Id("or".into());
            }
            if !self.eat("or") {
                return Ok(out);
            }
        }
    }

    /// Fields in braces. A table may also have `index .a, .b desc`, `unique .a, .b`
    /// and `drop .a` lines, one that says what its ids are, and those that say who
    /// may do what. The names of settings are looked at later.
    fn columns(&mut self, mut lines: Option<&mut Lines>, settings: bool) -> P<Vec<Column>> {
        self.expect("{")?;
        let mut out = vec![];
        while !self.eat("}") {
            let (name, s) = if settings { self.ident("a field name")? } else { self.cased(false, "a field name")? };
            if let Some(m) = lines.as_ref().and_then(|_| meant(&name)).filter(|_| ["by", ".", ","].iter().any(|w| self.is(w))) {
                self.diag("OP001", format!("Write `{}`, not `{name}`.", m.word()), s, None, Some((s, m.word())));
                return Err(());
            }
            let rule = may(&name).filter(|_| !self.is(":"));
            if rule.is_some() || ["index", "unique", "drop"].contains(&name.as_str()) && self.is(".") {
                let mut other = Lines::default();
                let to = lines.as_deref_mut().unwrap_or(&mut other);
                if let Some(first) = rule {
                    to.rules.push(self.rule(first, s)?);
                } else if name == "drop" {
                    loop {
                        self.expect(".")?;
                        let (mut n, mut at) = self.ident("a column name")?;
                        if self.eat("as") {
                            at = self.at;
                            n = self.plain("its name in the database")?;
                        }
                        to.gone.push((n, at));
                        if !self.eat(",") {
                            break;
                        }
                    }
                } else {
                    let line = self.sorted()?;
                    if name == "index" { &mut to.indexes } else { &mut to.uniques }.push(line);
                }
                if lines.is_none() {
                    self.diag("OP001", format!("Only a table can have a line with `{name}`."), s, None, None);
                }
                continue;
            }
            self.expect(":")?;
            if let Some(to) = lines.as_deref_mut().filter(|_| name == "id") {
                self.key(to, s)?;
                continue;
            }
            let mut items = Limits::default();
            let ty = self.ty_with(Some(&mut items))?;
            let mut c = Column { name, s, ty, end: self.prev, limits: Limits::default(), items, unique: false, cascade: false, free: None, default: None, other: None, kept: None };
            loop {
                // `min: Int` and `unique .a, .b` are the next line, not about this field.
                let after = self.src[self.pos..].trim_start();
                if after.starts_with(':') || self.is("unique") && after.starts_with('.') {
                    break;
                }
                if self.limit(&mut c.limits)? {
                    continue;
                }
                if self.eat("unique") {
                    c.unique = true;
                } else if self.eat("cascade") {
                    c.cascade = true;
                } else if self.is("in") {
                    c.free = self.any_order()?;
                } else if self.eat("=") {
                    c.default = Some(self.expr()?);
                } else if self.eat("as") {
                    let s = self.at;
                    c.other = Some((self.plain("the name that others use")?, s));
                } else if let Some(k) = [Kept::Bcrypt, Kept::Pbkdf2].into_iter().find(|k| c.ty == Ty::Password && self.is(k.word())) {
                    c.kept = Some((k, self.at));
                    self.next();
                } else {
                    break;
                }
            }
            self.eat(",");
            out.push(c);
        }
        Ok(out)
    }
    /// Whether this is `in any order`, and not an `in` that looks into a list, as in
    /// `first: Step = Step.Draft in any order`.
    fn before_any_order(&self) -> bool {
        fn after<'t>(r: &'t str, word: &str) -> Option<&'t str> {
            r.trim_start().strip_prefix(word).filter(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        }
        self.is("in") && after(self.rest(), "any").and_then(|r| after(r, "order")).is_some()
    }
    /// `in any order`, if it says so.
    fn any_order(&mut self) -> P<Option<Span>> {
        let from = self.at.0;
        if !self.eat("in") {
            return Ok(None);
        }
        self.expect("any")?;
        self.expect("order")?;
        Ok(Some((from, self.prev)))
    }
    /// What comes after `id:` in a table.
    fn key(&mut self, to: &mut Lines, s: Span) -> P<()> {
        if to.key.s.is_some() {
            self.diag("OP102", "`id` is declared twice.", s, None, None);
        }
        // `none` is no type, and the others do not have to be known as one.
        let (kind, at) = (["Int", "Uuid", "Text", "none"].iter().position(|k| self.is(k)), self.at);
        let Some(kind) = kind.map(|i| [Kind::Number, Kind::Uuid, Kind::Text, Kind::None][i]) else {
            let help = "Leave this line out for numbers that the database gives. Otherwise write `id: Uuid`, `id: Text max 40`, or for a table of another program that has none, `id: none`.";
            self.diag("OP103", "This cannot be the type of an `id`.", at, Some(help), None);
            return Err(());
        };
        self.next();
        let mut key = Key { kind, s: Some(s), ..Key::default() };
        loop {
            if self.limit(&mut key.limits)? {
                continue;
            }
            if !self.eat("as") {
                break;
            }
            key.name = self.plain("its name in the database")?;
        }
        self.eat(",");
        to.key = key;
        Ok(())
    }
    /// The rest of a line that says who may do something. `s` is its first word.
    fn rule(&mut self, first: May, s: Span) -> P<Rule> {
        let (mut may_do, mut cols, mut reads) = (vec![first], vec![], vec![]);
        loop {
            let last = may_do.last().copied();
            if last == Some(May::Change) || last == Some(May::Read) && self.is(".") {
                loop {
                    let (dot, at) = (self.is("."), self.at);
                    if !dot {
                        let help = "Whoever is not the owner only changes the columns that you name: `change .title, .text by Share.person`.";
                        self.diag("OP001", "Say which columns, after `change`.", at, Some(help), None);
                        return Err(());
                    }
                    self.next();
                    let col = self.ident("a column name")?;
                    if last == Some(May::Change) { &mut cols } else { &mut reads }.push(col);
                    // `change .title, .text, delete by ...`
                    if !(self.is(",") && self.src[self.pos..].trim_start().starts_with('.')) {
                        break;
                    }
                    self.next();
                }
            } else if self.is(".") {
                return self.fail("Only `read` and `change` can be about some of the columns. The others are about the whole row.");
            }
            if !self.eat(",") {
                break;
            }
            match &self.tok {
                T::Id(n) if may(n).is_some() => may_do.extend(may(n)),
                T::Id(n) if meant(n).is_some() => {
                    let (n, at, to) = (n.clone(), self.at, meant(n).map_or("", May::word));
                    self.diag("OP001", format!("Write `{to}`, not `{n}`."), at, None, Some((at, to)));
                    return Err(());
                }
                _ => {
                    let f = self.found();
                    return self.fail(format!("Expected `read`, `change`, `add` or `delete`, found {f}."));
                }
            }
            self.next();
        }
        self.expect("by")?;
        let mut takes = None;
        // A column can be called `to` as well, and then a `:` follows.
        let to = |p: &Self| p.is("to") && !p.src[p.pos..].trim_start().starts_with(':');
        let by = if self.eat(".") {
            let (n, s) = self.ident("a column name")?;
            if to(self) {
                takes = Some(self.takes()?);
            }
            By::Column(n, s)
        } else if self.eat("everyone") {
            By::Everyone
        } else if self.eat("signed_in") {
            By::SignedIn
        } else {
            self.not_a_person()?;
            let (name, s) = self.cased(true, "a table name")?;
            if name == "User" && self.is("where") {
                By::Account(s)
            } else if self.eat(".") {
                let (person, ps) = self.ident("a column name")?;
                By::Table { name, s, person, ps }
            } else {
                let all = name == "User";
                let help = if all { "Write `signed_in` for everyone who is signed in, or say which accounts, like `by User where .is_staff`.".into() } else { format!("Say which of its columns has the person: `by {name}.person`.") };
                self.diag("OP001", format!("`{name}` is a table, not a person."), s, Some(&help), all.then_some((s, "signed_in")));
                return Err(());
            }
        };
        if to(self) {
            return self.fail("Only a line that goes by a row of another table can say what that takes there: `read by .album to read .title`.");
        }
        let (word, at) = (["if", "when"].into_iter().find(|w| self.is(w)), self.at);
        if let Some(w) = word.filter(|w| *w == "if" || !self.src[self.pos..].trim_start().starts_with(':')) {
            self.diag("OP001", format!("Write `where`, not `{w}`."), at, None, Some((at, "where")));
            return Err(());
        }
        let when = if self.eat("where") { Some(self.expr()?) } else { None };
        self.eat(",");
        Ok(Rule { s: (s.0, self.prev), may: may_do, cols, reads, by, takes, when })
    }
    /// `to read .title`: what people have to be allowed to do with the row above.
    fn takes(&mut self) -> P<Need> {
        let s = self.at;
        self.next();
        let what = if let T::Id(n) = &self.tok { may(n) } else { None };
        let Some(may) = what.filter(|m| matches!(m, May::Read | May::Change)) else {
            return self.fail("After this `to` comes `read` or `change`, like `read by .album to read .title`.");
        };
        self.next();
        let mut cols = vec![];
        while self.eat(".") {
            cols.push(self.ident("a column name")?);
            if !(self.is(",") && self.src[self.pos..].trim_start().starts_with('.')) {
                break;
            }
            self.next();
        }
        Ok(Need { may, cols, s: (s.0, self.prev) })
    }
    /// Says how to write it, if a small word stands after `by` that means nothing there.
    fn not_a_person(&mut self) -> P<()> {
        let T::Id(n) = &self.tok else { return Ok(()) };
        if n.starts_with(|c: char| c.is_uppercase()) {
            return Ok(());
        }
        let (n, at) = (n.clone(), self.at);
        if n == "nobody" {
            return self.fail("What no line lets others do, only the owner of a row may, so leave this line out.");
        }
        let (help, to) = match n.as_str() {
            "anyone" | "anybody" | "everybody" | "all" | "public" | "guests" | "visitors" => ("Write `everyone` for all visitors, also who is not signed in.".to_string(), "everyone".to_string()),
            "user" | "users" | "members" | "signed" | "login" | "authenticated" => ("Write `signed_in` for everyone who is signed in.".into(), "signed_in".into()),
            "owner" if !self.src[..at.0].ends_with('.') => ("The owner of a row may do everything, so leave this line out. Or write `.owner` for the person in that column.".into(), ".owner".into()),
            _ => (format!("Write `.{n}` for the person in that column, `Share.person` for those in another table, `signed_in` or `everyone`."), format!(".{n}")),
        };
        self.diag("OP001", format!("`{n}` does not say who that is."), at, Some(&help), Some((at, &to)));
        Err(())
    }
    /// `.a, .b desc`
    fn sorted(&mut self) -> P<Index> {
        let mut out = vec![];
        loop {
            self.expect(".")?;
            let (n, s) = self.ident("a column name")?;
            let desc = self.eat("desc");
            if !desc {
                self.eat("asc");
            }
            out.push((n, s, desc));
            if !self.eat(",") {
                return Ok(out);
            }
        }
    }
    /// One `min` or `max`. False if there is none here.
    fn limit(&mut self, to: &mut Limits) -> P<bool> {
        let place = if self.eat("max") {
            &mut to.max
        } else if self.eat("min") {
            &mut to.min
        } else {
            return Ok(false);
        };
        *place = Some(self.number()?);
        Ok(true)
    }
    fn number(&mut self) -> P<String> {
        let sign = if self.eat("-") { "-" } else { "" };
        let n = match &self.tok {
            T::Int(n) => format!("{sign}{n}"),
            T::Float(n) => format!("{sign}{n}"),
            _ => return self.fail("Expected a number."),
        };
        self.next();
        Ok(n)
    }

    fn ty(&mut self) -> P<Ty> {
        self.ty_with(None)
    }
    /// A type. A field can also limit the items of a list.
    fn ty_with(&mut self, items: Option<&mut Limits>) -> P<Ty> {
        self.deeper(|p| {
            let mut t = if p.eat("[") {
                let t = p.ty()?;
                if let Some(items) = items {
                    while p.limit(items)? {}
                }
                p.expect("]")?;
                Ty::List(Box::new(t))
            } else {
                let (n, s) = p.ident("a type")?;
                match n.as_str() {
                    "Int" => Ty::Int,
                    "Float" => Ty::Float,
                    "Bool" => Ty::Bool,
                    "Text" => Ty::Text,
                    "Email" => Ty::Email,
                    "Time" => Ty::Time,
                    "Date" => Ty::Date,
                    "TimeOfDay" => Ty::TimeOfDay,
                    "Zone" => Ty::Zone,
                    "Language" => Ty::Language,
                    "Url" => Ty::Url,
                    "Html" => Ty::Html,
                    "Xml" => Ty::Xml,
                    "Reply" => Ty::Reply,
                    "Secret" => Ty::Secret,
                    "SecretKey" => Ty::SecretKey,
                    // Without such a key, this can be a type of its own.
                    "PrivateKey" if !p.declares("PrivateKey") => Ty::PrivateKey,
                    "Password" => Ty::Password,
                    "Upload" => Ty::Upload,
                    "Image" => Ty::Image,
                    "File" => Ty::File,
                    "HttpAnswer" => Ty::HttpAnswer,
                    // Without programs, this can be a type of its own.
                    "Ended" if !p.declares("Ended") => Ty::Ended,
                    "SignedIn" => Ty::SignedIn,
                    "Id" => {
                        p.expect("<")?;
                        let (n, _) = p.cased(true, "a table name")?;
                        p.close()?;
                        Ty::Id(n)
                    }
                    "Decimal" if !p.is("<") => {
                        p.diag("OP101", "Say how many decimals it has, like `Decimal<2>`.", s, None, Some((s, "Decimal<2>")));
                        Ty::Err
                    }
                    "Decimal" => {
                        p.next();
                        let at = p.at;
                        let n = p.number()?;
                        p.close()?;
                        n.parse().ok().filter(|n| *n <= MAX_PLACES).map(Ty::Decimal).unwrap_or_else(|| {
                            p.diag("OP101", format!("A Decimal has 0 to {MAX_PLACES} decimals."), at, None, None);
                            Ty::Err
                        })
                    }
                    "Map" => {
                        p.expect("<")?;
                        let k = p.ty()?;
                        p.expect(",")?;
                        let v = p.ty()?;
                        p.close()?;
                        Ty::Map(Box::new(k), Box::new(v))
                    }
                    _ => {
                        let known = [("String", "Text"), ("string", "Text"), ("str", "Text"), ("int", "Int"), ("number", "Int"),
                            ("i64", "Int"), ("bool", "Bool"), ("boolean", "Bool"), ("Boolean", "Bool"), ("float", "Float"),
                            ("DateTime", "Time"), ("LocalTime", "TimeOfDay"), ("TimeZone", "Zone"), ("Timezone", "Zone"), ("Locale", "Language"), ("Lang", "Language"), ("XML", "Xml"),
                            ("Money", "Decimal<2>"), ("Currency", "Decimal<2>"), ("decimal", "Decimal<2>"), ("Numeric", "Decimal<2>"),
                            ("Page", "Reply"), ("Response", "Reply"), ("ApiKey", "SecretKey"), ("Key", "SecretKey"), ("Blob", "File"), ("Bytes", "File"), ("Picture", "Image"), ("HttpResponse", "HttpAnswer")];
                        let other = known.iter().find(|k| k.0 == n);
                        let json = ["Json", "JSON", "Object", "Any"].contains(&n.as_str());
                        if other.is_none() && !json || p.declares(&n) {
                            Ty::Row(n)
                        } else {
                            if let Some((_, to)) = other {
                                p.diag("OP101", format!("There is no type `{n}`. Use `{to}`."), s, None, Some((s, to)));
                            } else {
                                let help = "Declare a `type` with the fields it has, and use that. A column can hold it too.";
                                p.diag("OP101", format!("There is no type `{n}`."), s, Some(help), None);
                            }
                            Ty::Err
                        }
                    }
                }
            };
            if p.eat("?") {
                t = Ty::Opt(Box::new(t));
            }
            Ok(t)
        })
    }

    /// The `>` after a type. In `Decimal<2>= 1` it is half of a `>=`.
    fn close(&mut self) -> P<()> {
        if !self.is(">=") {
            return self.expect(">");
        }
        self.tok = T::Sym("=");
        self.at.0 += 1;
        self.prev = self.at.0;
        Ok(())
    }
    /// Whether the program has a type of its own with this name.
    fn declares(&self, name: &str) -> bool {
        // Looked up once: a program can ask this for every place where it uses a type.
        let all = self.declared.get_or_init(|| {
            let words = || self.src.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty());
            words().zip(words().skip(1)).filter(|(a, _)| ["table", "type", "enum"].contains(a)).map(|(_, b)| b).collect()
        });
        all.contains(name)
    }

    fn uses(&mut self) -> P<Uses> {
        let start = self.at.0;
        let mut names = vec![];
        if !self.eat("uses") {
            return Ok(Uses { names, s: (start, start) });
        }
        loop {
            let from = self.at.0;
            let (mut n, _) = self.ident("an effect")?;
            if self.eat(".") {
                n = format!("{n}.{}", self.ident("an effect")?.0);
            }
            names.push((n, (from, self.prev)));
            if !self.eat(",") {
                break;
            }
        }
        Ok(Uses { names, s: (start, self.prev) })
    }

    /// A string with no `{}` in it.
    fn plain(&mut self, what: &str) -> P<String> {
        if self.tok != T::Quote {
            let f = self.found();
            return self.fail(format!("Expected {what} in quotes, found {f}."));
        }
        let parts = self.string()?;
        self.next();
        match parts.as_slice() {
            [] => Ok(String::new()),
            [Part::Lit(s)] => Ok(s.clone()),
            _ => self.fail(format!("{what} cannot contain `{{}}`.")),
        }
    }

    fn route(&mut self) -> P<Route> {
        let (method, ms) = self.ident("a method")?;
        if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
            self.diag("OP001", format!("Unknown method `{method}`."), ms, Some("Use GET, POST, PUT, PATCH or DELETE."), None);
        }
        let s = self.at;
        if self.tok != T::Quote {
            return self.fail("Expected a path in quotes, like \"/notes/{id: Id<Note>}\".");
        }
        let mut segs = vec![];
        let mut cur = String::new();
        loop {
            let Some(c) = self.rest().chars().next() else { return self.fail("This path has no closing quote.") };
            self.pos += c.len_utf8();
            match c {
                '"' => break,
                '\n' => return self.fail("This path has no closing quote."),
                '/' => {
                    if !cur.is_empty() {
                        segs.push(Seg::Lit(std::mem::take(&mut cur)));
                    }
                }
                '{' => {
                    let before = &self.src[..self.pos - 1];
                    self.next();
                    let (n, ps) = self.cased(false, "a parameter name")?;
                    if !cur.is_empty() || !before.ends_with('/') {
                        self.diag("OP001", "A path parameter must be a whole segment, like \"/notes/{id: Int}\".", ps, None, None);
                    }
                    self.expect(":")?;
                    let (ty, mut limits) = (self.ty()?, Limits::default());
                    let end = self.prev;
                    while self.limit(&mut limits)? {}
                    self.expect_raw("}")?;
                    // "/feed/{id: Int}.xml" would answer at /feed/5/.xml, which nobody asks for.
                    if let Some(c) = self.rest().chars().next().filter(|c| !"/\"\n{".contains(*c)) {
                        let help = "After the `}` comes a `/` or the end of the path. Give the ending a segment of its own, like \"/notes/{id: Int}/feed.xml\".";
                        self.diag("OP001", "A path parameter must be a whole segment, like \"/notes/{id: Int}\".", (self.pos, self.pos + c.len_utf8()), Some(help), None);
                    }
                    segs.push(Seg::Param(Param { name: n, s: ps, ty, end, limits }));
                }
                c if c.is_ascii_alphanumeric() || "-_.~".contains(c) => cur.push(c),
                _ => return self.fail(format!("`{c}` is not allowed in a path.")),
            }
        }
        if !cur.is_empty() {
            segs.push(Seg::Lit(cur));
        }
        let path = one_line(self.src, &self.comments, (s.0 + 1, self.pos - 1));
        let s = (s.0, self.pos);
        if !path.starts_with('/') {
            self.diag("OP001", "A path must start with `/`.", s, None, None);
        }
        if path.contains("//") || (path.len() > 1 && path.ends_with('/')) {
            self.diag("OP001", "A path has no empty parts.", s, Some("Remove the extra `/`."), None);
        }
        self.next();
        let (mut access, mut input) = (None, None);
        let mut uses = Uses { names: vec![], s: (0, 0) };
        let (mut work, mut limit) = (None, None);
        loop {
            let at = self.at;
            if self.eat("work") {
                work = Some(at);
                continue;
            }
            if self.eat("limit") {
                const HOW: &str = "Say how often each visitor may, like `limit 5 per hour`. It is a whole number, and `minute`, `hour` or `day`.";
                if limit.is_some() {
                    self.diag("OP001", "This route already has a `limit`.", at, Some("Write one."), None);
                }
                let T::Int(n @ 1..=1_000_000) = self.tok else { return self.fail(HOW) };
                self.next();
                if !self.eat("per") {
                    return self.fail(HOW);
                }
                let Some(per) = [Per::Minute, Per::Hour, Per::Day].into_iter().find(|p| self.is(p.word())) else { return self.fail(HOW) };
                limit = Some((n as u32, per, (at.0, self.at.1)));
                self.next();
                continue;
            }
            if (access.is_some() && self.is("access")) || (!uses.names.is_empty() && self.is("uses")) {
                let f = self.found();
                self.diag("OP001", format!("This route already has {f}."), at, Some("Write one clause with everything in it."), None);
            }
            if self.eat("access") {
                if self.eat("public") {
                    let mut who = None;
                    if self.eat("(") {
                        who = Some(self.cased(false, "a name for the visitor")?);
                        self.expect(")")?;
                    }
                    access = Some(Access::Public(who));
                } else if self.eat("signed_in") {
                    self.expect("(")?;
                    let (n, ns) = self.cased(false, "a name for the user")?;
                    self.expect(")")?;
                    let when = if self.eat("when") { Some(self.expr()?) } else { None };
                    access = Some(Access::SignedIn(n, ns, when));
                } else if self.eat("signed_by") {
                    self.expect("(")?;
                    let s = self.at;
                    let header = self.tok == T::Quote;
                    let how = if header { self.plain("a header")? } else { self.ident("how it is signed")?.0 };
                    self.expect(",")?;
                    let mut time = None;
                    if header && self.tok == T::Quote {
                        time = Some(self.plain("a header")?);
                        self.expect(",")?;
                    }
                    access = Some(Access::SignedBy { how, header, time, s, key: self.expr()? });
                    self.expect(")")?;
                } else {
                    return self.fail("Expected `public`, `public(visitor)`, `signed_in(user)` or `signed_by(stripe, settings.hook_key)`.");
                }
            } else if self.is("uses") {
                uses = self.uses()?;
            } else if self.is("form") || self.is("query") || self.is("body") {
                let (kind, s) = self.ident("")?;
                if input.is_some() {
                    self.diag("OP001", "A route has one input: form, query or body.", s, None, None);
                }
                let of = if self.is("{") { None } else { Some(self.cased(true, "`{` or a type name")?) };
                let cols = if of.is_some() { vec![] } else { self.columns(None, false)? };
                input = Some(Takes { kind, s, cols, of });
            } else {
                break;
            }
        }
        if uses.names.is_empty() {
            uses.s = (self.at.0, self.at.0);
        }
        let (body, end) = self.body()?;
        Ok(Route { method, path, segs, s, access, work, limit, input, uses, body, end })
    }

    // ---- statements ---------------------------------------------------------

    /// A block, and the span of its closing brace.
    fn body(&mut self) -> P<(Vec<Stmt>, Span)> {
        self.deeper(|p| {
            p.expect("{")?;
            let (mut out, known) = (vec![], p.rows.len());
            loop {
                let at = p.at;
                if p.eat("}") {
                    for r in p.rows.split_off(known).into_iter().filter(|r| !r.used) {
                        p.diag("OP401", format!("No query uses `{}`.", r.name), r.s, Some(&format!("It only says which rows. Load them with `db.all({} limit 100)`, for example, or take it out.", r.name)), None);
                        out.iter_mut().for_each(|s| if let Stmt::Rows(_, at, _, idle) = s { *idle |= *at == r.s });
                    }
                    return Ok((out, at));
                }
                out.push(p.stmt()?);
            }
        })
    }
    fn cond(&mut self) -> P<Cond> {
        if self.eat("let") {
            let (n, s) = self.cased(false, "a name")?;
            self.expect("=")?;
            return Ok(Cond::Let(n, s, self.expr()?));
        }
        Ok(Cond::If(self.expr()?))
    }
    fn stmt(&mut self) -> P<Stmt> {
        let at = self.at;
        if self.is("let") || self.is("var") || self.is("const") {
            if self.is("const") {
                self.diag("OP002", "Write `let`, not `const`.", at, None, Some((at, "let")));
            }
            let var = self.is("var");
            self.next();
            let (name, s) = self.cased(false, "a name")?;
            let ty = if self.eat(":") { Some(self.ty()?) } else { None };
            self.expect("=")?;
            if self.at_rows() {
                if var {
                    self.diag("OP001", "Which rows these are cannot change later, so write `let`.", at, None, Some((at, "let")));
                }
                if ty.is_some() {
                    self.diag("OP001", format!("`{name}` only says which rows, and is not a list of them."), s, Some("Leave out the type and use the name in a query, like `db.all(found limit 100)`. Or load them here, with `db.all(...)` around it."), None);
                }
                return self.chosen(name, s);
            }
            let e = self.with_xml(ty.as_ref().is_some_and(is_xml), |p| p.expr())?;
            return Ok(Stmt::Let { name, s, ty, e, var });
        }
        if self.is("if") {
            let (all, no) = self.branches(|p| Ok(p.body()?.0))?;
            return Ok(Stmt::If(all, no.unwrap_or_default()));
        }
        if self.eat("for") {
            return Ok(Stmt::For(self.turns()?, self.body()?.0));
        }
        if self.eat("return") {
            let e = if self.is("}") { None } else { Some(self.expr()?) };
            return Ok(Stmt::Return(at, e));
        }
        if self.is("while") || self.is("loop") {
            return self.fail("OPlang has no `while`. Use `for x in list` or `for i in range(0, n)`, so every request ends.");
        }
        let e = self.expr()?;
        if self.is("=") {
            if let E::Name(n) = &e.k {
                self.next();
                return Ok(Stmt::Set(n.clone(), e.s, self.expr()?));
            }
            return self.fail("Only a `var` can be assigned. Values themselves never change.");
        }
        Ok(Stmt::Ex(e))
    }
    /// Whether this says which rows, without a query around it.
    fn at_rows(&self) -> bool {
        let next = self.src[self.at.1..].trim_start();
        let word = next.split(|c| !in_word(c)).next().unwrap_or("");
        match &self.tok {
            T::Id(n) if n.starts_with(|c: char| c.is_ascii_uppercase()) => ["for", "with", "where", "any_owner"].contains(&word),
            T::Id(n) => word == "where" && self.rows.iter().any(|r| r.name == *n),
            _ => false,
        }
    }
    /// `where` and what comes after it, on top of what `q` asks already.
    fn when(&mut self, q: &mut Query) -> P<Option<Expr>> {
        if !self.eat("where") {
            return Ok(None);
        }
        let more = self.expr()?;
        // Each query that uses a name has all of this in it.
        if q.filter.iter().chain([&more]).map(|e| crate::walk::row(Op::And, e).len()).sum::<usize>() > MAX_CHAIN {
            return self.fail("Together with what the name stands for, this condition is too long. Split it up.");
        }
        q.filter = Some(match q.filter.take() {
            Some(e) => Expr { s: more.s, k: E::Bin(Op::And, Box::new(e), Box::new(more.clone())) },
            None => more.clone(),
        });
        Ok(Some(more))
    }
    /// `Note for user where ...`, or `found where ...`, which gets the name `name`.
    fn chosen(&mut self, name: String, s: Span) -> P<Stmt> {
        let start = self.at.0;
        let mut q = self.these()?;
        let when = self.when(&mut q)?;
        if q.named.len() >= MAX_DEPTH {
            return self.fail(format!("`{name}` goes by a name that goes by another one, {MAX_DEPTH} times over. Write out some of what they ask."));
        }
        q.named.push((name.clone(), (start, self.prev)));
        if let Some(w) = ["order", "limit", "offset", "lock", "set"].into_iter().find(|w| self.is(w)) {
            let (at, like) = (self.at, if w == "set" { "update" } else { "all" });
            self.diag("OP001", format!("`{w}` belongs in the query that uses `{name}`."), at, Some(&format!("Like `db.{like}({name} {w} ...)`.")), None);
            return Err(());
        }
        let mut loads = vec![];
        when.iter().for_each(|e| crate::walk::expr(e, &mut |e| loads.extend(matches!(e.k, E::Db(..)).then_some(e.s))));
        for s in loads {
            self.diag("OP401", format!("Every query that uses `{name}` would load this again."), s, Some("Load it before, and give it a name of its own."), None);
        }
        self.rows.push(Rows { name: name.clone(), s, used: false, q });
        Ok(Stmt::Rows(name, s, when, false))
    }
    /// What comes after `for`.
    fn turns(&mut self) -> P<Loop> {
        let mut names = vec![self.cased(false, "a name")?];
        if self.eat(",") {
            names.push(self.cased(false, "a name")?);
        }
        self.expect("in")?;
        Ok(Loop { names, over: self.expr()? })
    }
    /// `if a { ... } else if b { ... } else { ... }`. They stand next to each
    /// other, not inside each other, so there can be more of them than blocks
    /// inside blocks.
    fn branches<X>(&mut self, part: impl Fn(&mut Self) -> P<X>) -> P<Branches<X>> {
        let mut all = vec![];
        loop {
            if all.len() > MAX_CHAIN {
                let (at, help) = (self.at, "To pick by one value, use `match`, or a lookup table with a value for each key: `{\"nl\": \"Dutch\", \"fr\": \"French\"}.get(code)`.");
                self.diag("OP001", format!("After {MAX_CHAIN} times `else if`, this is too long."), at, Some(help), None);
                return Err(());
            }
            self.expect("if")?;
            all.push((self.cond()?, part(self)?));
            if !self.eat("else") {
                return Ok((all, None));
            }
            if !self.is("if") {
                return Ok((all, Some(part(self)?)));
            }
        }
    }

    // ---- expressions --------------------------------------------------------

    pub fn expr(&mut self) -> P<Expr> {
        self.deeper(|p| p.binary(0))
    }
    fn op(&self, level: usize) -> Option<Op> {
        let ops: &[(&str, Op)] = match level {
            2 if self.before_any_order() => &[],
            0 => &[("or", Op::Or)],
            1 => &[("and", Op::And)],
            2 => &[("==", Op::Eq), ("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt),
                ("in", Op::In), ("contains", Op::Contains)],
            3 => &[("??", Op::Else)],
            4 => &[("+", Op::Add), ("-", Op::Sub)],
            _ => &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Rem)],
        };
        ops.iter().find(|(s, _)| self.is(s)).map(|o| o.1)
    }
    fn binary(&mut self, level: usize) -> P<Expr> {
        if level == 6 {
            return self.unary();
        }
        let at = self.at.0;
        if level == 2 && self.eat("not") {
            let e = self.deeper(|p| p.binary(2))?;
            return Ok(Expr { s: (at, self.prev), k: E::Not(Box::new(e)) });
        }
        let mut a = self.binary(level + 1)?;
        let mut length = 0;
        while let Some(op) = self.op(level) {
            length += 1;
            if length > MAX_CHAIN {
                return self.fail("This expression is too long. Split it up.");
            }
            if op == Op::Lt && matches!(a.k, E::Html(_)) {
                return self.fail("An element comes after another one here. Put them in `<>` and `</>`, so that together they are one value.");
            }
            self.next();
            // `a ?? b ?? c` is `a ?? (b ?? c)`, because only the last is never `none`.
            let b = if op == Op::Else { self.deeper(|p| p.binary(level))? } else { self.binary(level + 1)? };
            a = Expr { s: (at, self.prev), k: E::Bin(op, Box::new(a), Box::new(b)) };
            if level == 2 && self.op(2).is_some() {
                return self.fail("Comparisons cannot be chained. Join them with `and`.");
            }
        }
        Ok(a)
    }
    fn unary(&mut self) -> P<Expr> {
        let at = self.at.0;
        if self.eat("-") {
            let e = self.deeper(|p| p.unary())?;
            return Ok(Expr { s: (at, self.prev), k: E::Neg(Box::new(e)) });
        }
        let mut e = self.primary()?;
        let mut length = 0;
        loop {
            length += 1;
            if length > MAX_CHAIN {
                return self.fail("This expression is too long. Split it up.");
            }
            // A call or `?` belongs to the line it is on.
            let same_line = !self.src[self.prev..self.at.0].contains('\n');
            if self.eat(".") {
                let fs = self.at;
                let T::Id(n) = self.tok.clone() else { return self.fail("Expected a field name after `.`.") };
                self.next();
                let db = matches!(&e.k, E::Name(d) if d == "db") && self.is("(");
                let k = if db { self.query(n)? } else { E::Field(Box::new(e), n, fs) };
                e = Expr { s: (at, self.prev), k };
            } else if same_line && self.eat("?") {
                e = Expr { s: (at, self.prev), k: E::Try(Box::new(e)) };
            } else if same_line && self.eat("(") {
                let of = if let E::Name(n) = &e.k { n.as_str() } else { "" };
                let (all, xml) = (of == "all", of == "xml");
                let k = if (all || of == "any") && !self.is(")") {
                    let first = self.expr()?;
                    if self.eat("for") {
                        let (turns, cond) = self.loops()?;
                        self.expect(")")?;
                        E::Holds(all, Box::new(asked_of(first, turns, cond)))
                    } else {
                        E::Call(Box::new(e), self.more(first, ")")?)
                    }
                } else {
                    E::Call(Box::new(e), self.with_xml(xml, |p| p.list_until(")"))?)
                };
                e = Expr { s: (at, self.prev), k };
            } else if same_line && self.is("[") {
                let line = self.src[self.at.0..].lines().next().unwrap_or("");
                let after = line.split_once(']').map_or("", |l| l.1.trim_start());
                return self.fail(match after.starts_with('=') && !after.starts_with("==") {
                    true => "OPlang has no `[i] = x`. Build a list or a lookup table in one go, like `{x.id: x.name for x in list}`.",
                    false => "OPlang has no `[i]`. Use `.get(i)`, which returns an optional.",
                });
            } else {
                return Ok(e);
            }
        }
    }
    fn list_until(&mut self, close: &str) -> P<Vec<Expr>> {
        if self.eat(close) {
            return Ok(vec![]);
        }
        let first = self.expr()?;
        self.more(first, close)
    }
    /// The rest of a list that starts with `first`.
    fn more(&mut self, first: Expr, close: &str) -> P<Vec<Expr>> {
        let mut out = vec![first];
        while !self.eat(close) {
            if self.is("=>") || self.is("->") {
                let at = self.at;
                let help = "Go through a list with `[x.name for x in list if x.ok]`. To ask something about all of it, write `all(x > 0 for x in list)` or `any(x > 0 for x in list)`.";
                self.diag("OP001", "Functions without a name do not exist here.", at, Some(help), None);
                return Err(());
            }
            self.expect(",")?;
            if self.eat(close) {
                break;
            }
            out.push(self.expr()?);
        }
        Ok(out)
    }
    fn fields(&mut self, eq: &str) -> P<Vec<(String, Span, Expr)>> {
        let mut out = vec![];
        while !self.is("}") {
            let (n, s) = self.ident("a field name")?;
            self.expect(eq)?;
            out.push((n, s, self.expr()?));
            if !self.is("}") {
                self.expect(",")?;
            }
        }
        self.next();
        Ok(out)
    }

    fn primary(&mut self) -> P<Expr> {
        let at = self.at;
        let k = match self.tok.clone() {
            T::Int(n) => {
                self.next();
                E::Int(n)
            }
            T::Float(n) => {
                self.next();
                E::Float(n)
            }
            T::Quote => {
                let parts = self.string()?;
                self.next();
                E::Str(parts)
            }
            T::Sym("(") => {
                self.next();
                let e = self.expr()?;
                self.expect(")")?;
                return Ok(Expr { s: (at.0, self.prev), k: e.k });
            }
            T::Sym(".") => {
                self.next();
                E::Col(self.ident("a column name")?.0)
            }
            T::Sym("[") => {
                self.next();
                if self.eat("]") {
                    E::List(vec![])
                } else {
                    let first = self.expr()?;
                    if self.eat("for") { self.comp(None, first, "]")? } else { E::List(self.more(first, "]")?) }
                }
            }
            T::Sym("{") => {
                self.next();
                let mut all = vec![];
                loop {
                    if self.eat("}") {
                        break E::Map(all);
                    }
                    let key = self.expr()?;
                    if !self.eat(":") {
                        let (found, at) = (self.found(), self.at);
                        let help = "Braces make a lookup table here, like `{\"a\": 1}`. A value needs no braces, and in text a brace is written `\\{`.";
                        self.diag("OP001", format!("Expected `:`, found {found}."), at, Some(help), None);
                        return Err(());
                    }
                    let value = self.expr()?;
                    if all.is_empty() && self.eat("for") {
                        break self.comp(Some(key), value, "}")?;
                    }
                    all.push((key, value));
                    if !self.is("}") {
                        self.expect(",")?;
                    }
                }
            }
            T::Sym("<") => {
                self.pos = at.0;
                let nodes = self.element()?;
                self.next();
                if self.xml { E::Xml(nodes) } else { E::Html(nodes) }
            }
            T::Id(n) => match n.as_str() {
                "true" | "false" => {
                    self.next();
                    E::Bool(n == "true")
                }
                "none" => {
                    self.next();
                    E::None
                }
                "if" => {
                    // Only the `if` itself. What comes after it is about the
                    // whole value, not just about the last `else`.
                    let (all, no) = self.branches(Self::braced)?;
                    let Some(no) = no else { return self.fail("An `if` used as a value needs an `else`.") };
                    E::If(all, Box::new(no))
                }
                "match" => {
                    self.next();
                    let on = self.expr()?;
                    self.expect("{")?;
                    let mut arms = vec![];
                    while !self.eat("}") {
                        let s = self.at;
                        let pat = if self.eat("else") {
                            None
                        } else {
                            let (e, _) = self.ident("a choice, like `Status.Open`")?;
                            self.expect(".")?;
                            Some((e, self.ident("a choice")?.0))
                        };
                        let s = (s.0, self.prev);
                        self.expect("=>")?;
                        arms.push((pat, s, self.expr()?));
                        self.eat(",");
                    }
                    E::Match(Box::new(on), arms)
                }
                _ => {
                    let (n, s) = self.ident("a value")?;
                    let upper = n.starts_with(|c: char| c.is_ascii_uppercase());
                    if upper && self.eat("{") {
                        E::Rec(n, self.fields(":")?)
                    } else if let Some(w) = ["where", "any_owner", "for", "with"].into_iter().find(|w| upper && self.is(w)) {
                        self.diag("OP001", format!("`{n} {w} ...` only stands in a query, or right after `let found =`."), s,
                            Some("To let an `if` choose the rows, let it choose what to compare with: `let kinds = if let k = query.kind { [k] } else { Kind.all() }`, and then `where .kind in kinds`."), None);
                        return Err(());
                    } else {
                        // That is said once, where it is used as something else.
                        self.rows.iter_mut().filter(|r| r.name == n).for_each(|r| r.used = true);
                        E::Name(n)
                    }
                }
            },
            _ => {
                let f = self.found();
                return self.fail(format!("Expected a value, found {f}."));
            }
        };
        Ok(Expr { s: (at.0, self.prev), k })
    }
    /// One or more loops inside each other, after the first `for`, and the `if` at
    /// the end.
    fn loops(&mut self) -> P<(Vec<Loop>, Option<Expr>)> {
        let mut turns = vec![self.turns()?];
        while self.eat("for") {
            if turns.len() == MAX_LOOPS {
                return self.fail("These are too many loops for one list. Build part of it first.");
            }
            turns.push(self.turns()?);
        }
        let cond = if self.eat("if") { Some(self.expr()?) } else { None };
        if self.is("for") {
            return self.fail("An `if` comes after the last `for`.");
        }
        Ok((turns, cond))
    }
    /// The rest of a list or table that is made in place, after `for`.
    fn comp(&mut self, key: Option<Expr>, value: Expr, close: &str) -> P<E> {
        let (turns, cond) = self.loops()?;
        let (mut order, mut group) = (vec![], None);
        if key.is_none() && self.eat("order") {
            self.eat("by");
            loop {
                let by = self.expr()?;
                let desc = self.eat("desc");
                if !desc {
                    self.eat("asc");
                }
                order.push((by, desc));
                if !self.eat(",") {
                    break;
                }
            }
        }
        if key.is_none() && self.eat("group") {
            self.eat("by");
            group = Some(self.expr()?);
        }
        self.expect(close)?;
        Ok(E::Comp(Box::new(Comp { key, value, turns, cond, order, group })))
    }
    fn braced(&mut self) -> P<Expr> {
        self.expect("{")?;
        let e = self.expr()?;
        self.expect("}")?;
        Ok(e)
    }

    /// `for user with query.code to change`, all of it or some.
    fn whom(&mut self) -> P<Whom> {
        let start = self.at.0;
        let who = if !self.eat("for") || self.eat("everyone") {
            None
        } else {
            let (n, s) = self.cased(false, "the name of who asks")?;
            if self.is(".") && self.at.0 == s.1 {
                let at = (s.1, self.at.1 + self.src[self.at.1..].find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(0));
                self.diag("OP001", format!("`for {n}` is about the person, without a field."), at, None, Some((at, "")));
                return Err(());
            }
            Some(Expr { s, k: E::Name(n) })
        };
        let (mut to, mut code) = (None, None);
        loop {
            let at = self.at;
            if code.is_none() && self.eat("with") {
                // A space ends it: `db.sum(Bill with query.code .cents where ...)`.
                let (n, s) = self.cased(false, "a name for the code")?;
                let mut e = Expr { s, k: E::Name(n) };
                while self.is(".") && self.at.0 == self.prev {
                    self.next();
                    let (n, at) = self.ident("a field name")?;
                    e = Expr { s: (s.0, self.prev), k: E::Field(Box::new(e), n, at) };
                }
                code = Some(e);
            } else if to.is_none() && self.eat("to") {
                match &self.tok {
                    T::Id(n) if may(n).is_some() => to = may(n).map(|m| (m, (at.0, self.at.1))),
                    _ => {
                        let f = self.found();
                        return self.fail(format!("Expected `change` or `delete` after `to`, found {f}."));
                    }
                }
                self.next();
            } else {
                return Ok(Whom { s: (start, self.prev), who, code, to });
            }
        }
    }
    /// `.title, .author.name desc`
    fn by_columns(&mut self) -> P<Vec<(Expr, bool)>> {
        let mut out = vec![];
        loop {
            let at = self.at.0;
            self.expect(".")?;
            let k = E::Col(self.ident("a column name")?.0);
            let mut e = Expr { s: (at, self.prev), k };
            while self.eat(".") {
                let (n, s) = self.ident("a column name")?;
                e = Expr { s: (at, self.prev), k: E::Field(Box::new(e), n, s) };
            }
            let desc = self.eat("desc");
            if !desc {
                self.eat("asc");
            }
            out.push((e, desc));
            if !self.eat(",") {
                return Ok(out);
            }
        }
    }

    /// `Table for user`, before a `where`.
    fn which(&mut self) -> P<Query> {
        // Only the checker knows which tables there are, and says it when this is none.
        let (table, ts) = self.ident("a table name")?;
        let mut q = Query { table, ts, named: vec![], any_owner: None, whom: None, of: None, into: None, filter: None, fields: vec![], paths: vec![], set: None, order: vec![], limit: None, offset: None, reach: None, reach_at: 0, lock: None, end: 0 };
        let at = self.at;
        if self.eat("any_owner") {
            q.any_owner = Some(at);
        }
        if self.is("for") || self.is("with") {
            q.whom = Some(self.whom()?);
        }
        Ok(q)
    }
    /// The rows that got the name which is here.
    fn by_name(&mut self) -> Option<Query> {
        let T::Id(n) = &self.tok else { return None };
        let r = self.rows.iter_mut().rev().find(|r| r.name == *n)?;
        r.used = true;
        Some(r.q.clone())
    }
    /// The rows that a query is about, or some of which get another name.
    fn these(&mut self) -> P<Query> {
        let Some(q) = self.by_name() else { return self.which() };
        self.next();
        Ok(q)
    }

    /// `db.NAME(Table for user where ... set ... order ... limit ... offset ...)`
    fn query(&mut self, name: String) -> P<E> {
        self.expect("(")?;
        let mut q = self.these()?;
        if self.is(".") || self.is("(") || self.is("-") || matches!(self.tok, T::Int(_) | T::Float(_)) {
            q.of = Some(self.expr()?);
        } else if self.eat("into") {
            q.into = Some(self.cased(true, "a type name")?);
            self.expect("{")?;
            q.fields = self.fields(":")?;
        } else if self.eat("{") {
            q.fields = self.fields(":")?;
        }
        self.when(&mut q)?;
        let at = self.at;
        if self.eat("set") {
            q.set = Some(at);
            loop {
                self.expect(".")?;
                let mut names = vec![self.ident("a column name")?];
                while self.eat(".") {
                    names.push(self.ident("a field name")?);
                }
                self.expect("=")?;
                let value = self.expr()?;
                if names.len() > 1 {
                    q.paths.push(Path { names, value });
                } else if let Some((n, s)) = names.pop() {
                    q.fields.push((n, s, value));
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        if self.eat("order") {
            self.eat("by");
            q.order = self.by_columns()?;
        }
        q.end = self.prev;
        if self.eat("limit") {
            q.limit = Some(self.expr()?);
        }
        if self.eat("offset") {
            q.offset = Some(self.expr()?);
            q.reach_at = self.prev;
            if self.eat("max") {
                let at = self.at;
                q.reach = Some((self.number()?, at));
            }
        }
        let at = self.at;
        if self.eat("lock") {
            q.lock = Some(at);
        }
        if let Some(w) = ["for", "with", "any_owner"].into_iter().find(|w| self.is(w)) {
            let whose = match w {
                "for" => "for user",
                "with" => "with query.code",
                w => w,
            };
            let (before, help) = match q.named.first() {
                Some((n, _)) => ("the table", format!("Where `{n}` is made: `let {n} = {} {whose} ...`.", q.table)),
                None => ("the name of the table", format!("Like `db.{name}({} {whose} ...)`.", q.table)),
            };
            self.diag("OP001", format!("`{w}` comes right after {before}."), at, Some(&help), None);
            return Err(());
        }
        self.expect(")")?;
        Ok(E::Db(name, Box::new(q)))
    }

    /// Runs `f` where elements are XML, if `on`.
    fn with_xml<X>(&mut self, on: bool, f: impl FnOnce(&mut Self) -> P<X>) -> P<X> {
        let old = self.xml;
        self.xml |= on;
        let r = f(self);
        self.xml = old;
        r
    }

    /// Reads a string. On entry `tok` is the opening quote; on exit `pos` is
    /// just past the closing one and the caller moves on.
    fn string(&mut self) -> P<Vec<Part>> {
        let start = self.at.0;
        self.pos = self.at.1;
        if let Some(text) = self.src[start..].strip_prefix("\"\"\"") {
            let Some(n) = text.find("\"\"\"") else { return self.fail("This text has no closing `\"\"\"`.") };
            // More quotes than three belong to the text.
            let n = n + text[n + 3..].bytes().take_while(|b| *b == b'"').count();
            self.pos = start + n + 6;
            self.at = (start, self.pos);
            let text = as_written(&text[..n].replace("\r\n", "\n"));
            return Ok(if text.is_empty() { vec![] } else { vec![Part::Lit(text)] });
        }
        let mut parts = vec![];
        let mut lit = String::new();
        loop {
            let Some(c) = self.rest().chars().next() else {
                self.at = (start, start + 1);
                return self.fail("This text has no closing quote.");
            };
            self.pos += c.len_utf8();
            match c {
                '"' => break,
                '\\' => {
                    let at = self.pos - 1;
                    let n = self.rest().chars().next();
                    self.pos += n.map_or(0, char::len_utf8);
                    match n {
                        Some('n') => lit.push('\n'),
                        Some('t') => lit.push('\t'),
                        Some(c @ ('"' | '\\' | '{' | '}')) => lit.push(c),
                        _ => {
                            let s = (at, self.pos);
                            let help = r#"For a pattern, write it between three quotes, where a `\` stays as it is: `"""\s+"""`."#;
                            self.diag("OP001", "Unknown escape. Use \\n, \\t, \\\", \\\\, \\{ or \\}.", s, Some(help), None);
                        }
                    }
                }
                '{' => {
                    if !lit.is_empty() {
                        parts.push(Part::Lit(std::mem::take(&mut lit)));
                    }
                    self.next();
                    parts.push(Part::Ex(self.expr()?));
                    self.expect_raw("}")?;
                }
                // A line break is the same one, whoever saved the file.
                '\r' if self.rest().starts_with('\n') => {}
                c => lit.push(c),
            }
        }
        if !lit.is_empty() {
            parts.push(Part::Lit(lit));
        }
        self.at = (start, self.pos);
        Ok(parts)
    }

    // ---- HTML ---------------------------------------------------------------

    fn skip_space(&mut self) {
        let r = self.rest();
        self.pos += r.len() - r.trim_start().len();
    }
    fn raw_name(&mut self) -> &'s str {
        let r = self.rest();
        let xml = self.xml;
        let n = r.find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && !(xml && "_.:".contains(c))).unwrap_or(r.len());
        self.pos += n;
        &r[..n]
    }
    fn raw_fail<X>(&mut self, at: usize, msg: impl Into<String>) -> P<X> {
        self.at = (at, at + self.src[at..].chars().next().map_or(0, char::len_utf8));
        self.fail(msg)
    }

    /// Reads one element, or `<>...</>`. `pos` starts at `<` and ends past it.
    fn element(&mut self) -> P<Vec<Node>> {
        self.deeper(|p| {
            let at = p.pos;
            p.pos += 1;
            let name = p.raw_name().to_string();
            let s = (at + 1, p.pos);
            let mut attrs = vec![];
            loop {
                p.skip_space();
                if p.rest().starts_with("/>") {
                    p.pos += 2;
                    return Ok(vec![Node::Elem { name, s, attrs, kids: vec![] }]);
                }
                if p.rest().starts_with('>') {
                    p.pos += 1;
                    break;
                }
                let a = p.pos;
                let n = p.raw_name().to_string();
                if n.is_empty() {
                    return p.raw_fail(a, format!("Expected an attribute or `>` in <{name}>. To compare values here, put spaces around `<`."));
                }
                let ns = (a, p.pos);
                let mut v = Attr::Flag;
                if p.rest().starts_with('=') {
                    p.pos += 1;
                    p.next();
                    if p.tok == T::Quote {
                        v = Attr::Str(p.string()?);
                    } else {
                        p.expect("{")?;
                        v = Attr::Ex(p.expr()?);
                        p.expect_raw("}")?;
                    }
                }
                attrs.push((n, ns, v));
            }
            if !p.xml && VOID.contains(&name.as_str()) {
                return Ok(vec![Node::Elem { name, s, attrs, kids: vec![] }]);
            }
            let mut kids = vec![];
            loop {
                let r = p.rest();
                let Some(n) = r.find(['<', '{', '}']) else {
                    return p.raw_fail(at, format!("<{name}> is never closed."));
                };
                p.pos += n;
                if let Some(t) = tidy(&r[..n]) {
                    if let Some(name) = p.xml.then(|| foreign(&t)).flatten() {
                        let from = p.pos - n;
                        p.diag("OP501", format!("XML does not know `{name}`."), (from, p.pos), Some(XML_KNOWS), None);
                    }
                    kids.push(Node::Text(t));
                }
                let r = p.rest();
                if r.starts_with("</") {
                    let at = p.pos;
                    p.pos += 2;
                    let close = p.raw_name();
                    p.skip_space();
                    if close != name || !p.rest().starts_with('>') {
                        return p.raw_fail(at, format!("Expected </{name}>, found </{close}>."));
                    }
                    p.pos += 1;
                    break;
                } else if r.starts_with('<') {
                    kids.extend(p.element()?);
                } else if r.starts_with('{') {
                    p.pos += 1;
                    p.next();
                    kids.push(p.node()?);
                    p.expect_raw("}")?;
                } else {
                    return p.raw_fail(p.pos, "Unexpected `}`. To show a brace, write {\"}\"}.");
                }
            }
            Ok(if name.is_empty() { kids } else { vec![Node::Elem { name, s, attrs, kids }] })
        })
    }

    /// `for`, `if` or a value, inside braces in HTML.
    fn node(&mut self) -> P<Node> {
        if self.eat("for") {
            return Ok(Node::For(self.turns()?, self.nodes()?));
        }
        if self.is("if") {
            let (all, no) = self.branches(Self::nodes)?;
            return Ok(Node::If(all, no.unwrap_or_default()));
        }
        Ok(Node::Ex(self.expr()?))
    }
    fn nodes(&mut self) -> P<Vec<Node>> {
        self.deeper(Self::block)
    }
    /// What is in the braces of an `if` or a `for` in HTML.
    fn block(&mut self) -> P<Vec<Node>> {
        self.expect("{")?;
        let mut out = vec![];
        // Whether the last thing was a value without braces.
        let mut bare = false;
        while !self.eat("}") {
            if self.is("<") {
                self.pos = self.at.0;
                out.extend(self.element()?);
                self.next();
                bare = false;
            } else if self.is("{") {
                let start = self.at.0;
                self.next();
                let from = self.at.0;
                let node = self.node()?;
                let inside = &self.src[from..self.prev];
                // A comment there would get lost.
                let clean = [&self.src[start + 1..from], &self.src[self.prev..self.at.0]].iter().all(|t| t.trim().is_empty());
                self.expect("}")?;
                let s = (start, self.prev);
                // A value would run into what comes after it: `n <b>`, `a -b`.
                let alone = !matches!(node, Node::Ex(_)) || self.is("}");
                let (help, group) = ("To put a value next to something else, group them: `<>{n} <b>x</b></>`.", format!("<>{{{inside}}}</>"));
                // And the value before it would run into this one, whatever is put here: `n -n`, `n <>`.
                let after = bare && matches!(node, Node::Ex(_));
                let edit = (clean && !after).then_some((s, if alone { inside } else { &group }));
                self.diag("OP002", "Directly inside a block, `if`, `for` and values take no braces.", s, (!alone || after).then_some(help), edit);
                out.push(node);
                bare = false;
            } else {
                let node = self.node()?;
                bare = matches!(node, Node::Ex(_));
                out.push(node);
            }
        }
        Ok(out)
    }
}

pub use crate::parse::unseen;
/// Where a text has such characters, and which ones. Three kinds are left out
/// where emoji and languages need them: a heart as an emoji ends with one that
/// picks how it is drawn (U+FE0F), a family is people with U+200D between them,
/// and Persian keeps two letters apart with U+200C. They are fine after a
/// character that people see and that English is not written with. After
/// "admin", one would only make a second text that looks the same.
pub fn unseen_in(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    // The character before, and whether it picked how the one before it is drawn.
    let (mut before, mut picked) = (' ', false);
    text.char_indices().filter(move |&(at, c)| {
        let seen = !before.is_ascii() && !before.is_whitespace() && !unseen(before);
        let picks = matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}');
        // The keys of a phone as emoji: a digit, this, and a box around both.
        let key = c == '\u{fe0f}' && matches!(before, '0'..='9' | '#' | '*') && text[at + c.len_utf8()..].starts_with('\u{20e3}');
        let fine = match c {
            _ if picks => seen || key,
            '\u{200c}' | '\u{200d}' => seen || picked,
            _ => !unseen(c),
        };
        (before, picked) = (c, picks && fine);
        !fine
    })
}
/// A piece of a program on one line and without its comments, so that nothing
/// in it can pass for something that we say.
pub fn one_line(src: &str, comments: &[Span], s: Span) -> String {
    let (mut out, mut at) = (String::new(), s.0);
    for c in comments[comments.partition_point(|c| c.0 < s.0)..].iter().take_while(|c| c.1 <= s.1) {
        out += &src[at..c.0];
        at = c.1;
    }
    flat(&(out + &src[at..s.1]))
}
pub fn flat(text: &str) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}
/// What `all(...)` or `any(...)` goes through. In a query, an `if` that is only
/// about the list is worked out before that: `for w in words if w.len() > 2`.
fn asked_of(value: Expr, mut turns: Vec<Loop>, mut cond: Option<Expr>) -> Comp {
    use crate::sql::has_col;
    let plain = |value, turns, cond| Comp { key: None, value, turns, cond, order: vec![], group: None };
    if let [l] = &mut turns[..] {
        let fits = |e: &Expr| l.names.len() == 1 && has_col(&value) && !has_col(&l.over) && !has_col(e);
        if let Some(e) = cond.take_if(|e| fits(e)) {
            let ((name, s), over) = (l.names[0].clone(), (l.over.s.0, e.s.1));
            let k = E::Comp(Box::new(plain(Expr { s, k: E::Name(name) }, vec![l.clone()], Some(e))));
            l.over = Expr { s: over, k };
        }
    }
    plain(value, turns, cond)
}
/// Whether this can be part of a name or a number.
fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn is_xml(t: &Ty) -> bool {
    match t {
        Ty::Xml => true,
        Ty::Opt(t) | Ty::List(t) => is_xml(t),
        _ => false,
    }
}
pub const XML_KNOWS: &str = "Write the character itself, or its number, like `&#233;`. XML only has `&amp;`, `&lt;`, `&gt;`, `&quot;` and `&apos;`.";
/// The first name like `&nbsp;` that only HTML has.
pub fn foreign(text: &str) -> Option<String> {
    let names = text.split('&').skip(1).filter_map(|t| t.split_once(';')).map(|t| t.0);
    let mut names = names.filter(|n| !n.starts_with('#') && !["amp", "lt", "gt", "quot", "apos"].contains(n));
    names.next().map(|n| format!("&{n};"))
}
/// Text between three quotes: without the line breaks right after the first and
/// before the last ones, and without the spaces that all lines start with.
fn as_written(s: &str) -> String {
    let Some((_, body)) = s.split_once('\n').filter(|(first, _)| first.trim().is_empty()) else { return s.into() };
    let mut lines: Vec<&str> = body.split('\n').collect();
    lines.pop_if(|l| l.trim().is_empty());
    let indent = |l: &&str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let least = lines.iter().filter(|l| !l.trim().is_empty()).map(indent).min().unwrap_or(0);
    lines.iter().map(|l| l.get(least..).unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// Same whitespace rule as JSX: line breaks and indentation disappear, spaces
/// within a line stay.
fn tidy(s: &str) -> Option<String> {
    let lines: Vec<&str> = s.split('\n').collect();
    let last = lines.len() - 1;
    let mut parts = vec![];
    for (i, l) in lines.iter().enumerate() {
        let l = if i > 0 { l.trim_start() } else { l };
        let l = if i < last { l.trim_end() } else { l };
        if !l.is_empty() {
            parts.push(l);
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(escaped(&parts.join(" ")))
}
/// Text that is written in place, for a page. An `&` stays one where it starts
/// an entity.
pub fn escaped(mut rest: &str) -> String {
    let mut out = String::new();
    while let Some(i) = rest.find(['&', '<', '>']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        // Only as far as an entity can go, and not through all of a long text for every `&`.
        let entity = tail.bytes().take(12).position(|b| b == b';').is_some_and(|n| n >= 2 && tail[1..n].chars().all(|c| c.is_ascii_alphanumeric() || c == '#'));
        out.push_str(match tail.as_bytes()[0] {
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ if entity => "&",
            _ => "&amp;",
        });
        rest = &tail[1..];
    }
    out + rest
}
