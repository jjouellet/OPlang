"""What programs do with databases that have something in them already: from an older version, or from
another program. Every check has a database of its own. Usage: databases.py [build | run | names of checks]"""
import base64, concurrent.futures, filecmp, hashlib, itertools, json, os, re, select, shutil, signal, socket, socketserver, ssl, struct, subprocess, sys, threading, time
from client import Holding, MYSQLS, PG, Server, check, finish, mysql, psql, ready, token, until, waiting

HOME = "/tmp/databases"
Server.ports = itertools.count(19500)
# What tests/live.sh sets for its other programs, these have no setting for.
for name in [n for n in os.environ if n.startswith("APP_")]: del os.environ[name]

def at_once(n, f):
    """What each of them gets."""
    with concurrent.futures.ThreadPoolExecutor(n) as pool: return list(pool.map(lambda _: f(), range(n)))

# ---- small programs ----
PAPERS = """
enum State { Open, Done }
table Paper {
  title: Text max 99
  state: State = State.Open
  note: Text? max 99
  pages: Int = 1
  left: Text max 9 = "x"
  tags: [Text min 2 max 5] max 3 = []
  mail: Email?
  copies: [Email] max 3 = []
  lines: [Line] max 3 = []
}
type Line { sku: Text max 4 price: Decimal<2> min 0.00 max 100.00 }
table Old { n: Int }
table Kept { n: Int }
route POST "/old" access public uses db.write { db.insert(Old { n: 1 }) db.insert(Kept { n: 1 }) return json("saved") }
"""
ROUTES = """
route POST "/papers" access public form { title: Text max 99, note: Text? max 99 } uses db.write { return json(db.insert(Paper { title: form.title, note: form.note }).id) }
route GET "/papers" access public uses db.read { return json([[p.title, "{p.state}", p.note ?? "-", "{p.pages}"] for p in db.all(Paper order .id limit 100)]) }
"""
NEXT = """
enum Status { Open, Finished as "Done" }
table Document as "paper" {
  heading: Text max 99 as "title" unique
  status: Status = Status.Open as "state"
  note: Text max 99 = "nothing"
  pages: Int?
  added: Int = 7
  tags: [Text min 2 max 5] max 3 = []
  mail: Email?
  copies: [Email] max 3 = []
  lines: [Line] max 3 = []
  drop .left
  index .pages
}
type Line { sku: Text max 4 price: Decimal<2> min 0.00 max 100.00 }
drop table Old
route POST "/papers" access public form { title: Text max 99 } uses db.write { return json(db.insert(Document { heading: form.title, status: Status.Finished })?.id) }
route GET "/papers" access public uses db.read { return json([[p.heading, "{p.status}", p.note, "{p.pages ?? 0}", "{p.added}"] for p in db.all(Document order .id limit 100)]) }
"""
# Made by another program, the way many of them do it.
SHOP_SQL = """
create extension citext; create schema billing;
create type billing.state as enum ('pending', 'paid', 'it''s off'); create domain billing.word as text check (value <> '') not null;
create domain billing.money as numeric(12,2) check (value >= 0);
create table customers (id serial primary key, email citext not null unique, full_name varchar(80) not null, "created at" timestamp not null default now(), plan char(4), labels text[] not null default '{}', secret text);
create table billing.invoices (id uuid primary key default gen_random_uuid(), customer_id integer not null references customers(id) on delete cascade, state billing.state not null default 'pending', total billing.money not null, data json, due date, note varchar(10), was billing.state, word billing.word default 'w');
create index on billing.invoices (customer_id);
create table settings (key varchar(40) primary key, value text not null);
create table log (at timestamptz not null default now(), line text not null);
create view busy as select customer_id::bigint as customer, count(*) as n from billing.invoices group by 1;
insert into customers (email, full_name, "created at", plan, labels, secret) values ('Ann@Example.com', 'Ann', '2026-01-31 12:00', 'gold', '{a,b}', 'x'), ('bob@example.com', 'Bob', '2026-02-01 00:00', null, '{}', 'y');
insert into billing.invoices (customer_id, state, total, due, data) values (1, 'paid', 10.50, '2026-03-01', '{"vip": true}'), (1, 'it''s off', 1, null, null), (2, 'pending', 99.99, null, null);
insert into settings values ('theme', 'dark');
"""
SHOP = """
enum Stage { Pending as "pending" then Off, Paid as "paid", Off as "it's off" then Paid }
table Customer existing "customers" {
  id: Int
  mail: Email as "email" unique
  name: Text max 80 as "full_name"
  since: Time = now as "created at"
  plan: Text? max 4
  labels: [Text] = []
}
table Invoice existing "billing.invoices" {
  id: Uuid
  customer: Id<Customer> as "customer_id"
  stage: Stage = Stage.Pending as "state"
  total: Decimal<2> min 0.00
  due: Date?
  note: Text? max 10
  more: Extra? as "data"
  was: Stage? in any order
  index .customer
  index .total
}
type Extra { vip: Bool }
table Setting existing "settings" { id: Text max 40 as "key" value: Text max 99 }
table Busy existing "busy" { id: none customer: Id<Customer> n: Int }
table Entry existing "log" { id: none at: Time = now text: Text max 99 as "line" }
table Remark { customer: Id<Customer> text: Text max 99 mail: Email? }

route GET "/customers" access public uses db.read { return json(db.all(Customer order .id limit 50)) }
route GET "/customers/by" access public query { mail: Email } uses db.read { return json(db.one(Customer where .mail == query.mail)?.name) }
route POST "/customers" access public form { mail: Email, name: Text max 80 } uses db.write { return json(db.insert(Customer { mail: form.mail, name: form.name })?.id) }
type Bill { id: Id<Invoice> name: Text? stage: Stage total: Decimal<2> due: Date? vip: Extra? }
route GET "/invoices" access public query { stage: Stage? } uses db.read {
  let all = db.all(Invoice into Bill { id: .id, name: .customer.name, stage: .stage, total: .total, due: .due, vip: .more } order .total limit 50)
  return json([b for b in all if query.stage == none or b.stage == query.stage])
}
route GET "/invoices/paid" access public uses db.read { return json([i.total for i in db.all(Invoice where .stage == Stage.Paid order .id limit 50)]) }
type PerStage { stage: Stage n: Int total: Decimal<2> }
route GET "/invoices/totals" access public uses db.read { return json(db.group(Invoice into PerStage { stage: .stage, n: count(), total: sum(.total) } order .total limit 9)) }
route GET "/invoices/{id: Id<Invoice>}" access public uses db.read { return json(db.one(Invoice where .id == id)?.total) }
route POST "/invoices" access public form { customer: Id<Customer>, total: Decimal<2> min 0.00 max 9999.00, vip: Bool } uses db.write {
  return json(db.insert(Invoice { customer: form.customer, total: form.total, more: Extra { vip: form.vip } }).id)
}
route POST "/invoices/{id: Id<Invoice>}" access public form { stage: Stage, note: Text max 20 } uses db.write { return json(db.update(Invoice where .id == id set .stage = form.stage, .note = form.note)) }
route POST "/invoices/{id: Id<Invoice>}/pay" access public uses db.write { return json(db.update(Invoice where .id == id set .was = .stage, .stage = Stage.Paid)) }
route POST "/invoices/{id: Id<Invoice>}/undo" access public uses db.write { return json(db.update(Invoice where .id == id set .stage = .was ?? .stage, .was = none)) }
route POST "/invoices/{id: Id<Invoice>}/delete" access public uses db.write { return json(db.delete(Invoice where .id == id)) }
route GET "/settings/{id: Id<Setting>}" access public uses db.read { return json(db.one(Setting where .id == id)?.value) }
route POST "/settings" access public form { name: Text min 1 max 40, value: Text max 99 } uses db.write { return json(db.insert(Setting { id: form.name, value: form.value }) != none) }
route GET "/busy" access public uses db.read { return json(db.all(Busy order .customer limit 9)) }
route POST "/log" access public form { text: Text max 99 } uses db.write, db.read { db.insert(Entry { text: form.text }) return json(db.count(Entry)) }
route POST "/remarks" access public form { customer: Id<Customer>, text: Text max 99 } uses db.read, db.write {
  let c = db.one(Customer where .id == form.customer)?
  return json(db.insert(Remark { customer: c.id, text: form.text, mail: c.mail }).id)
}
type Said { text: Text name: Text? mail: Email? }
route GET "/remarks" access public uses db.read { return json(db.all(Remark into Said { text: .text, name: .customer.name, mail: .mail } order .id limit 50)) }
"""
# The same tables, and hardly anything of it is right.
WRONG = """
enum Stage { Pending as "pending", Paid as "paid", Sent as "sent" }
table Customer existing "customers" { id: Int name: Int as "full_name" nick: Text plan: Text since: Time? as "created at" label: Text as "secret" unique }
table Invoice existing "billing.invoices" { id: Int stage: Stage as "state" total: Decimal<3> }
table Entry existing "log" { at: Time text: Text as "line" }
table Nowhere existing "nowhere" { id: none n: Int }
route GET "/" access public uses db.read { return json(db.count(Customer) + db.count(Invoice) + db.count(Entry) + db.count(Nowhere)) }
route POST "/" access public uses db.write { return json(db.insert(Customer { name: 1, nick: "a", plan: "b", label: "c" }) != none) }
"""
# Tables in another database altogether, in MariaDB and in MySQL.
MARKET_SQL = """
create table customers (id int unsigned not null auto_increment primary key, email varchar(190) not null unique, full_name varchar(80) character set latin1 not null, `created at` datetime not null default current_timestamp,
  plan char(4), labels json not null, active tinyint(1) not null default 1, vip bit(1) not null default b'0', score float, born date, wakes time, points bigint unsigned not null default 0, before_that smallint not null default 0, secret text, key (full_name), key (plan));
create table bills (id char(36) not null primary key, customer_id int unsigned not null, state enum('pending', 'paid', 'it''s off') not null default 'pending', total decimal(12,2) not null, due date, note varchar(10), data json, sent timestamp(6) null,
  foreign key (customer_id) references customers(id) on delete cascade);
create table words (`key` varchar(40) not null primary key, value text not null);
create table log (at datetime(6) not null, line text not null, key (at));
create view busy as select customer_id as customer, count(*) as n from bills group by customer_id;
insert into customers (email, full_name, `created at`, plan, labels, active, vip, score, born, wakes, points) values ('Ann@Example.com', 'Ann é', '2026-01-31 12:00:00', 'gold', '["a", "b"]', 1, 1, 0.1, '1969-12-31', '06:30:00', 5),
  ('bob@example.com', 'Bob 100%_', '2026-02-01 00:00:00', null, '[]', 0, 0, null, null, null, 1000);
insert into bills (id, customer_id, state, total, due, data, sent) values ('00000000-0000-4000-8000-000000000001', 1, 'paid', 10.50, '2026-03-01', '{"vip": true, "tags": ["x"]}', '2026-03-02 23:59:59.123456'),
  ('00000000-0000-4000-8000-000000000002', 1, 'it''s off', 1, null, null, null), ('00000000-0000-4000-8000-000000000003', 2, 'pending', 99.99, null, null, null);
insert into words values ('theme', 'dark');
"""
MARKET = """
settings { market_db: SecretKey }
database market mysql settings.market_db
enum Stage { Pending as "pending" then Off, Paid as "paid", Off as "it's off" then Paid }
table Customer existing "customers" in market {
  id: Int
  mail: Email as "email" unique
  name: Text max 80 as "full_name"
  since: Time = now as "created at"
  plan: Text? max 4
  labels: [Text max 9] max 3 = []
  active: Bool = true
  vip: Bool = false
  score: Float?
  born: Date?
  wakes: TimeOfDay?
  points: Int min 0 max 1000 = 0
  before: Int = 0 as "before_that"
  index .name
  index .plan, .id
}
table Bill existing "bills" in market {
  id: Uuid
  customer: Id<Customer> as "customer_id"
  stage: Stage = Stage.Pending as "state"
  total: Decimal<2> min 0.00
  due: Date?
  note: Text? max 10
  more: Extra? as "data"
  sent: Time?
  index .customer
  index .total
}
type Extra { vip: Bool tags: [Text max 9] max 3 }
table Word existing "words" in market { id: Text max 40 as "key" value: Text max 99 }
table Busy existing "busy" in market { id: none customer: Id<Customer> n: Int }
table Entry existing "log" in market { id: none at: Time = now text: Text max 99 as "line" index .at }
table Remark { customer: Id<Customer> text: Text max 99 unique mail: Email? }

route GET "/customers" access public uses db.read { return json(db.all(Customer order .id limit 50)) }

route GET "/customers/like" access public query { q: Text max 99 } uses db.read { return json([c.id for c in db.all(Customer where .name contains query.q order .id limit 9)]) }
route GET "/customers/words" access public query { q: Text max 99 } uses db.read {
  let words = query.q.split(" ")
  let each = db.all(Customer where all(.name contains w or .mail contains w for w in words) order .id limit 9)
  let any = db.all(Customer where any(.name contains w for w in words if w != "x") order .id limit 9)
  return json([[c.id for c in each], [c.id for c in any]])
}
route GET "/customers/in" access public query { ids: [Id<Customer>] max 9 } uses db.read {
  return json([[c.id for c in db.all(Customer where .id in query.ids order .id limit 9)], [c.id for c in db.all(Customer where not (.id in query.ids) order .id desc limit 9)]])
}
route GET "/customers/plan" access public query { plan: Text? max 9 } uses db.read {
  return json([[c.id for c in db.all(Customer where .plan == query.plan order .id limit 9)], [c.id for c in db.all(Customer where .plan != query.plan order .id limit 9)]])
}
route GET "/customers/page" access public query { from: Int min 0 max 999, size: Int min 0 max 50 } uses db.read { return json([c.id for c in db.all(Customer order .name desc, .id limit query.size offset query.from max 999)]) }
route GET "/customers/by" access public query { mail: Email } uses db.read { return json(db.one(Customer where .mail == query.mail)?.name) }
route GET "/customers/old" access public query { day: Date } uses db.read { return json(db.count(Customer where .plan == "gold" and .since.date() <= query.day and (.born ?? query.day) < query.day)) }
route POST "/customers" access public form { mail: Email, name: Text max 80, plan: Text? max 4, score: Float? min -9 max 9, born: Date?, wakes: TimeOfDay?, labels: [Text max 9] max 3, vip: Bool } uses db.write {
  let c = db.insert(Customer { mail: form.mail, name: form.name, plan: form.plan, score: form.score, born: form.born, wakes: form.wakes, labels: form.labels, vip: form.vip })?
  return json(c)
}
route POST "/customers/{id: Id<Customer>}/points" access public form { by: Int min -9999 max 9999 } uses db.write {
  return json(db.update(Customer where .id == id set .points = .points + form.by, .before = .points))
}
route POST "/customers/{id: Id<Customer>}/one" access public uses db.read, db.write {
  let c = db.one(Customer where .id == id lock)?
  return json(db.update(Customer where .id == c.id set .points = c.points + 1))
}
type Line { id: Id<Bill> name: Text? stage: Stage total: Decimal<2> due: Date? more: Extra? sent: Time? day: Date? }
route GET "/bills" access public uses db.read {
  return json(db.all(Bill into Line { id: .id, name: .customer.name, stage: .stage, total: .total, due: .due, more: .more, sent: .sent, day: .sent.date() } where .customer.points > 0 order .total limit 50))
}
type PerStage { stage: Stage n: Int total: Decimal<2> mean: Float? last: Date? }
route GET "/bills/totals" access public uses db.read { return json(db.group(Bill into PerStage { stage: .stage, n: count(), total: sum(.total), mean: avg(.total), last: max(.due) } order .total limit 9)) }
type Sums { all: Decimal<2> less: Decimal<2> mean: Float? most: Decimal<2>? points: Int n: Int }
route GET "/bills/sums" access public uses db.read {
  return json(Sums { all: db.sum(Bill .total * 2), less: db.sum(Bill .total where .total < 0), mean: db.avg(Bill .total), most: db.max(Bill .total), points: db.sum(Customer .points), n: db.count(Bill where .stage in [Stage.Paid, Stage.Off]) })
}
route GET "/bills/{id: Id<Bill>}" access public uses db.read { return json(db.one(Bill where .id == id)?.total) }
route POST "/bills" access public body { customer: Id<Customer>, total: Decimal<2> min 0.00 max 9999.00, more: Extra? } uses db.write {
  return json(db.insert(Bill { customer: body.customer, total: body.total, more: body.more }).id)
}
route POST "/bills/{id: Id<Bill>}" access public form { stage: Stage, note: Text max 20 } uses db.write { return json(db.update(Bill where .id == id set .stage = form.stage, .note = form.note)) }
route POST "/bills/{id: Id<Bill>}/pay" access public uses db.write { return json(db.update(Bill where .id == id set .stage = Stage.Paid)) }
route POST "/bills/{id: Id<Bill>}/delete" access public uses db.write { return json(db.delete(Bill where .id == id)) }
route GET "/words/{id: Id<Word>}" access public uses db.read { return json(db.one(Word where .id == id)?.value) }
route POST "/words" access public form { name: Text min 1 max 40, value: Text max 200 } uses db.write { return json(db.insert(Word { id: form.name, value: form.value }) != none) }
route GET "/busy" access public uses db.read { return json(db.all(Busy order .customer limit 9)) }
route POST "/log" access public form { text: Text max 99 } uses db.write, db.read, clock { db.insert(Entry { text: form.text }) return json(db.count(Entry where .at > time.now().plus_seconds(-60))) }
route POST "/remarks" access public form { customer: Id<Customer>, text: Text max 99 } uses db.read, db.write {
  let c = db.one(Customer where .id == form.customer)?
  let w = db.insert(Word { id: form.text, value: "said" })?
  let r = db.insert(Remark { customer: c.id, text: form.text, mail: c.mail })?
  return json(["{w.id}", r.text])
}
route GET "/remarks" access public uses db.read { return json(db.all(Remark order .id limit 50)) }
"""
WORDS = """
settings { market_db: SecretKey }
database market mysql settings.market_db
table Word existing "words" in market { id: Text max 40 as "key" value: Text max 99 }
route GET "/words/{id: Id<Word>}" access public uses db.read { return json(db.one(Word where .id == id)?.value) }
"""
MISMARKET = """
settings { market_db: SecretKey }
database market mysql settings.market_db
enum Stage { Pending as "pending", Paid as "paid", Sent as "sent" }
table Customer existing "customers" in market { id: Int name: Int as "full_name" nick: Text plan: Text since: Time? as "created at" label: Text as "secret" unique }
table Bill existing "bills" in market { id: Int stage: Stage as "state" total: Decimal<3> }
table Entry existing "log" in market { at: Time text: Text as "line" }
table Nowhere existing "nowhere" in market { id: none n: Int }
route GET "/" access public uses db.read { return json(db.count(Customer) + db.count(Bill) + db.count(Entry) + db.count(Nowhere)) }
route POST "/" access public uses db.write { return json(db.insert(Customer { name: 1, nick: "a", plan: "b", label: "c" }) != none) }
"""
# Those with people in them, who have their accounts in the database of the program itself.
TEAMS_SQL = """
create table projects (project_no bigint not null auto_increment primary key, owner_id bigint not null, title varchar(99) not null, is_open boolean not null default false, share_code varchar(100) unique, key (owner_id));
create table members (project_id bigint not null, person_id bigint not null, role enum('reader', 'writer') not null default 'reader', primary key (project_id, person_id), key (person_id));
create table tasks (id bigint not null auto_increment primary key, project_id bigint not null, text varchar(200) not null, done boolean not null default false, key (project_id));
insert into projects values (1, 1, 'of ann', false, null), (2, 2, 'of bob', false, null), (3, 3, 'open', 2, null), (4, 3, 'of cat', false, 'short'), (5, 3, 'shared', false, 'fifteen or more letters');
insert into members values (2, 1, 'reader'), (1, 2, 'writer'), (3, 1, 'writer');
insert into tasks (project_id, text) values (1, 'a1'), (1, 'a2'), (2, 'b1'), (3, 'c1');
"""
TEAMS = """
settings { teams_db: SecretKey }
database teams mysql settings.teams_db
table User { email: Email unique password: Password name: Text max 80 = "" is_staff: Bool = false }
enum Role { Reader as "reader", Writer as "writer" }
table Project existing "projects" in teams owned by owner {
  id: Int as "project_no"
  owner: Id<User> as "owner_id"
  title: Text max 99
  open: Bool = false as "is_open"
  code: Text? max 100 unique as "share_code"
  read .title, .open by everyone where .open == true
  read .title, .open by Member.person
  change .title by Member.person where .role == Role.Writer
  read .title, .open by .code
  read .title, .open, delete by User where .is_staff
}
table Member existing "members" in teams owned by project {
  id: none project: Id<Project> as "project_id" person: Id<User> as "person_id" role: Role = Role.Reader
  unique .project, .person
}
table Task existing "tasks" in teams owned by project {
  id: Int project: Id<Project> as "project_id" text: Text max 200 done: Bool = false
  read by .project to read .title
  add, change .text, .done by .project to change .title
}
// A table of this program can point to one of the other's.
table Pin owned by person { person: Id<User> cascade project: Id<Project> unique .person, .project }
type Shown { id: Id<Project> title: Text }
type Todo { id: Id<Task> text: Text of: Text? }
route POST "/join" access public form { email: Email, password: Secret, staff: Bool } uses db.write, auth {
  let hash = password.hash(form.password)
  let u = db.insert(User { email: form.email, password: hash, is_staff: form.staff })?
  return json(auth.login(form.email, form.password))
}
route GET "/projects" access public(visitor) query { code: Text? max 100 } uses db.read {
  if let c = query.code { return json(db.all(Project for visitor with c into Shown { id: .id, title: .title } order .id limit 50)) }
  return json(db.all(Project for visitor into Shown { id: .id, title: .title } order .id limit 50))
}
route POST "/projects" access signed_in(user) form { title: Text max 99 } uses db.write, random {
  return json(db.insert(Project { owner: user.id, title: form.title, code: random.token() })?.code)
}
route POST "/projects/{id: Id<Project>}" access signed_in(user) form { title: Text max 99 } uses db.write { return json(db.update(Project for user where .id == id set .title = form.title)) }
route POST "/projects/{id: Id<Project>}/delete" access signed_in(user) uses db.write { return json(db.delete(Project for user where .id == id)) }
route GET "/tasks" access signed_in(user) uses db.read { return json(db.all(Task for user into Todo { id: .id, text: .text, of: .project.title } order .id limit 50)) }
route POST "/tasks" access signed_in(user) form { project: Id<Project>, text: Text max 200 } uses db.write { return json(db.insert(Task for user { project: form.project, text: form.text }).id) }
route POST "/tasks/{id: Id<Task>}" access signed_in(user) form { done: Bool } uses db.write { return json(db.update(Task for user where .id == id set .done = form.done)) }
route POST "/pins" access signed_in(user) form { project: Id<Project> } uses db.read, db.write {
  let p = db.one(Project for user into Shown { id: .id, title: .title } where .id == form.project)?
  let pin = db.insert(Pin { person: user.id, project: p.id })?
  return json(p.title)
}
"""
# Accounts that another program made, as Rails, Phoenix and Supabase keep them.
MEMBERS_SQL = """
create extension pgcrypto; create schema auth;
create table auth.members (id uuid primary key default gen_random_uuid(), mail varchar(255), password_hash varchar(255), "full name" text not null, is_admin boolean not null default false, created_at timestamptz not null default now());
create unique index on auth.members (mail);
insert into auth.members (mail, password_hash, "full name", is_admin) values ('ann@example.com', crypt('ann pass word', gen_salt('bf', 6)), 'Ann', true),
  ('bob@example.com', crypt('bob pass word', gen_salt('bf', 4)), 'Bob', false), ('cat@example.com', null, 'Cat', false), (null, crypt('x', gen_salt('bf', 4)), 'None', false), ('dan@example.com', '!never', 'Dan', false);
"""
# The way Django has them, and with an index that it does not make by itself.
DJANGO_SQL = """
create table auth_user (id serial primary key, password varchar(128) not null, last_login timestamptz, is_superuser boolean not null, username varchar(150) not null unique,
  first_name varchar(150) not null, last_name varchar(150) not null, email varchar(254) not null, is_staff boolean not null, is_active boolean not null, date_joined timestamptz not null);
create unique index on auth_user (email);
"""
ACCOUNTS = """
table User existing {table}
table Note owned by owner {{ owner: Id<User> text: Text max 99 }}
type Me {{ id: Id<User> name: Text admin: Bool }}
route POST "/login" access public form {{ email: Email, password: Secret }} uses auth {{ return json(auth.login(form.email, form.password)) }}
route GET "/me" access signed_in(user) {{ return json(Me {{ id: user.id, name: user.name, admin: user.admin }}) }}
route POST "/join" access public form {{ email: Email, name: Text max 80, password: Secret }} uses db.write, auth {{
  let hash = password.hash(form.password)
  if let u = db.insert(User {{ email: form.email, name: form.name, password: hash }}) {{ return json(auth.login(form.email, form.password)) }}
  return json(false)
}}
route POST "/password" access signed_in(user) form {{ password: Secret }} uses db.write, auth {{
  let hash = password.hash(form.password)
  return json(db.update(User where .id == user.id set .password = hash))
}}
route POST "/notes" access signed_in(user) form {{ text: Text max 99 }} uses db.write {{ return json(db.insert(Note {{ owner: user.id, text: form.text }}).id) }}
route GET "/notes" access signed_in(user) uses db.read {{ return json([n.text for n in db.all(Note for user order .id limit 9)]) }}
route POST "/forgot" access public form {{ email: Email }} uses db.read, auth, mail {{
  if let u = db.one(User any_owner where .email == form.email) {{ mail.send(form.email, "New password", <p>code:{{auth.token(u.id, "new password", 60)}}.</p>) }}
  return json("sent")
}}
route POST "/new" access public form {{ token: Text max 99, password: Secret }} uses db.write, auth {{
  let u = auth.redeem(form.token, "new password")?
  let hash = password.hash(form.password)
  return json(db.update(User where .id == u.id set .password = hash))
}}
"""
MEMBERS = '"auth.members" {{ id: Uuid email: Email? as "mail" unique password: {} as "password_hash" name: Text max 80 as "full name" admin: Bool = false as "is_admin" }}'
DJANGO = '''"auth_user" { id: Int email: Email unique password: Password pbkdf2 name: Text max 150 as "username" unique first: Text max 150 = "" as "first_name" last: Text max 150 = "" as "last_name"
  super: Bool = false as "is_superuser" admin: Bool = false as "is_staff" active: Bool = true as "is_active" joined: Time = now as "date_joined" }'''
DAYS_SQL = """
set sql_mode = '';
create table posts (ID int unsigned not null auto_increment primary key, title varchar(99) not null, made datetime not null, published datetime not null default '0000-00-00 00:00:00', due date, key (due), key (published));
insert into posts (title, made, published, due) values ('a', '2026-01-01 00:00:00', '0000-00-00 00:00:00', '0000-00-00'), ('b', '2026-01-01 00:00:00', '2026-02-01 00:00:00', null),
  ('c', '2026-01-01 00:00:00', '0000-00-00 00:00:00', '2026-03-01'), ('d', '2026-01-01 00:00:00', '2026-02-02 00:00:00', '2026-04-01');
"""
DAYS = """
settings { site_db: SecretKey }
database site mysql settings.site_db
table Post existing "posts" in site { id: Int as "ID" title: Text max 99 made: Time out: Time? as "published" due: Date? index .due index .out }
type Day { day: Date?, n: Int }
type Line { title: Text, due: Date }
type Sums { days: [Day], first: Date?, last: Date?, lines: [Line] }
type Found { empty: [Text], some: [Text], not_some: [Text], before: [Text], after: [Text], not_before: [Text], same: [Text], other: [Text], among: [Text], out: [Text] }
fn titles(posts: [Post]) -> [Text] { return [p.title for p in posts] }
route GET "/posts" access public uses db.read {
  return json([[p.title, if let o = p.out { "{o.date()}" } else { "-" }, if let d = p.due { "{d}" } else { "-" }] for p in db.all(Post order .id limit 100)])
}
route GET "/made" access public uses db.read { return json([p.made for p in db.all(Post order .id limit 100)]) }
route GET "/due" access public query { day: Date? } uses db.read, clock {
  let day = query.day ?? date("2026-04-01")
  return json(Found {
    empty: titles(db.all(Post where .due == none order .id limit 100)), some: titles(db.all(Post where .due != none order .id limit 100)), not_some: titles(db.all(Post where not (.due != none) order .id limit 100)),
    before: titles(db.all(Post where .due < day order .id limit 100)), after: titles(db.all(Post where day <= .due order .id limit 100)), not_before: titles(db.all(Post where not (.due < day) order .id limit 100)),
    same: titles(db.all(Post where .due == query.day order .id limit 100)), other: titles(db.all(Post where .due != query.day order .id limit 100)), among: titles(db.all(Post where .due in [day] order .id limit 100)),
    out: titles(db.all(Post where .out < time.now() order .id limit 100))
  })
}
route GET "/sums" access public uses db.read {
  return json(Sums {
    days: db.group(Post into Day { day: .due, n: count() } order .day limit 9), first: db.min(Post .due), last: db.max(Post .due),
    lines: db.all(Post into Line { title: .title, due: .due ?? date("2000-01-01") } order .id limit 9)
  })
}
"""
# Half of what someone orders is in our database, and half in the other.
DESK_SQL = """
create table orders (id int not null auto_increment primary key, code varchar(40) not null, state enum('new', 'paid') not null default 'new', note varchar(40), key (note), key (code));
create view slow as select code from orders where sleep(3) = 0;
insert into orders (code, note) values ('a', 'x'), ('b', null), ('c', 'w'), ('d', null);
"""
PAID_SQL = """
create table customer (id int primary key, name varchar(40) not null); insert into customer values (1, 'Ann');
create table paid (id serial primary key, customer int not null references customer deferrable initially deferred, code varchar(40) not null); create index on paid (customer);
"""
DESK = """
settings { desk_db: SecretKey }
database desk mysql settings.desk_db
enum State { New as "new" then Paid, Paid as "paid" }
table Order existing "orders" in desk { code: Text max 40 state: State = State.New note: Text? max 40 index .note index .code }
table Slow existing "slow" in desk { id: none code: Text max 40 }
table Customer existing "customer" { id: Int name: Text max 40 }
table Paid existing "paid" { id: Int customer: Id<Customer> code: Text max 40 }
table Course { places: Int }
table Seat { course: Id<Course> }
type PerState { state: State note: Text? n: Int }
route POST "/buy" access public form { customer: Id<Customer>, code: Text max 40 } uses db.write {
  db.insert(Paid { customer: form.customer, code: form.code })
  db.insert(Order { code: form.code })
  return json(true)
}
job buy_later(customer: Id<Customer>, code: Text, again: Bool) uses db.write {
  db.insert(Paid { customer: customer, code: code })
  db.insert(Order { code: code })
  if again { return try_later("not yet") }
}
route POST "/buy/later" access public form { customer: Id<Customer>, code: Text max 40, again: Bool } uses jobs {
  jobs.start(buy_later(form.customer, form.code, form.again))
  return json(true)
}
route POST "/pay" access public form { id: Id<Order> } uses db.read, db.write {
  let o = db.one(Order where .id == form.id lock)?
  return json(db.update(Order where .id == o.id set .state = State.Paid))
}
route GET "/slow" access public query { q: Text max 9 } uses db.read { return json(db.count(Slow where .code contains query.q)) }
route GET "/orders" access public uses db.read {
  return json([[o.code for o in db.all(Order order .note, .id limit 100)], [o.code for o in db.all(Order order .note desc, .id limit 100)], [p.note ?? "-" for p in db.group(Order into PerState { state: .state, note: .note, n: count() } order .note limit 9)]])
}
route GET "/some" access public query { codes: [Text max 9] max 64, notes: [Text max 9] max 64 } uses db.read { return json(db.count(Order where .code in query.codes or .note in query.notes)) }
route POST "/course" access public uses db.write { return json(db.insert(Course { places: 5 }).id) }
route POST "/seat" access public form { course: Id<Course> } uses db.read, db.write {
  let c = db.one(Course where .id == form.course lock)?
  if db.count(Seat where .course == c.id) >= c.places { return bad_request("Full.") }
  db.insert(Seat { course: c.id })
  return json(true)
}
"""
MISDESK_SQL = """
create table orders (id int not null auto_increment primary key, state enum('new', 'paid') not null default 'new', kinds set('a', 'b') not null);
create table docs (slug varchar(40) character set utf8mb4 collate utf8mb4_bin not null primary key);
create table pages (id int not null auto_increment primary key, doc varchar(40) character set utf8mb4 collate utf8mb4_general_ci not null, key (doc));
"""
MISDESK = """
settings { desk_db: SecretKey }
database desk mysql settings.desk_db
table Order existing "orders" in desk { id: Int state: Text max 9 kinds: Text max 40 }
table Again existing "misdesk.orders" in desk { id: Int state: Text max 9 }
table Doc existing "docs" in desk { id: Text max 40 as "slug" }
table Page existing "pages" in desk { id: Int doc: Id<Doc> }
route POST "/" access public form { state: Text max 9 } uses db.write { return json(db.insert(Order { state: form.state, kinds: "a" }).id) }
route GET "/" access public uses db.read { return json([db.count(Again), db.count(Doc), db.count(Page)]) }
"""
PROGRAMS = {
    "shop": SHOP, "days": DAYS, "desk": DESK, "misdesk": MISDESK,
    "members": ACCOUNTS.format(table=MEMBERS.format("Password bcrypt")),
    "plain": ACCOUNTS.format(table=MEMBERS.format("Password")),
    "django": ACCOUNTS.format(table=DJANGO),
    "market": MARKET, "teams": TEAMS, "words": WORDS, "mismarket": MISMARKET,
    "wrong": WRONG,
    "one": PAPERS + ROUTES,
    "two": NEXT,
    # What someone writes who does not know about names in the database.
    "column": 'table Paper { heading: Text max 99 }\nroute GET "/" access public uses db.read { return json(db.count(Paper)) }',
    "table": 'table Document { title: Text max 99 pages: Int }\nroute GET "/" access public uses db.read { return json(db.count(Document)) }',
    # With a new name and one more column, or with only one column.
    "more": PAPERS.replace("table Paper {", "table Document {\n  added: Int = 7") + 'route GET "/" access public uses db.read { return json(db.count(Document)) }',
    "less": PAPERS.replace("table Old ", "table Older ").replace("(Old ", "(Older ") + ROUTES,

    # A second name for one of its own tables would get around the first one.
    "again": PAPERS.replace("table Old { n: Int }", 'table Older existing "public.old" { id: Int n: Int }\ndrop table Old').replace("(Old ", "(Older ") + ROUTES,
    "peek": 'table User { email: Email unique password: Password }\nroute GET "/me" access signed_in(user) { return json("me") }',
    "peeks": 'table User { email: Email unique password: Password }\ntable Shown existing "public.user" { id: Int email: Text password: Text }\nroute GET "/me" access signed_in(user) { return json("me") }\nroute GET "/" access public uses db.read { return json(db.all(Shown order .id limit 9)) }',
    "sessions": 'table User { email: Email unique password: Password }\ntable Shown existing "public.op_session" { id: none user: Int as "user_id" }\nroute GET "/me" access signed_in(user) { return json("me") }\nroute GET "/" access public uses db.read { return json(db.count(Shown)) }',
    # Its links take `A` and `a` for the same, and the ids do not.
    "links": 'table Doc existing "docs" { id: Text max 40 as "slug" }\ntable Page existing "pages" { id: Int doc: Id<Doc> sheet: Id<Doc> }\nroute GET "/" access public uses db.read { return json(db.count(Doc) + db.count(Page)) }',
}
def build(names):
    """Each as `oplang test` makes it, one after the other in the same folder, which takes a second or two."""
    target = os.environ.get("CARGO_TARGET_DIR", "/t/live") + "-databases"
    def make(name):
        r = subprocess.run(["oplang", "test", f"{HOME}/{name}"], env={**os.environ, "CARGO_TARGET_DIR": target}, capture_output=True, text=True)
        if r.returncode: sys.exit(f"FAIL the program {name} does not build:\n{r.stdout}{r.stderr}")
        return f"{target}/debug/app"
    for name in names:
        os.makedirs(f"{HOME}/{name}", exist_ok=True)
        with open(f"{HOME}/{name}/main.opl", "w") as f: f.write(PROGRAMS[name])
        shutil.copy(make(name), f"{HOME}/{name}.app")
    first = next(iter(names))
    check("another program in the same build folder is not taken for this one", filecmp.cmp(make(first), app(first), False))
def app(name): return f"{HOME}/{name}.app"

numbers = itertools.count(1)
def database(*first):
    """A new one, with this in it."""
    db = f"databases{next(numbers)}"
    psql("postgres", f"create database {db}")
    for sql in first: does(db, sql)
    return db
def does(db, sql):
    r = subprocess.run(["psql", "-v", "ON_ERROR_STOP=1", "-d", db, "-qtAX", "-c", sql], capture_output=True, text=True)
    if r.returncode: raise RuntimeError(f"{sql}\n{r.stderr}")
    return r.stdout.strip()
def refuses(db, sql):
    """What the database says about something that it does not take."""
    r = subprocess.run(["psql", "-v", "ON_ERROR_STOP=1", "-d", db, "-qtAX", "-c", sql], capture_output=True, text=True)
    return r.stderr if r.returncode else ""
def migrating(name, db, *how, **env):
    return subprocess.Popen([app(name), "migrate", *how], env={**os.environ, "DATABASE_URL": f"postgres://postgres:test@{PG}/{db}", **env}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
def migrate(name, db, *how, **env):
    """What it says, and nothing if all is well."""
    p = migrating(name, db, *how, **env)
    said = p.communicate(timeout=60)[0]
    return said.replace("The database is up to date.\n", "") if p.returncode == 0 else f"exit {p.returncode}: {said}"
def saves(s, **form): return s.ask("POST", "/papers", form)[0]
def papers(s):
    status, text, _ = s.ask("GET", "/papers")
    return json.loads(text) if status == 200 else [[status, s.said()[-900:]]]
def columns(db, table): return does(db, f"select string_agg(attname || case when attnotnull then '' else '?' end, ' ' order by attnum) from pg_attribute where attrelid = '{table}'::regclass and attnum > 0 and not attisdropped")

def names():
    """An update, step by step as `deploy` does it: the old version keeps the visitors for a while."""
    db = database()
    check("an empty database gets its tables", migrate("one", db) == "")
    old = Server(app("one"), db=db)
    check("the old version saves", [saves(old, title="a"), saves(old, title="b", note="mine"), old.ask("POST", "/old")[0]] == [200] * 3, old.said())
    said = migrate("two", db, "add")
    check("the first step only adds", re.findall(r"\[note\] (.*)", said) == ["paper.note was empty in 1 row. There it has its default now."] and columns(db, "paper") == "id title state note? pages? left tags mail? copies lines added" and psql(db, "select count(*) from old") == "1", (said, columns(db, "paper")))
    check("the old version goes on after it", [saves(old, title="c"), saves(old, title="d", note="too")] == [200] * 2, old.said())
    old.stop(); old = Server(app("one"), db=db)
    # What was empty has the new default already, and so has what this version leaves empty now.
    check("and starts again", papers(old) == [["a", "Open", "nothing", "1"], ["b", "Open", "mine", "1"], ["c", "Open", "nothing", "1"], ["d", "Open", "too", "1"]], (papers(old), old.said()))
    new = Server(app("two"), db=db)
    check("the new one reads what both saved", papers(new) == [["a", "Open", "nothing", "1", "7"], ["b", "Open", "mine", "1", "7"], ["c", "Open", "nothing", "1", "7"], ["d", "Open", "too", "1", "7"]], (papers(new), new.said()))
    check("and both go on saving", [saves(new, title="e"), saves(old, title="late")] == [200, 200] and papers(new)[-1] == ["late", "Open", "nothing", "1", "7"], (papers(new), old.said(), new.said()))
    does(db, "delete from paper where title = 'late'"); old.stop(); said = migrate("two", db)
    check("the second step takes out what goes", re.findall(r"\[note\] (.*)", said) == ["The table old is gone, as the program says.", "paper.left is gone, as the program says."], said)
    check("and nothing else", columns(db, "paper") == "id title state note pages? tags mail? copies lines added" and psql(db, "select count(*) from kept") == "1", columns(db, "paper"))
    check("nothing is empty that never is", papers(new)[2] == ["c", "Open", "nothing", "1", "7"] and saves(new, title="f") == 200, papers(new))
    new.stop(); new = Server(app("two"), db=db)
    check("and it starts again", len(papers(new)) == 6 and migrate("two", db) == "", new.said())
    new.stop()
    said = migrate("one", db)
    old = Server(app("one"), db=db)
    only = lambda said, *more: said.count("[note]") == 1 + len(more) and all(m in said for m in ("does not use paper.added.", *more))
    check("the old version can come back", only(said, "paper.pages was empty in 2 rows. There it has its default now.") and papers(old)[4] == ["e", "Done", "nothing", "1"] and saves(old, title="g") == 200 and psql(db, "select left_, n from (select \"left\" as left_, count(*) n from paper group by 1) x") == "x|7", (said, papers(old), old.said()))
    old.stop()
    # An update that is given up after its first step leaves nothing of it in the way.
    own = lambda: psql(db, "select count(*) from pg_proc where proname like 'op_fill%'") + "/" + psql(db, "select count(*) from pg_attribute where attrelid = 'paper'::regclass and attname = 'note' and atthasdef")
    db = database(); migrate("one", db); does(db, "insert into paper (title, note) values ('a', null), ('b', 'mine'), ('c', null)")
    notes = lambda: psql(db, "select string_agg(title || ':' || coalesce(note, '-'), ' ' order by id) from paper")
    migrate("two", db, "add"); during = own()
    old = Server(app("one"), db=db); saved = [saves(old, title="d"), saves(old, title="e", note="too")]; old.stop()
    does(db, "update paper set note = 'new' where title = 'c'")
    while_there = notes(); said = migrate("one", db); does(db, "insert into paper (title) values ('x')")
    check("an update that was given up", only(said) and (during, own()) == ("1/0", "0/0"), (during, said, own()))
    check("what it filled in is empty again", saved == [200, 200] and (while_there, notes()) == ("a:nothing b:mine c:new d:nothing e:too", "a:- b:mine c:new d:- e:too x:-") and psql(db, "select to_regclass('op_filled') is null") == "t", (while_there, notes()))

def forgotten():
    db = database()
    migrate("one", db); does(db, "insert into paper (title) values ('a')")
    before = columns(db, "paper")
    said = migrate("column", db)
    check("a column with a new name is noticed", "paper.heading is new, and the program no longer uses paper.title" in said and '`heading: Text as "title"`' in said and "`drop .title`" in said, said)
    said = migrate("table", db)
    check("and so is a table", "the table document is new, and paper, which the program does not use, has all of its columns" in said and '`table ... as "paper"`' in said, said)
    check("and nothing was changed", columns(db, "paper") == before and psql(db, "select to_regclass('document') is null") == "t", columns(db, "paper"))
    said = migrate("more", db)
    check("also one that got another column", "the table document is new, and paper, which the program does not use, has 9 of its columns" in said, said)
    # What someone wrote about them in the database says nothing about that.
    does(db, "comment on column paper.title is 'What it''s called'; comment on table paper is 'All papers'")
    said = [migrate("column", db), migrate("table", db)]
    check("with a comment too", "paper.heading is new, and the program no longer uses paper.title" in said[0] and "COMMENT ON TABLE \"paper\" IS 'All papers, not document'" in said[1], said)
    does(db, "comment on table paper is 'All papers, not document'")
    said = migrate("table", db)
    check("until someone says what it is", said.count("[note]") == 1 and "the program no longer has the table paper. What is in there stays. To remove it, with all that is in it, write `drop table ... as \"paper\"`" in said and columns(db, "document") == "id title pages", said)
    check("which is said once", migrate("table", db) == "" and psql(db, "select obj_description('paper'::regclass)") == "All papers, not document The OPlang program does not use this.", psql(db, "select obj_description('paper'::regclass)"))
    said = migrate("one", db)
    check("and is over when it is used again", "exit" not in said and psql(db, "select obj_description('paper'::regclass), col_description('paper'::regclass, 2)") == "All papers, not document|What it's called", (said, psql(db, "select obj_description('paper'::regclass), col_description('paper'::regclass, 2)")))
    # What nobody uses is named once, also a column that could be empty anyway.
    does(db, 'alter table paper add column "Old Notes" text, add column size int not null default 1')
    first, again = migrate("one", db), migrate("one", db)
    check("columns that nobody uses are named once", "the program does not use paper.Old Notes and paper.size. What is in there stays. To remove it, write `drop .old as \"Old Notes\"` in the table." in first and again == "", (first, again))
    does(db, "insert into old (n) values (1)")
    said = migrate("less", db)
    check("a table with only one column", "the table older is new, and old, which the program does not use, has all of its columns" in said, said)
    # Without anything in it, there is nothing to lose.
    db = database(); migrate("one", db)
    check("an empty table says nothing", "exit" not in migrate("column", db), columns(db, "paper"))

def twice():
    """Two names for one table, where what the program says about the one would not hold for the other."""
    db = database(); migrate("one", db); does(db, "insert into old (n) values (1)")
    said = migrate("again", db)
    check("a table that goes and is used by another name", said.startswith("exit 1") and "old and public.old are two names for the same table" in said and psql(db, "select count(*) from old") == "1", said)
    db = database(); migrate("peek", db)
    said = [migrate("peeks", db), migrate("sessions", db)]; s = Server(app("peeks"), db=db); s.p.kill()
    check("its own accounts by another name", all(x.startswith("exit 1") for x in said) and "public.user and user are two names" in said[0] and "op_session and public.op_session are two names" in said[1] and "are two names" in s.said() and "Listening" not in s.said(), (said, s.said()))
    # The names of two schemas only look the same.
    does(db, "create schema other; create table other.user (id int primary key, email text not null, password text not null); alter database " + db + " set search_path = other, public; create table other.op_session (user_id int not null)")
    check("another table with the same name is fine", "are two names" not in migrate("peeks", db), migrate("peeks", db))
    links = "create extension citext; create table docs (slug text primary key); create table pages (id int primary key, doc citext not null, sheet text not null); create index on pages (doc); create index on pages (sheet);"
    said = migrate("links", database(links))
    check("a link that takes two ids for the same", said.startswith("exit 1") and "pages.doc takes different texts for the same, like `A` and `a` (citext), and docs.slug does not" in said and "pages.sheet" not in said, said)
    links = "create collation loose (provider = icu, locale = 'und-u-ks-level2', deterministic = false); create table docs (slug text primary key); create table pages (id int primary key, doc text not null, sheet text collate loose not null); create index on pages (doc); create index on pages (sheet);"
    said = migrate("links", database(links))
    check("or because of its collation", "pages.sheet takes different texts for the same, like `A` and `a` (the collation loose), and docs.slug does not" in said and "pages.doc" not in said, said)

FILL = "insert into paper (title, note) select 'paper ' || n, repeat('x', 90) from generate_series(1, 150000) n"
def large():
    """An index on a large table, while others are in the middle of saving something."""
    db = database(); migrate("one", db); does(db, FILL)
    size = int(psql(db, "select pg_table_size('paper')"))
    busy = Holding(db, "insert into paper (title) values ('slow')")
    p = migrating("two", db, "add")
    check("the index is made next to the others", until(lambda: psql(db, "select count(*) from pg_stat_activity where datname = current_database() and query like 'CREATE%INDEX CONCURRENTLY%' and wait_event_type = 'Lock'") == "1", 30), (size, psql(db, "select query, wait_event_type from pg_stat_activity where datname = current_database()")))
    does(db, "set lock_timeout = '2s'; insert into paper (title) values ('meanwhile')")
    check("others save something meanwhile", psql(db, "select count(*) from paper where title = 'meanwhile'") == "1" and p.poll() is None)
    # Something ends it before it is done.
    os.killpg(p.pid, signal.SIGKILL); p.wait()
    psql(db, "select pg_terminate_backend(pid) from pg_stat_activity where datname = current_database() and query like 'CREATE%INDEX CONCURRENTLY%'")
    left = lambda: psql(db, "select count(*) filter (where not indisvalid), count(*) filter (where indisvalid) from pg_index x join pg_class i on i.oid = x.indexrelid where indrelid = 'paper'::regclass and i.relname ~ '^op_(uq|ix)'")
    check("an index that was not finished", until(lambda: left() == "1|0"), left())
    busy.done()
    said = migrate("two", db, "add")
    check("the next one makes it again", "exit" not in said and said.count("is a large table") == 2 and left() == "0|2", (said, left()))
    # One that cannot be, because two rows have the same.
    db = database(); migrate("one", db); does(db, FILL); does(db, "insert into paper (title) values ('paper 7')")
    said = migrate("two", db, "add")
    check("an index that cannot be made leaves nothing behind", "could not create unique index" in said and left() == "0|0" and columns(db, "paper").endswith("lines"), (said, left(), columns(db, "paper")))

def rules():
    """Another program that uses the same database cannot save what this one could not read."""
    db = database(); migrate("one", db)
    def tries(column, value): return "violates check constraint" in refuses(db, f"insert into paper (title, {column}) values ('x', {value})")
    wrong = {"title": ["'x'), (repeat('y', 100)"], "state": ["'open'", "''"], "tags": ["'{a}'", "'{abcdef}'", "'{aa,bb,cc,dd}'", "'{aa,NULL}'", "'{{aa,bb},{cc,dd}}'"],
             "mail": ["'ann'", "'Ann@example.com'", "'ann@example.com '", "'a@' || repeat('b', 260) || '.com'"], "copies": ["'{ann}'", "'{ann@example.com,Bob@example.com}'"],
             "lines": ["""'[{"sku": "abcde", "price": 1}]'""", """'[{"sku": "a", "price": 101}]'""", """'[{"sku": "a"}]'""", """'{"sku": "a"}'""", """'[1]'"""]}
    taken = [(c, v) for c, all in wrong.items() if c != "title" for v in all if not tries(c, v)]
    check("the database refuses what no program may save", not taken, taken)
    check("also a text that is too long", "violates check constraint" in refuses(db, "insert into paper (title) values (repeat('y', 100))"))
    right = {"state": "'Done'", "tags": "'{aa,bbbbb}'", "mail": "'ann@example.com'", "copies": "'{ann@example.com,b@xn--bcher-kva.example}'", "lines": """'[{"sku": "abcd", "price": 100.00}, {"sku": "", "price": 0}]'"""}
    refused = [(c, r) for c, v in right.items() if (r := refuses(db, f"insert into paper (title, {c}) values ('x', {v})"))]
    check("and takes what they may", not refused, refused)

# Everything that someone could have changed about the tables of another program.
LOOKS = """select string_agg(x, E'\\n' order by x) from (select array['customers', 'billing.invoices', 'settings', 'log']::regclass[]) as t(tables), lateral (
  select format('%s %s %s %s %s', attrelid::regclass, attname, format_type(atttypid, atttypmod), attnotnull, col_description(attrelid, attnum)) from pg_attribute where attrelid = any(tables) and attnum > 0
  union all select pg_get_constraintdef(oid) || conname from pg_constraint where conrelid = any(tables) or confrelid = any(tables)
  union all select pg_get_indexdef(indexrelid) from pg_index where indrelid = any(tables)
  union all select tgname::text from pg_trigger where tgrelid = any(tables)) as all_of_it(x)"""
def theirs():
    """Tables that another program takes care of, with all kinds of types and names."""
    db = database(SHOP_SQL); before = does(db, LOOKS)
    said = migrate("shop", db)
    check("tables of another program stay as they are", does(db, LOOKS) == before and columns(db, "remark") == "id customer text mail?", (said, before, does(db, LOOKS)))
    check("it only says which index they miss", said.count("\n") == 1 and "billing.invoices has no index on total" in said and "CREATE INDEX CONCURRENTLY ON \"billing\".\"invoices\" (\"total\")" in said, said)
    s = Server(app("shop"), db=db)
    def get(path): status, text, _ = s.ask("GET", path); return json.loads(text) if status == 200 else status
    def post(path, **form): status, text, _ = s.ask("POST", path, form); return json.loads(text) if status == 200 else status
    ann = {"id": 1, "mail": "Ann@Example.com", "name": "Ann", "since": 1769860800, "plan": "gold", "labels": ["a", "b"]}
    check("all kinds of columns", get("/customers") == [ann, {"id": 2, "mail": "bob@example.com", "name": "Bob", "since": 1769904000, "plan": None, "labels": []}], (get("/customers"), s.said()))
    check("found the way that database compares", [get("/customers/by?mail=" + m) for m in ("ann@example.com", "ANN@EXAMPLE.COM", "x@example.com")] == ["Ann", "Ann", 404], s.said())
    bills = get("/invoices")
    check("a query over several of them", [{k: v for k, v in b.items() if k != "id"} for b in bills] == [
        {"name": "Ann", "stage": "it's off", "total": "1.00", "due": None, "vip": None}, {"name": "Ann", "stage": "paid", "total": "10.50", "due": "2026-03-01", "vip": {"vip": True}},
        {"name": "Bob", "stage": "pending", "total": "99.99", "due": None, "vip": None}], (bills, s.said()))
    off = "/invoices?stage=it%27s%20off"
    check("their names for what an enum can be", get("/invoices/paid") == ["10.50"] and get("/invoices?stage=Off") == 400 and [b["total"] for b in get(off)] == ["1.00"], (get(off), s.said()))
    check("adding up", get("/invoices/totals") == [{"stage": "it's off", "n": 1, "total": "1.00"}, {"stage": "paid", "n": 1, "total": "10.50"}, {"stage": "pending", "n": 1, "total": "99.99"}], (get("/invoices/totals"), s.said()))
    new = post("/invoices", customer=2, total="12.30", vip="on")
    check("a new row", re.fullmatch(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", str(new)) and get(f"/invoices/{new}") == "12.30" and psql(db, "select state, data from billing.invoices where total = 12.30") == 'pending|{"vip": true}', (new, s.said()))
    check("ids that are none", [get(f"/invoices/{i}") for i in ("1", "x", "0" * 36, "00000000-0000-0000-0000-000000000000")] == [404] * 4, s.said())
    check("changing one", [post(f"/invoices/{new}", stage="it's off", note="ok"), psql(db, "select state, note from billing.invoices where total = 12.30")] == [1, "it's off|ok"], s.said())
    # What does not fit there is refused, and never cut off.
    check("a text that is too long there", post(f"/invoices/{new}", stage="it's off", note="x" * 11) == 400 and psql(db, "select note from billing.invoices where total = 12.30") == "ok", s.said())
    # The type of that column is one of its own there, which only a value on its own takes over.
    state = lambda: psql(db, "select state, note, was, word from billing.invoices where total = 12.30")
    check("what may not follow there", [post(f"/invoices/{new}", stage="pending", note="back"), state(), post(f"/invoices/{'00000000' + '-0000' * 4 + '0' * 8}/pay")] == [409, "it's off|ok||w", 0], (state(), s.said()))
    check("what may, only once, and a note of what it was", sorted(at_once(8, lambda: post(f"/invoices/{new}/pay"))) == [1] + [409] * 7 and state() == "paid|ok|it's off|w", (state(), s.said()))
    check("no way back from the end", post(f"/invoices/{new}/undo") == 409 and state() == "paid|ok|it's off|w", (state(), s.said()))
    check("and taking it out", [post(f"/invoices/{new}/delete"), post(f"/invoices/{new}/delete")] == [1, 0], s.said())
    check("ids that are texts", [get("/settings/theme"), get("/settings/no"), post("/settings", name="size", value="9"), post("/settings", name="size", value="8"), get("/settings/size")] == ["dark", 404, True, False, "9"], s.said())
    check("a view, and rows without an id", get("/busy") == [{"customer": 1, "n": 2}, {"customer": 2, "n": 1}] and post("/log", text="hello") == 1, (get("/busy"), s.said()))
    check("a new customer", [post("/customers", mail="Cat@Example.com", name="Cat"), post("/customers", mail="CAT@example.com", name="Other")] == [3, 404], s.said())
    check("a row of ours that points to one of theirs", [post("/remarks", customer=1, text="nice"), post("/remarks", customer=99, text="who")] == [1, 404] and get("/remarks") == [{"text": "nice", "name": "Ann", "mail": "ann@example.com"}], (get("/remarks"), s.said()))
    does(db, "delete from customers where id = 1")
    check("never keeps that from going", get("/remarks") == [{"text": "nice", "name": None, "mail": "ann@example.com"}], (get("/remarks"), s.said()))
    s.stop()
    # What is wrong with them is said all at once, with what to write.
    said = migrate("wrong", database(SHOP_SQL))
    for part in ["customers.full_name is character varying, so its type is `Text` and not `Int`", "customers has no column nick. It has id, email", "customers.plan can be empty, so its type is `Text?`",
                 "customers.created at is never empty, so its type is `Time`", "two rows of customers can have the same secret, so it is not `unique`", "billing.invoices.id is uuid, so write `id: Uuid`",
                 "billing.invoices.state can also be `it's off` there", "billing.invoices.state cannot be `sent` there", "billing.invoices.total is numeric(12,2), so its type is `Decimal<2>`", "log has no column id", "there is no table nowhere",
                 "the program adds rows to customers without email, which the database requires. Add it to the table in the program: `email: Text`"]:
        check(f"says what is wrong: {part[:60]}", part in said, said)

def market(which):
    """Tables that another program has in a database that is not Postgres."""
    name, db = f"databases{next(numbers)}", database()
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, MARKET_SQL)
    there = {"APP_MARKET_DB": f"mysql://root:test@{MYSQLS[which]}/{name}"}
    def my(q): return mysql(which, name, q)
    def looks(): return "\n".join(re.sub(r" AUTO_INCREMENT=\d+", "", my(f"show create table {t}")) for t in ("customers", "bills", "words", "log", "busy"))
    before = looks(); said = migrate("market", db, **there)
    check(f"{which}: its tables stay as they are", looks() == before and columns(db, "remark") == "id customer text mail?", (said, before, looks()))
    check(f"{which}: it says which index they miss", said.count("\n") == 1 and "bills has no index on total" in said and "CREATE INDEX" in said, said)
    s = Server(app("market"), db=db, **there)
    def got(answer): status, text, _ = answer; return json.loads(text) if status == 200 else status
    def get(path): return got(s.ask("GET", path))
    def post(path, js=None, **form): return got(s.ask("POST", path, js=js) if js else s.ask("POST", path, form))
    ann = {"id": 1, "mail": "Ann@Example.com", "name": "Ann é", "since": 1769860800, "plan": "gold", "labels": ["a", "b"], "active": True, "vip": True, "score": 0.1, "born": "1969-12-31", "wakes": "06:30", "points": 5, "before": 0}
    bob = {"id": 2, "mail": "bob@example.com", "name": "Bob 100%_", "since": 1769904000, "plan": None, "labels": [], "active": False, "vip": False, "score": None, "born": None, "wakes": None, "points": 1000, "before": 0}
    check(f"{which}: all kinds of columns", get("/customers") == [ann, bob], (get("/customers"), s.said()))
    # Neither `%` nor `_` nor a quote means anything in a text to look for.
    check(f"{which}: a part of a text", [get("/customers/like?q=" + q) for q in ("ANN", "0%25_", "%25", "_", "'", "%5C", "%22")] == [[1], [2], [2], [2], [], [], []], s.said())
    # Some of these are in letters that not every column can have.
    odd = [get("/customers" + q) for q in ("/like?q=%F0%9F%90%B1", "/words?q=%F0%9F%90%B1+ann", "/by?mail=%F0%9F%90%B1@example.com")]
    check(f"{which}: letters that a column cannot have", odd[0] in ([], 400) and odd[1] in ([[], [1]], 400) and odd[2] in (404, 400), (odd, s.said()))
    check(f"{which}: all words, or any", [get("/customers/words?q=" + q) for q in ("ann+example", "ann+bob", "x", "")] == [[[1], [1]], [[], [1, 2]], [[1, 2], []], [[1, 2], [1, 2]]], ([get("/customers/words?q=" + q) for q in ("ann+example", "ann+bob", "x", "")], s.said()))
    check(f"{which}: one of a list", [get("/customers/in" + q) for q in ("", "?ids=1", "?ids=1&ids=2&ids=9", "?ids=7&ids=7&ids=7")] == [[[], [2, 1]], [[1], [2]], [[1, 2], []], [[], [2, 1]]], ([get("/customers/in" + q) for q in ("", "?ids=1")], s.said()))
    check(f"{which}: what is empty", [get("/customers/plan" + q) for q in ("", "?plan=gold", "?plan=x")] == [[[2], [1]], [[1], [2]], [[], [1, 2]]], ([get("/customers/plan" + q) for q in ("", "?plan=gold", "?plan=x")], s.said()))
    check(f"{which}: a part of a long list", [get(f"/customers/page?from={a}&size={b}") for a, b in ((0, 9), (1, 1), (5, 5), (0, 0))] == [[2, 1], [1], [], []], s.said())
    check(f"{which}: found the way that database compares", [get("/customers/by?mail=" + m) for m in ("ann@example.com", "ANN@EXAMPLE.COM", "x@example.com")] == ["Ann é", "Ann é", 404], s.said())
    check(f"{which}: days", [get("/customers/old?day=" + d) for d in ("2026-01-30", "2026-01-31", "1969-12-31")] == [0, 1, 0], s.said())
    bills = get("/bills")
    check(f"{which}: a query over several of them", [{k: v for k, v in b.items() if k != "id"} for b in bills] == [
        {"name": "Ann é", "stage": "it's off", "total": "1.00", "due": None, "more": None, "sent": None, "day": None},
        {"name": "Ann é", "stage": "paid", "total": "10.50", "due": "2026-03-01", "more": {"vip": True, "tags": ["x"]}, "sent": 1772495999, "day": "2026-03-02"},
        {"name": "Bob 100%_", "stage": "pending", "total": "99.99", "due": None, "more": None, "sent": None, "day": None}], (bills, s.said()))
    check(f"{which}: adding up", get("/bills/totals") == [{"stage": "it's off", "n": 1, "total": "1.00", "mean": 1, "last": None}, {"stage": "paid", "n": 1, "total": "10.50", "mean": 10.5, "last": "2026-03-01"}, {"stage": "pending", "n": 1, "total": "99.99", "mean": 99.99, "last": None}], (get("/bills/totals"), s.said()))
    check(f"{which}: totals", get("/bills/sums") == {"all": "222.98", "less": "0.00", "mean": (10.5 + 1 + 99.99) / 3, "most": "99.99", "points": 1005, "n": 2}, (get("/bills/sums"), s.said()))
    cat = post("/customers", mail="Cat@Example.com", name="Cat 'n' \\ \U0001f431"[:9], plan="", score="0.25", born="2000-02-29", wakes="23:59:59", labels=["é\"", "\\"], vip="on")
    check(f"{which}: a new row", isinstance(cat, dict) and {k: v for k, v in cat.items() if k != "since"} == {"id": 3, "mail": "cat@example.com", "name": "Cat 'n' \\", "plan": None, "labels": ["é\"", "\\"], "active": True, "vip": True, "score": 0.25, "born": "2000-02-29", "wakes": "23:59:59", "points": 0, "before": 0}
          and abs(cat["since"] - time.time()) < 60, (cat, s.said()))
    check(f"{which}: which is taken", post("/customers", mail="CAT@example.com", name="Other") == 404 and my("select count(*) from customers") == "3", s.said())
    new = post("/bills", {"customer": 3, "total": 12.3, "more": {"vip": False, "tags": ["é'\"\\", "\u2028"]}})
    check(f"{which}: an id that nobody can guess", re.fullmatch(r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", str(new)) and get(f"/bills/{new}") == "12.30" and [b["more"] for b in get("/bills") if b["id"] == new] == [] and json.loads(my(f"select data from bills where id = '{new}'")) == {"vip": False, "tags": ["é'\"\\", "\u2028"]}, (new, s.said()))
    check(f"{which}: ids that are none", [get(f"/bills/{i}") for i in ("1", "x", "0" * 36, "00000000-0000-0000-0000-000000000000")] == [404] * 4, s.said())
    check(f"{which}: changing one", [post(f"/bills/{new}", stage="it's off", note="ok") for _ in range(2)] == [1, 1] and my(f"select state, note from bills where id = '{new}'") == "it's off\tok", s.said())
    check(f"{which}: a text that is too long there", post(f"/bills/{new}", stage="paid", note="x" * 11) == 400 and my(f"select state, note from bills where id = '{new}'") == "it's off\tok", s.said())
    state = lambda: my(f"select state, note from bills where id = '{new}'")
    check(f"{which}: what may not follow", [post(f"/bills/{new}", stage="pending", note="back"), state(), post(f"/bills/{'00000000' + '-0000' * 4 + '0' * 8}/pay")] == [409, "it's off\tok", 0], (state(), s.said()))
    check(f"{which}: and what may, only once", sorted(at_once(8, lambda: post(f"/bills/{new}/pay"))) == [1] + [409] * 7 and state() == "paid\tok", (state(), s.said()))
    check(f"{which}: and taking it out", [post(f"/bills/{new}/delete"), post(f"/bills/{new}/delete")] == [1, 0], s.said())
    # Each column gets what it says about the row as it was, in whatever order they are written.
    check(f"{which}: working with what is there", [post("/customers/1/points", by=7), post("/customers/1/points", by=-2), my("select points, before_that from customers where id = 1")] == [1, 1, "10\t12"], (my("select points, before_that from customers where id = 1"), s.said()))
    check(f"{which}: and not further than the program lets them", [post("/customers/1/points", by=-11), post("/customers/2/points", by=1), my("select group_concat(points order by id) from customers")] == [400, 400, "10,1000,0"], (post("/customers/1/points", by=-11), s.said()))
    check(f"{which}: ids that are texts", [get("/words/theme"), get("/words/no"), post("/words", name="size", value="9"), post("/words", name="size", value="8"), get("/words/size")] == ["dark", 404, True, False, "9"], s.said())
    check(f"{which}: a view, and rows without an id", get("/busy") == [{"customer": 1, "n": 2}, {"customer": 2, "n": 1}] and [post("/log", text=t) for t in ("hello", "'; drop table log; --")] == [1, 2], (get("/busy"), s.said()))
    # Whoever has a row holds it until they are done, so nobody works with what is old.
    with concurrent.futures.ThreadPoolExecutor(20) as pool: ones = list(pool.map(lambda _: post("/customers/3/one"), range(40)))
    check(f"{which}: many at once", ones == [1] * 40 and my("select points from customers where id = 3") == "40", (ones, my("select points from customers where id = 3"), s.said()))
    # Both databases save, or none of them does.
    check(f"{which}: saving in both", post("/remarks", customer=1, text="nice") == ["nice", "nice"] and [(r["customer"], r["text"], r["mail"]) for r in get("/remarks")] == [(1, "nice", "ann@example.com")] and get("/words/nice") == "said", (get("/remarks"), s.said()))
    my("delete from words where value = 'said'")
    check(f"{which}: or in none", post("/remarks", customer=1, text="nice") == 404 and get("/words/nice") == 404 and post("/remarks", customer=99, text="who") == 404 and len(get("/remarks")) == 1, s.said())
    my("delete from customers where id = 1")
    check(f"{which}: a row of ours that points to one of theirs", [r["customer"] for r in get("/remarks")] == [1] and len(get("/bills")) == 1, (get("/remarks"), s.said()))
    # A connection that ends does not end more than what it was used for.
    for id in my(f"select id from information_schema.processlist where db = '{name}' and id <> connection_id()").split(): mysql(which, name, f"kill {id}", "--force")
    check(f"{which}: after its connections ended", [get("/busy") for _ in range(20)] == [[{"customer": 2, "n": 1}]] * 20, s.said())
    s.stop()

def teams(which):
    """Who may do what with rows in another database, for people whose accounts are in ours."""
    name, db = f"databases{next(numbers)}", database()
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, TEAMS_SQL)
    there = {"APP_TEAMS_DB": f"mysql://root:test@{MYSQLS[which]}/{name}"}
    said = migrate("teams", db, **there); s = Server(app("teams"), db=db, **there)
    def my(q): return mysql(which, name, q)
    def got(answer): status, text, _ = answer; return json.loads(text) if status == 200 else status
    def get(path, who=None): return got(s.ask("GET", path, cookie=who))
    def post(path, who, **form): return got(s.ask("POST", path, form, who))
    # In this order they get the numbers that the rows there have.
    ann, bob, cat, dan, eve = [token(s.ask("POST", "/join", {"email": f"{n}@example.com", "password": f"{n} pass word", **({"staff": "on"} if n == "dan" else {})})[2]) for n in ("ann", "bob", "cat", "dan", "eve")]
    def ids(path, who=None): return [r["id"] for r in get(path, who)]
    check(f"{which}: whose rows they are there", said == "" and [ids("/projects", w) for w in (ann, bob, cat, dan, eve, None)] == [[1, 2, 3], [1, 2, 3], [3, 4, 5], [1, 2, 3, 4, 5], [3], [3]], (said, [get("/projects", w) for w in (ann, bob, cat, dan, eve, None)], s.said()))
    check(f"{which}: a link with a code, but none that someone can guess", [ids("/projects?code=" + c) for c in ("fifteen+or+more+letters", "short", "x", "")] == [[3, 5], [3], [3], [3]], ([get("/projects?code=" + c) for c in ("fifteen+or+more+letters", "short")], s.said()))
    check(f"{which}: parts of them", [ids("/tasks", w) for w in (ann, bob, cat, dan, eve)] == [[1, 2, 3, 4], [1, 2, 3, 4], [4], [1, 2, 3, 4], [4]], ([get("/tasks", w) for w in (ann, bob, cat, dan, eve)], s.said()))
    # The first may, the second only reads.
    check(f"{which}: changing them", [post(f"/projects/{p}", w, title=f"new {p}") for p, w in ((1, bob), (2, ann), (3, ann), (1, dan), (1, eve))] == [1, 0, 1, 0, 0] and my("select group_concat(title order by project_no) from projects") == "new 1,of bob,new 3,of cat,shared", (my("select title from projects"), s.said()))
    check(f"{which}: adding to them", [post("/tasks", w, project=p, text="t") for p, w in ((1, bob), (2, ann), (1, dan), (99, ann))] == [5, 404, 404, 404] and my("select count(*) from tasks") == "5", s.said())
    check(f"{which}: changing parts", [post(f"/tasks/{t}", w, done="on") for t, w in ((1, bob), (3, ann), (3, bob), (99, ann))] == [1, 0, 1, 0] and my("select group_concat(id order by id) from tasks where done") == "1,3", s.said())
    code = post("/projects", eve, title="of eve")
    check(f"{which}: a new one", re.fullmatch("[0-9a-f]{32}", str(code)) and ids("/projects", eve) == [3, 6] and ids(f"/projects?code={code}") == [3, 6] and ids("/projects", ann) == [1, 2, 3], (code, get("/projects", eve), s.said()))
    check(f"{which}: a row of ours that points to one there", [post("/pins", w, project=p) for p, w in ((1, ann), (1, ann), (4, ann), (4, cat))] == ["new 1", 404, 404, "of cat"] and psql(db, "select string_agg(person || ':' || project, ',' order by id) from pin") == "1:1,3:4", (psql(db, "select * from pin"), s.said()))
    check(f"{which}: taking them out", [post(f"/projects/{p}/delete", w) for p, w in ((1, bob), (4, ann), (4, dan), (6, eve))] == [0, 0, 1, 1] and my("select group_concat(project_no order by project_no) from projects") == "1,2,3,5", s.said())
    s.stop()

def reaching(which):
    """The way to such a database, and what is said when something is wrong there. A password is never a part of that."""
    name = f"databases{next(numbers)}"; host, port = MYSQLS[which].split(":")
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, MARKET_SQL)
    mysql(which, name, f"drop user if exists 'reads'@'%'; create user 'reads'@'%' identified by 'p@ss/w:rd%?é'; grant select on {name}.words to 'reads'@'%'")
    right = "reads:p%40ss%2Fw%3Ard%25%3F%C3%A9"
    # A program with nothing else needs no database of its own.
    def tries(address, *how, program="words", **env): return migrate(program, "nowhere", *how, APP_MARKET_DB=address, DATABASE_URL="", **env)
    def url(who=right, host=host, port=port, name=name, options=""): return f"mysql://{who}@{host}:{port}/{name}{options}"
    def serves(address, **env):
        s = Server(app("words"), db="nowhere", APP_MARKET_DB=address, **{"DATABASE_URL": "", **env})
        got = s.ask("GET", "/words/theme")[1] if "Listening" in s.said() else s.said()
        s.stop(); return got
    fits = "The tables of other programs fit.\n"
    check(f"{which}: all kinds of signs in a password", tries(url()) == fits and serves(url()) == '"dark"', (tries(url()), serves(url())))
    said = [tries(""), serves("")]
    check(f"{which}: no address", all("APP_MARKET_DB is required. It says where the database of the other program is: mysql://" in s for s in said), said)
    for what, address, words in [("a wrong password", url("reads:wr0ng"), "Access denied"), ("one that is not there", url(name="nowhere_else"), "nowhere_else"), ("nobody answers", url(port=9), "refused"), ("another way to write it", f"postgres://{right}@{host}/x", "has to look like mysql://"),
                                 ("something unknown in it", url(options="?hunter2=1"), "does not know"), ("no name", f"mysql://{right}@{host}:{port}/", "has to look like mysql://")]:
        said = [tries(address), serves(address)]
        check(f"{which}: {what}", all(s.startswith(("exit 1", "error:")) and words in s and "APP_MARKET_DB" in s and not re.search("wr0ng|ss%2Fw|ss/w|hunter2", s) for s in said), said)
    said = tries(url(), program="market")
    check(f"{which}: what it may not do", "GRANT" in said or "there is no table customers, or this user" in said, said)
    # A socket is a file on the same computer. Here, someone passes on what comes to it.
    file = f"/tmp/{name}.sock"
    class Passes(socketserver.BaseRequestHandler):
        def handle(self):
            there = socket.create_connection((host, int(port)))
            while True:
                for s in select.select([self.request, there], [], [])[0]:
                    data = s.recv(65536)
                    if not data: return
                    (there if s is self.request else self.request).sendall(data)
    class Socket(socketserver.ThreadingUnixStreamServer): daemon_threads = True
    if os.path.exists(file): os.unlink(file)
    passing = Socket(file, Passes); threading.Thread(target=passing.serve_forever, daemon=True).start()
    check(f"{which}: a file on the same computer", serves(f"mysql://{right}@/{name}?socket={file}") == '"dark"', serves(f"mysql://{right}@/{name}?socket={file}"))
    passing.shutdown()
    said = tries(url(host=FAR))
    check(f"{which}: far away, whoever answers has to show who that is", said.startswith("exit 1") and "nobody known has signed" in said and "OP_CA" in said, said)
    if which == "mysql":
        (pem, key, ca), other = signed(f"{HOME}/tls-{which}", "Tests", FAR), signed(f"{HOME}/tls-{which}", "Others", "someone.example.com")
        for kind, file in (("cert", pem), ("key", key), ("ca", ca)):
            to = f"/var/lib/mysql-files/{name}-{time.time_ns()}.{kind}"  # It never writes over a file.
            mysql(which, "", f"select x'{open(file, 'rb').read().hex()}' into dumpfile '{to}'; set global ssl_{kind} = '{to}'")
        mysql(which, "", "alter instance reload tls")
        check(f"{which}: with a certificate that is known", serves(url(host=FAR), OP_CA=ca) == '"dark"', serves(url(host=FAR), OP_CA=ca))
        said = [tries(url(host=FAR), OP_CA=other[2]), tries(url(host="other.example.com"), OP_CA=ca)]
        check(f"{which}: not with the one of someone else, or for another address", "nobody known has signed" in said[0] and "it is for another address" in said[1], said)
        # What MySQL 5.7 has.
        mysql(which, "", "set global ssl_cipher = 'DHE-RSA-AES256-GCM-SHA384', global tls_version = 'TLSv1.2'; alter instance reload tls")
        said = tries(url(host=FAR), OP_CA=ca)
        mysql(which, "", "set global ssl_cipher = default, global tls_version = default; alter instance reload tls", "--skip-ssl")
        check(f"{which}: old ways to encrypt", "it only knows old ways to encrypt" in said and "?ssl-mode=disabled" in said and tries(url(host=FAR), OP_CA=ca) == fits, said)
        mysql(which, "", "alter user 'reads'@'%' require ssl")
        said = tries(url())
        check(f"{which}: where it only takes encrypted ones", "ssl-mode=required" in said and serves(url(host=FAR), OP_CA=ca) == '"dark"', said)
    # What is wrong with the tables is said all at once, with what to write.
    said = tries(url("root:test"), program="mismarket")
    for part in ["customers.full_name is varchar(80), so its type is `Text` and not `Int`", "customers has no column nick. It has id, email", "customers.plan can be empty, so its type is `Text?`",
                 "two rows of customers can have the same secret, so it is not `unique`", "bills.id is char(36), so write `id: Uuid`", "bills.state can also be `it's off` there",
                 "bills.state cannot be `sent` there", "bills.total is decimal(12,2), so its type is `Decimal<2>`", "log has no column id", "there is no table nowhere", "the program adds rows to customers without email, which the database requires. Add it to the table in the program: `email: Text`"]:
        check(f"{which}: says what is wrong: {part[:60]}", part in said, said)

def days(which):
    """Many programs there write zeros where there is no day."""
    name = f"databases{next(numbers)}"
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, DAYS_SQL)
    there, db = {"APP_SITE_DB": f"mysql://root:test@{MYSQLS[which]}/{name}"}, database()
    said = migrate("days", db, **there)
    check(f"{which}: a column that is never empty can have a day of zeros", said == "The tables of other programs fit.\n", said)
    s = Server(app("days"), db=db, **there)
    def get(path): status, text, _ = s.ask("GET", path); return json.loads(text) if status == 200 else status
    check(f"{which}: which is none", get("/posts") == [["a", "-", "-"], ["b", "2026-02-01", "-"], ["c", "-", "2026-03-01"], ["d", "2026-02-02", "2026-04-01"]], (get("/posts"), s.said()))
    want = {"empty": "ab", "some": "cd", "not_some": "ab", "before": "c", "after": "d", "not_before": "abd", "same": "d", "other": "abc", "among": "d", "out": "bd"}
    found = get("/due?day=2026-04-01")
    check(f"{which}: also for what a query compares", found == {k: list(v) for k, v in want.items()}, (found, s.said()))
    found = get("/due")
    check(f"{which}: and compares with none", isinstance(found, dict) and (found["same"], found["other"]) == (["a", "b"], ["c", "d"]), (found, s.said()))
    check(f"{which}: and for what it adds up", get("/sums") == {"days": [{"day": "2026-03-01", "n": 1}, {"day": "2026-04-01", "n": 1}, {"day": None, "n": 2}], "first": "2026-03-01", "last": "2026-04-01",
          "lines": [{"title": "a", "due": "2000-01-01"}, {"title": "b", "due": "2000-01-01"}, {"title": "c", "due": "2026-03-01"}, {"title": "d", "due": "2026-04-01"}]}, (get("/sums"), s.said()))
    mysql(which, name, "set sql_mode = ''; insert into posts (title, made, due) values ('e', '0000-00-00 00:00:00', '2026-02-00')")
    said = migrate("days", db, **there)
    check(f"{which}: migrate says what does not fit", re.findall(r"\[note\] Database `site`: (.*)", said) == [
        "posts.made: 1 row has something there that the program has no value for, so a page that needs that fails. There, it is only zeros. With the type `Time?` that is `none`.",
        "posts.due: 1 row has something there that the program has no value for, so a page that needs that fails."], said)
    check(f"{which}: and such a row ends the request", get("/posts") == 500 and get("/made") == 500 and "posts.due has something in some row" in s.said() and "posts.made has something in some row" in s.said(), s.said())
    s.stop()

class Way(socketserver.ThreadingTCPServer):
    """Someone between a program and one of those databases, who passes on what `asked` and `told` make of each message."""
    allow_reuse_address = daemon_threads = True
    def __init__(self, which, asked=lambda m: m, told=lambda m: m):
        host, port = MYSQLS[which].split(":"); self.to, self.asked, self.told = (host, int(port)), asked, told
        super().__init__(("127.0.0.1", 0), None); threading.Thread(target=self.serve_forever, daemon=True).start()
    def url(self, name): return {"APP_DESK_DB": f"mysql://root:test@127.0.0.1:{self.server_address[1]}/{name}"}
    def finish_request(self, here, _):
        there = socket.create_connection(self.to)
        def passes(a, b, change):
            try:
                while head := a.recv(4, socket.MSG_WAITALL):
                    size = int.from_bytes(head[:3], "little"); body = change(a.recv(size, socket.MSG_WAITALL) if size else b"")
                    if body is not None: b.sendall(len(body).to_bytes(3, "little") + head[3:] + body)
            except OSError: pass
            for s in (a, b):
                try: s.shutdown(socket.SHUT_RDWR)
                except OSError: pass
        back = threading.Thread(target=passes, args=(there, here, self.told), daemon=True); back.start()
        passes(here, there, self.asked); back.join(); there.close()

def desk(which):
    """A request that saves in two databases, and visitors who leave in the middle of something."""
    name, db = f"databases{next(numbers)}", database(PAID_SQL)
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, DESK_SQL)
    def my(q): return mysql(which, name, q)
    committing, few = threading.Event(), re.compile(rb"(max_prepared_stmt_count)\x05\d{5}")
    def asked(m):
        if m == b"\x03COMMIT": committing.set()
        return m
    def told(m):
        if committing.is_set(): time.sleep(0.5)
        return few.sub(lambda found: found[1] + b"\x05" + b"00400", m)
    there = Way(which, asked, told).url(name)
    said = migrate("desk", db, **there); s = Server(app("desk"), db=db, OP_THREADS=1, **there)
    def got(answer): status, text, _ = answer; return json.loads(text) if status == 200 else status
    def buys(code): body = f"customer=1&code={code}".encode(); return s.connect(b"POST /buy HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: %d\r\n\r\n%s" % (len(body), body))
    def both(code): return my(f"select count(*) from orders where code = '{code}'") + "/" + psql(db, f"select count(*) from paid where code = '{code}'")
    orders = got(s.ask("GET", "/orders"))
    check(f"{which}: what is empty comes last, and first with `desc`", orders == [["c", "a", "b", "d"], ["b", "d", "a", "c"], ["w", "x", "-"]], (orders, said, s.said()))
    c = buys("left"); committing.wait(10); c.close()
    check(f"{which}: whoever leaves between the two has both", until(lambda: both("left") == "1/1"), (both("left"), s.said())); committing.clear()
    check(f"{which}: what only the end would refuse", got(s.ask("POST", "/buy", {"customer": 99, "code": "no"})) == 400 and both("no") == "0/0", (both("no"), s.said())); committing.clear()
    begun = [got(s.ask("POST", "/buy/later", {"customer": 1, "code": code, "again": again})) for code, again in (("job", ""), ("undone", "on"))]
    check(f"{which}: a job saves in both of them, or in none", begun == [True] * 2 and until(lambda: both("job") == "1/1") and until(lambda: "will run again in 1 minute: not yet" in s.said()) and both("undone") == "0/0", (begun, both("job"), both("undone"), s.said())); committing.clear()
    # Lists of all lengths, one after the other. It would remember a query for each two of them.
    remembered = lambda: int(my("show global status like 'Prepared_stmt_count'").split("\t")[1]); before = remembered()
    sizes = [0, 1, 2, 4, 8, 16, 32, 64]
    some = [got(s.ask("GET", "/some?" + "&".join(["codes=a"] * a + ["notes=w"] * b))) for a in sizes for b in sizes]
    check(f"{which}: it has the database remember only so much", some == [(a > 0) + (b > 0) for a in sizes for b in sizes] and 0 < remembered() - before <= 24, (some, before, remembered(), s.said()))
    # They leave while the database works for them.
    for _ in range(5):
        some = [s.connect(b"GET /slow?q=a HTTP/1.1\r\nHost: localhost\r\n\r\n") for _ in range(8)]; time.sleep(0.3)
        for c in some: c.close()
    busy = int(my(f"select count(*) from information_schema.processlist where db = '{name}' and command in ('Execute', 'Query') and id <> connection_id()"))
    check(f"{which}: no more connections for visitors who leave", 0 < busy <= 8 and until(lambda: isinstance(got(s.ask("GET", "/orders")), list), 20), (busy, s.said()))
    c = buys("last"); committing.wait(10); c.close(); s.p.terminate()
    check(f"{which}: nor does a server that stops leave a half", s.p.wait(20) == 0 and both("last") == "1/1", (both("last"), s.said()))

def misdesk(which):
    """What would go wrong with such tables later on, and what is said about it before that."""
    mysql(which, "", "drop database if exists misdesk; create database misdesk character set utf8mb4"); mysql(which, "misdesk", MISDESK_SQL)
    said = migrate("misdesk", "nowhere", DATABASE_URL="", APP_DESK_DB=f"mysql://root:test@{MYSQLS[which]}/misdesk")
    for part in ["orders and misdesk.orders are two names for the same table", "orders.state is an enum, and the program writes to it. There, a text like `2` is the second choice, so its type is an enum of `new`, `paid`",
                 "orders.kinds is a set, and the program writes to it", "pages.doc takes different texts for the same, like `A` and `a` (utf8mb4_general_ci), and docs.slug does not"]:
        check(f"{which}: says what would go wrong: {part[:60]}", said.startswith("exit 1") and part in said, said)
    name, db = f"databases{next(numbers)}", database(PAID_SQL)
    mysql(which, "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql(which, name, DESK_SQL)
    # The old way to tell a copy what has changed.
    def told(m): return re.sub(rb"(binlog_format)(\x03ROW|\x05MIXED)", lambda f: f[1] + b"\x09STATEMENT", re.sub(rb"(\x07log_bin)\x03OFF", lambda f: f[1] + b"\x02ON", m))
    said = migrate("desk", db, **Way(which, told=told).url(name))
    check(f"{which}: where a lock is of no use", said.startswith("exit 1") and "`binlog_format = STATEMENT`" in said, said)

def silent():
    """A database that says nothing any more after it has let the program in."""
    db, name, quiet = database(PAID_SQL), f"databases{next(numbers)}", threading.Event()
    mysql("mariadb", "", f"create or replace database {name}")
    def asked(m):
        if m[:1] == b"\x16": quiet.set()
        return m
    start = time.time(); said = migrate("desk", db, **Way("mariadb", asked, lambda m: None if quiet.is_set() else m).url(name))
    check("a database that goes silent", said.startswith("exit 1") and "it said nothing for 15 seconds" in said and time.time() - start < 40, (said, time.time() - start))

def isolation():
    """A database that was told to show everyone only what was there when they began."""
    db, name = database(PAID_SQL), f"databases{next(numbers)}"
    mysql("mysql", "", f"drop database if exists {name}; create database {name} character set utf8mb4"); mysql("mysql", name, DESK_SQL)
    for level in ("repeatable read", "serializable"):
        does(db, f"alter database {db} set default_transaction_isolation = '{level}'")
        there = {"APP_DESK_DB": f"mysql://root:test@{MYSQLS['mysql']}/{name}"}; migrate("desk", db, **there); s = Server(app("desk"), db=db, **there)
        course = json.loads(s.ask("POST", "/course")[1])
        with concurrent.futures.ThreadPoolExecutor(20) as pool: all_ = list(pool.map(lambda _: s.ask("POST", "/seat", {"course": course})[0], range(40)))
        check(f"nobody gets more places than there are, with {level}", sorted(all_) == [200] * 5 + [400] * 35 and psql(db, f"select count(*) from seat where course = {course}") == "5", (all_, s.said()))
        s.stop()

def mariadb(): market("mariadb"); teams("mariadb"); days("mariadb"); desk("mariadb"); misdesk("mariadb"); reaching("mariadb")
def mysql8(): market("mysql"); teams("mysql"); days("mysql"); desk("mysql"); misdesk("mysql"); reaching("mysql")

def accounts():
    """People who joined with another program, and who can sign in to both."""
    mail = {"OP_MAIL": "smtp://127.0.0.1:9", "OP_MAIL_FROM": "site@example.com", "OP_URL": "https://example.com"}
    def signs(s, email, password):
        status, text, r = s.ask("POST", "/login", {"email": email, "password": password})
        return token(r) if (status, text) == (200, "true") else (status, text)
    def get(s, path, cookie): status, text, _ = s.ask("GET", path, cookie=cookie); return json.loads(text) if status == 200 else status
    def post(s, path, cookie=None, **form): status, text, r = s.ask("POST", path, form, cookie); return json.loads(text) if status == 200 else status
    db = database(MEMBERS_SQL)
    stored = lambda who: does(db, f"select password_hash from auth.members where mail = '{who}@example.com'")
    said = migrate("members", db, **mail)
    check("accounts of another program", said == "", said)
    s = Server(app("members"), db=db, **mail)
    ann, wrong = signs(s, "Ann@example.com", "ann pass word"), (200, "false")
    check("signing in with what bcrypt made", len(ann) == 64 and [get(s, "/me", ann)[k] for k in ("name", "admin")] == ["Ann", True], (ann, s.said()))
    check("only with the right one", [signs(s, f"{who}@example.com", p) for who, p in (("ann", "ann pass worx"), ("bob", "ann pass word"), ("cat", ""), ("cat", "x"), ("dan", "!never"), ("who", "x"))] == [wrong] * 6, s.said())
    check("what belongs to them", [post(s, "/notes", ann, text="mine"), get(s, "/notes", ann), get(s, "/notes", signs(s, "bob@example.com", "bob pass word"))] == [1, ["mine"], []], s.said())
    # The other program has to be able to read what this one makes.
    check("a new account", post(s, "/join", email="Eve@example.com", name="Eve", password="eve pass word") is True and stored("eve").startswith("$2a$10$")
          and does(db, f"select crypt('eve pass word', password_hash) = password_hash, crypt('eve', password_hash) = password_hash from auth.members where mail = 'eve@example.com'") == "t|f", (stored("eve"), s.said()))
    check("the address is taken", post(s, "/join", email="eve@example.com", name="Eve", password="other pass word") is False and len(signs(s, "eve@example.com", "eve pass word")) == 64, s.said())
    check("a password that bcrypt would cut off", s.ask("POST", "/join", {"email": "long@example.com", "name": "L", "password": "é" * 37})[0] == 400 and stored("long") == "", s.said())
    check("another password ends what was open", post(s, "/password", ann, password="ann has a new one") == 1 and get(s, "/me", ann) != 200 and len(signs(s, "ann@example.com", "ann has a new one")) == 64, s.said())
    ann = signs(s, "ann@example.com", "ann has a new one")
    does(db, "update auth.members set password_hash = crypt('from the other', gen_salt('bf', 5)) where mail = 'ann@example.com'")
    check("also when the other program changes it", type(get(s, "/me", ann)) is int and len(signs(s, "ann@example.com", "from the other")) == 64, s.said())
    post(s, "/forgot", email="cat@example.com")
    code = re.search(r"code:([0-9a-f]+)", does(db, "select html from op_mail")).group(1)
    check("a first password by mail", [post(s, "/new", token=code, password="cat pass word"), post(s, "/new", token=code, password="again")] == [1, 404] and len(signs(s, "cat@example.com", "cat pass word")) == 64, s.said())
    # With an address that has no account it has to take as long. The cost of a new one is the most there is.
    def took(who): start = time.monotonic(); signs(s, f"{who}@example.com", "nope"); return time.monotonic() - start
    times = [[took(who) for who in ("eve", "bob", "nobody1", "nobody2")] for _ in range(4)]
    eve, bob, none, none2 = [min(t[i] for t in times) for i in range(4)]
    check("the time tells nobody who has an account", max(eve, bob, none, none2) < 1.4 * min(eve, bob, none, none2), times)
    does(db, "delete from auth.members where mail = 'bob@example.com'")
    check("an account that the other program took out", signs(s, "bob@example.com", "bob pass word") == wrong, s.said())
    s.stop()
    said = migrate("members", database(MEMBERS_SQL, "delete from auth.members"), **mail)
    check("a way to write them that nobody can know yet", said.count("[note]") == 1 and "there is no password in auth.members yet" in said, said)
    # Without the word it says so, instead of keeping everyone out.
    said = migrate("plain", database(MEMBERS_SQL), **mail)
    check("passwords that are kept in another way", said.startswith("exit 1") and "the passwords in auth.members.password_hash are not kept the way that this program keeps them, so its type is `Password bcrypt`" in said, said)
    hashed = lambda p, salt, n: f"pbkdf2_sha256${n}${salt}$" + base64.b64encode(hashlib.pbkdf2_hmac("sha256", p.encode(), salt.encode(), n)).decode()
    db = database(DJANGO_SQL, f"insert into auth_user (password, is_superuser, username, first_name, last_name, email, is_staff, is_active, date_joined) values ('{hashed('ann pass word', 'abcABC123', 30000)}', true, 'ann', '', '', 'ann@example.com', true, true, now())")
    said = migrate("django", db, **mail); s = Server(app("django"), db=db, **mail)
    check("the way of Django", said == "" and get(s, "/me", signs(s, "ann@example.com", "ann pass word")) == {"id": 1, "name": "ann", "admin": True} and signs(s, "ann@example.com", "ann") == wrong, (said, s.said()))
    made = post(s, "/join", email="bob@example.com", name="bob", password="bob pass wörd"); kind, n, salt, _ = does(db, "select password from auth_user where username = 'bob'").split("$")
    check("and a new one that it can read", made is True and (kind, int(n)) == ("pbkdf2_sha256", 600000) and hashed("bob pass wörd", salt, int(n)) == does(db, "select password from auth_user where username = 'bob'"), (made, n, s.said()))
    s.stop()

FAR = "db.example.com"
class Between(socketserver.ThreadingTCPServer):
    """Someone on the way to the database, with a certificate of their own, who passes everything on. With `less`, they say that it cannot tie a password to a connection."""
    allow_reuse_address = daemon_threads = True
    ASKS = struct.pack("!ii", 8, 80877103)
    def __init__(self, own, less):
        self.own, self.less, self.passed = own, less, 0
        super().__init__(("127.0.0.1", 0), None); threading.Thread(target=self.serve_forever, daemon=True).start()
    def finish_request(self, here, _):
        offer = lambda *how: b"R" + struct.pack("!ii", 9 + sum(len(h) + 1 for h in how), 10) + b"".join(h + b"\0" for h in how) + b"\0"
        both, one = offer(b"SCRAM-SHA-256-PLUS", b"SCRAM-SHA-256"), offer(b"SCRAM-SHA-256")
        try:
            assert here.recv(8, socket.MSG_WAITALL) == self.ASKS
            here.sendall(b"S"); here = self.own.wrap_socket(here, server_side=True)
            there = socket.create_connection(("127.0.0.1", int(os.environ["PGPORT"]))); there.sendall(self.ASKS); assert there.recv(1) == b"S"
            theirs = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT); theirs.check_hostname = False; theirs.verify_mode = ssl.CERT_NONE
            there = theirs.wrap_socket(there)
            while True:
                for s in [s for s in (here, there) if s.pending()] or select.select([here, there], [], [], 20)[0]:
                    data = s.recv(65536)
                    if not data: return
                    if self.less: data = data.replace(both, one)
                    self.passed += len(data); (there if s is here else here).sendall(data)
        except (OSError, AssertionError): pass
def signed(dir, by, *names):
    """A certificate for these names, from someone who nobody knows."""
    os.makedirs(dir, exist_ok=True)
    def run(line): subprocess.run(["openssl", *line.split()], cwd=dir, check=True, capture_output=True)
    kind, name = "-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes", names[0]
    if not os.path.exists(f"{dir}/{by}.pem"): run(f"req -x509 {kind} -keyout {by}.key -out {by}.pem -days 2 -subj /CN={by}")
    with open(f"{dir}/{name}.names", "w") as f: f.write("subjectAltName=" + ",".join(f"DNS:{n}" for n in names) + "\nbasicConstraints=critical,CA:FALSE\n")
    run(f"req {kind} -keyout {name}.key -out {name}.csr -subj /CN={name}")
    run(f"x509 -req -in {name}.csr -CA {by}.pem -CAkey {by}.key -CAcreateserial -days 2 -extfile {name}.names -out {name}.pem")
    return f"{dir}/{name}.pem", f"{dir}/{name}.key", f"{dir}/{by}.pem"
def secret():
    """The way to a database that is somewhere else. Here it is the same one, by a name that sounds far away."""
    # What an earlier run left there.
    for sql in ("copy (select 1) to program 'sed -i /databases/d pg_hba.conf'", "alter system set ssl = off", "select pg_reload_conf()"): does("postgres", sql)
    until(lambda: psql("postgres", "show ssl") == "off")
    port, long = os.environ["PGPORT"], "made-by-chance-7261"
    psql("postgres", "drop role if exists long_one"); psql("postgres", "drop role if exists short_one")
    does("postgres", f"create role long_one superuser login password '{long}'"); does("postgres", "create role short_one superuser login password 'short'")
    db, trusting = database("select 1"), database("select 1")
    def url(user, host=FAR, options="", db=db, port=port): return {"DATABASE_URL": f"postgres://{user}@{host}:{port}/{db}{options}"}
    strong, weak = f"long_one:{long}", "short_one:short"
    def tries(*a, ca=None, **k): return migrate("column", None, **url(*a, **k), **({"OP_CA": ca} if ca else {}))
    def encrypted(where, ca=None):
        """What a server does that has this address: whether it answers, and how it talks to the database."""
        s = Server(app("column"), db=db, **where, **({"OP_CA": ca} if ca else {}))
        got = s.ask("GET", "/")[1] if "Listening" in s.said() else s.said()
        how = does(db, "select string_agg(distinct s.ssl::text, ',') from pg_stat_ssl s join pg_stat_activity a using (pid) where a.datname = current_database() and a.pid <> pg_backend_pid()"); s.stop()
        return got, how
    said = tries(strong)
    check("a database far away that does not encrypt", said.startswith("exit 1") and "does not encrypt what goes over the network" in said and "sslmode=disable" in said, said)
    check("unless the program says that this is fine", tries(strong, options="?sslmode=disable") == "" and encrypted(url(strong, options="?sslmode=disable")) == ("0", "false"), encrypted(url(strong, options="?sslmode=disable")))
    # From here on it encrypts, with a certificate that nobody known has signed.
    pem, key, ca = signed(f"{HOME}/tls", "Tests", FAR); other = signed(f"{HOME}/tls", "Others", "someone.example.com")
    for file, name in ((pem, "far.crt"), (key, "far.key")): does("postgres", f"copy (select unnest(string_to_array(trim(both E'\\n' from $${open(file).read()}$$), E'\\n'))) to program 'cat >{name} && chmod 600 {name}'")
    rules = f"hostssl {db} all all scram-sha-256\\nhostnossl {db} postgres all trust\\nhostnossl {db} all all reject\\nhostssl {trusting} all all trust\\n"
    does("postgres", f"copy (select 1) to program 'printf \"{rules}\" | cat - pg_hba.conf >hba.new && cat hba.new >pg_hba.conf'")
    for line in ("ssl_cert_file = 'far.crt'", "ssl_key_file = 'far.key'", "ssl = on"): does("postgres", f"alter system set {line}")
    does("postgres", "select pg_reload_conf()"); until(lambda: psql("postgres", "show ssl") == "on" and "far.crt" in psql("postgres", "show ssl_cert_file"))
    check("the certificate of who has signed it", encrypted(url(weak), ca) == ("0", "true") and encrypted(url(weak), open(ca).read().replace("\n", "\\n")) == ("0", "true"), (encrypted(url(weak), ca), psql(db, "show ssl")))
    check("or a password that nobody can guess", encrypted(url(strong)) == ("0", "true"), encrypted(url(strong)))
    said = tries(weak)
    check("a short one is not enough", said.startswith("exit 1") and "nobody known has signed it" in said and "OP_CA" in said and "at least 16 letters" in said and "short" not in said.replace("short_one", ""), said)
    said = tries(weak, ca=other[2])
    check("nor who has signed another one", "nobody known has signed it" in said, said)
    said = tries(f"long_one:{long}", db=trusting)
    check("nor a database that asks nobody for a password", said.startswith("exit 1") and "nobody known has signed its certificate, and it does not show with the password who it is either" in said and tries(strong, db=trusting, ca=ca) == "", said)
    said = tries(weak, host="other.example.com", ca=ca)
    check("a certificate for another address", "it is for another address" in said and tries(weak, host="other.example.com", ca=pem) == "", said)
    old = {"ssl_ciphers": "DHE-RSA-AES256-GCM-SHA384", "ssl_max_protocol_version": "TLSv1.2"}
    def takes(**how):
        for name, value in how.items(): does("postgres", f"alter system set {name} = '{value}'")
        does("postgres", "select pg_reload_conf()"); until(lambda: all(psql("postgres", f"show {name}") == value for name, value in how.items()))
    before = {name: psql("postgres", f"show {name}") for name in old}
    takes(**old); said = tries(weak, ca=ca); takes(**before)
    check("old ways to encrypt", said.startswith("exit 1") and "it only knows old ways to encrypt" in said and "sslmode=disable" in said and tries(weak, ca=ca) == "", said)
    near = tries(strong, host="127.0.0.1")
    check("near by, only when it says so", "add `sslmode=require`" in near and tries(strong, host="127.0.0.1", options="?sslmode=require") == "", near)
    # Someone in between who passes everything on. Whoever does not look at that gets in, and they read all of it.
    own = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); own.load_cert_chain(*other[:2])
    for less in (False, True):
        middle = Between(own, less); at = middle.server_address[1]
        control = subprocess.run(["psql", f"host={FAR} port={at} dbname={db} user=long_one sslmode=require channel_binding=disable", "-qtAXc", "select 'read by them'"], env={**os.environ, "PGPASSWORD": long}, capture_output=True, text=True)
        passed = middle.passed
        said = [tries(strong, port=at), tries(weak, port=at), tries(weak, port=at, ca=ca)]
        words = "does not show with the password who it is" if less else "someone in between passes everything on"
        check(f"someone in between{', who hides what the database can do' if less else ''}", control.stdout.strip() == "read by them" and passed > 200 and all(s.startswith("exit 1") for s in said) and words in said[0] and "nobody known has signed it" in said[1], (control, said))
        middle.shutdown()

CHECKS = {c.__name__: (c, programs) for c, *programs in [(secret, "column"), (theirs, "shop", "wrong"), (mariadb, "market", "teams", "words", "mismarket", "days", "desk", "misdesk"), (mysql8, "market", "teams", "words", "mismarket", "days", "desk", "misdesk"), (silent, "desk"), (isolation, "desk"), (accounts, "members", "plain", "django"),(names, "one", "two"), (twice, "one", "again", "peek", "peeks", "sessions", "links"), (forgotten, "one", "column", "table", "more", "less"), (large, "one", "two"), (rules, "one")]}
if __name__ == "__main__":
    # `build` only makes the programs, and `run` takes the ones that are there.
    only = sys.argv[1] if sys.argv[1:] in (["build"], ["run"]) else None
    chosen = [CHECKS[n] for n in (not only and sys.argv[1:]) or CHECKS]
    if only != "run": build(dict.fromkeys(p for _, programs in chosen for p in programs))
    if only != "build":
        ready()
        with open("/etc/hosts", "a") as f: f.write(f"\n127.0.0.1 {FAR} other.example.com\n")
        with concurrent.futures.ThreadPoolExecutor(3) as pool:
            for done in [pool.submit(c) for c, _ in chosen]: done.result()
    finish("checks with databases that were there")
