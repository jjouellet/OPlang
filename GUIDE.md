# OPlang guide

Everything needed to write OPlang. It is written for an AI with no earlier knowledge of the language. The compiler is strict on purpose: when it refuses something, change the program, do not look for a way around it.

Workflow: write `.opl` files in one folder, run `oplang check --json`, fix every problem, repeat until `"ok":true`, then `oplang test`. `oplang run` starts the app, given a Postgres address in `DATABASE_URL`.

If you cannot run the compiler, say so: hand over the code as unchecked, and ask for the output of `oplang check`. If something is not in this guide, OPlang does not have it. Say that instead of inventing syntax.

## A complete program

```
table User {
  email: Email unique
  password: Password
}

table Task owned by owner {
  owner: Id<User> cascade
  title: Text max 200
  done: Bool = false
  created: Time = now
}

route GET "/tasks" access signed_in(user) uses db.read {
  let tasks = db.all(Task where .owner == user.id order .created desc limit 100)
  return page("Tasks", <main>
    <h1>Tasks</h1>
    <ul>
      {for t in tasks {
        <li class={if t.done { "done" } else { "open" }}>{t.title} <small>{t.created.date()}</small></li>
      }}
    </ul>
    <form method="post" action="/tasks">
      <input name="title" required/>
      <button>Add</button>
    </form>
  </main>)
}

route POST "/tasks"
  access signed_in(user)
  form { title: Text min 1 max 200 }
  uses db.write
{
  db.insert(Task { owner: user.id, title: form.title })
  return redirect("/tasks")
}
```

(It also needs `/login` routes, shown under Accounts.)

## Files

- All `.opl` files in the folder are one program. There are no imports. Names are global.
- Top-level items: `table`, `type`, `enum`, `fn`, `route`, `style`, `test`. Order does not matter.
- Types and enum choices start uppercase, everything else lowercase. Comments are `// ...`. No semicolons.

## Types

| Type | Notes |
| --- | --- |
| `Int` `Float` `Bool` `Text` | No automatic conversion. `n.to_float()`, `f.round()`, `t.to_int()` (gives `Int?`), `"{n}"` |
| `Email` | A valid, lowercase address. Usable wherever Text is |
| `Time` | A moment, always UTC. `time.now()`. Not a form field, so ask for a `Date` |
| `Date` | A calendar day, like a birthday or a due date. Shown and read as `2026-01-31`. Today is `time.now().date()` |
| `Id<Table>` | Every table has `id` automatically. Ids of different tables do not mix |
| `T?` | Optional. The empty value is `none` |
| `[T]` | List |
| `Html` `Reply` | Markup, and what a route returns |
| `Url` | From `url.parse(text)`, which gives `Url?` |
| `Secret` | Password input. Can only go to `password.hash` or `auth.login` |
| `Password` | A stored hash. Cannot be shown, compared or sent |
| `SignedIn` | The user from an `access` line. Has all User fields |

`type Card { title: Text, note: Text? }` declares a record. Make one with `Card { title: "x" }` (optional fields may be left out).
`enum Status { Open, Done }` declares choices, written `Status.Open`. Everywhere outside the code (pages, `"{s}"`, JSON, form values, addresses) a choice is its exact name, `Open`. Form and query fields can be enums, so do not parse them from Text.

## Statements

```
let a = 1                      // never changes
var n = 0                      // can be assigned: n = n + 1
let t: Text? = none            // give a type when the value does not show it
if a > 0 { ... } else if b { ... } else { ... }
if let x = optional { ... } else { ... }
for x in list { ... }
for i in range(0, 10) { ... }  // 0 to 9
return value
```

- Values never change. Only a `var` can be assigned, and only as a whole. There is no `while` and no recursion. A request whose loops run for 5 seconds is stopped.
- Names cannot be reused while the first is still in scope.
- A value that is not used is an error.

## Expressions

- `+ - * / %`, `== != < <= > >=`, `and or not`. Integer `/` drops the remainder.
- Text: `"Hello {name}, {n + 1}"`. Escapes: `\n \t \" \\ \{ \}`.
- `text contains part` (exact case), `item in list`
- Optionals: `x ?? default`. `x?` gives the value or stops: in a route it answers 404, in a function returning an optional it returns `none`. `x?` alone on a line is a guard.
- `if c { a } else { b }` and `match s { Status.Open => 1, else => 2 }` are values. A match must cover every choice.
- `[f(x) for x in list if cond]` builds a list. `[1, 2]` is a list.
- `[x for x in list order x.age desc, x.name]` builds a sorted list. Sort by any number, text, date, time or `Bool`. Capital letters sort before small ones, so use `x.name.lower()` for names. `none` comes last.

Methods:
- Text: `len() is_empty() trim() lower() upper() starts_with(t) ends_with(t) replace(a, b) first(n) split(t) to_int() to_date()`. The last two give optionals.
- List: `len() is_empty() first() last() get(i) take(n) concat(list)`, `join(t)` on `[Text]`, `sum()` on numbers, `min() max()` on numbers, text, dates and times. `first`, `last`, `get`, `min` and `max` give optionals. There is no `list[i]`.
- Int: `to_float() min(n) max(n)`. Float: `round() min(n) max(n)`. Optional: `is_some() is_none()`.
- Date: `year() month() day() weekday()` (Monday is 1, Sunday is 7), `plus_days(n) plus_months(n)` (January 31 plus one month is the last day of February), `days_until(date)`, `start()` (its first moment, a Time).
- Time: `date() hour() minute() iso() plus_days(n) plus_seconds(n) seconds_until(time)`.
- Compare dates and times with `<`, `==` and so on. They cannot be subtracted: use `days_until` or `seconds_until`.

## Functions and effects

```
fn label(t: Task) -> Text { return if t.done { "done" } else { "open" } }
fn open_count(user: SignedIn) -> Int uses db.read { return db.count(Task where .owner == user.id and .done == false) }
```

`uses` lists exactly the effects used, including those of functions it calls. Too many is also an error.

| Effect | Needed for |
| --- | --- |
| `db.read` | `db.one` `db.all` `db.count` `db.sum` `db.avg` `db.min` `db.max` `db.group` |
| `db.write` | `db.insert` `db.update` `db.delete` |
| `auth` | `auth.login` `auth.logout` `password.hash` |
| `clock` `random` `log` | `time.now()`, `random.token()`, `log.info(text)` |

## Tables

```
table Post owned by author {
  author: Id<User> cascade        // deleted together with the user
  slug: Text max 80 unique
  body: Text max 10_000
  status: Status = Status.Open    // default, may be left out of an insert
  parent: Id<Post>?               // optional
}
```

Field words: `max n`, `min n`, `unique`, `cascade`, `= default` (a literal, `now` for Time, `today` for Date). Do not declare `id`.

`index .author, .status, .id desc` on a line of its own inside the table makes queries that filter and sort by those columns fast. `unique` and `Id<...>` columns already have an index. Add one for each common `where` plus `order`. `contains` cannot use an index.

`unique .post, .user` on a line of its own allows each combination once, such as one vote per person per post. A row where one of these columns is `none` never counts as taken. The line is also an index for queries on its first columns. `migrate` refuses to add it while the table holds duplicates.

## Database

Columns are written with a leading dot, everything else is an ordinary value:

```
db.one(Post where .slug == slug)                                  // Post?
db.all(Post where .author == user.id and not (.body contains "x")
       order .created desc, .id limit 50 offset 100)              // [Post]
db.count(Post where .status == Status.Open)                       // Int
db.insert(Post { author: user.id, slug: s, body: b })             // Post, or Post? if the table has anything unique
db.update(Post where .id == id and .author == user.id set .body = b, .views = .views + 1)  // Int, rows changed
db.delete(Post where .id == id and .author == user.id)            // Int, rows deleted
```

- In `where`: comparisons, `and or not`, `.col contains text`, `.col in list`, `.col == none`. The only function on a column is `.created.date()`, the day of a Time. In a query, `contains` ignores upper and lower case.
- `limit` is required on `db.all`, and never gives more than 10_000 rows. For pages use `offset`. `where` is required on one, update and delete.
- To find a day in a Time column, compare with its start, which can use an index: `.created >= d.start() and .created < d.plus_days(1).start()`.
- There are no joins. Load related rows with a second query: `where .id in [p.author for p in posts]`.
- Reading inside a loop is refused. Load everything first, then loop. Writing in a loop is allowed, but slow: keep it short.
- An insert into a table with a `unique` column or line gives `none` if the value or combination is taken: `if let p = db.insert(...) { ... }`. An update that hits a taken value is undone and answered with 409; there is no need to look first.
- **Owned tables:** every query on a table `owned by owner` must include `.owner == user.id`, where `user` comes from the route's `access` line (or a `SignedIn` parameter). When crossing accounts is the point, such as public posts or sharing, write `any_owner` after the table name: `db.all(Post any_owner where .status == Status.Open limit 50)`. People review every `any_owner`, so use it only when needed.
- **Accounts:** `User` works the same way without `owned by`: use `.id == user.id`, or `User any_owner` to look up other people. `db.insert(User { ... })` needs neither.
- Setting a `Password` with `db.update` signs that person out everywhere. To keep them signed in, call `auth.login` afterwards.
- Everything a non-GET route does is one transaction. It is undone if the route crashes or answers with an error.

### Totals

```
db.sum(Sale .cents where .shop == id)              // Int or Float, 0 if there are no rows
db.sum(Sale .cents * .amount where .shop == id)    // columns can be calculated with
db.avg(Sale .cents where .shop == id)              // Float?, none if there are no rows
db.min(Sale .day)   db.max(Sale .day)              // none if there are no rows
```

For totals per something, or several at once, declare a `type` and fill it with `db.group`:

```
type PerDay { day: Date, n: Int, cents: Int }

db.group(Sale into PerDay { day: .created.date(), n: count(), cents: sum(.cents) }
         where .shop == id order .day desc limit 31)                      // [PerDay]
```

- Each field is a column to group by (`.status`, or `.created.date()`), or a total: `count()`, `sum(.x)`, `avg(.x)`, `min(.x)`, `max(.x)`. `order` uses the field names of the type.
- Without a column to group by there is exactly one row, and no `limit` is needed. Then `avg`, `min` and `max` can be `none`, so declare those fields optional.
- Do not load rows only to count or add them up.
- `any_owner` goes right after the table name, as everywhere: `db.sum(Sale any_owner .cents)`.

## Routes

```
route POST "/posts/{id: Id<Post>}/edit"
  access signed_in(user) when user.admin
  form { body: Text max 10_000, pin: Bool, tag: Text? max 20 }
  uses db.write
{ ... }
```

- For a day, use a `Date` field and `<input type="date" name="due"/>`.
- Path parameters are `Id<Table>`, `Int` or `Text`, and fill a whole segment.
- `access` is required: `public`, `public(visitor)`, `signed_in(user)`, or `signed_in(user) when condition`.
- With `public(visitor)` anyone may come in, and `visitor` is `SignedIn?`. Use `if let user = visitor { ... }` for things like a menu or owner controls.
- Input is one of `query { }` (GET), `form { }` or `body { }` (JSON). Read it as `query.x`, `form.x`, `body.x`. Text needs `max`. Bad input is answered with 400 before your code runs. An unchecked checkbox is `false`. An optional field that is missing or empty (`?q=`, `<option value="">`) is `none`.
- GET routes cannot use `db.write` or `auth`. Use a POST route and a form.
- Every path ends in a reply: `page(title, html)`, `redirect("/path/{id}")`, `json(value)`, `not_found()`, `forbidden()`, `bad_request(text)`.
- `json` cannot send rows that contain a `Password`. Build a `type` with the fields to send.

## HTML

Written in place, like JSX. `<>...</>` groups elements.

```
<ul class="list {extra}">
  {for p in posts { <li><a href="/posts/{p.id}">{p.title}</a></li> }}
  {if posts.is_empty() { <li>None yet</li> } else { <li>That is all</li> }}
  {if let n = note { <li>{n}</li> }}
</ul>
```

- `{value}` takes Text, Email, Int, Float, Id, an enum or Html. It is always escaped.
- A true or false attribute: `checked={is_on}`, or just `required`. Close empty elements: `<br/>`, `<input name="q"/>`.
- Addresses start with a fixed path, and the route must exist: `href="/posts/{p.id}"`. Outside links are written in full, or come from `url.parse`: `if let u = url.parse(text) { <a href={u}>link</a> }`.
- Every `{value}` inside an address is encoded for you, also after `?`: `href="/?q={search}&page={n}"` is right for any text. Do not encode or replace anything yourself. The address must be written where it is used: a `Text` variable or parameter cannot be an `href`, `action` or `redirect`. To share form fields between pages, put the inputs in a function and write each `<form>` in place.
- A form's inputs must match the fields of the route it submits to. A `Secret` needs `type="password"`.
- Not available: scripts, `on...` attributes, `style` attributes. Put CSS in a top-level block: `style """ .list { margin: 0 } """`. It is plain CSS, so braces there mean nothing special.
- A shared layout is a function: `fn layout(title: Text, body: Html) -> Reply { return page(title, <main>{body}</main>) }`.

## Accounts

Signing in needs `table User` with `email: Email unique` and `password: Password`. People who are not signed in are sent to `/login` if that route exists. `auth.login` already limits guessing, to 10 tries per visitor and account in 5 minutes.

```
route GET "/login" access public {
  return page("Sign in", <form method="post" action="/login">
    <input name="email" type="email"/><input name="password" type="password"/><button>Sign in</button>
  </form>)
}
route POST "/login" access public form { email: Email, password: Secret } uses auth {
  if auth.login(form.email, form.password) { return redirect("/tasks") }
  return bad_request("The email or password is wrong.")
}
route POST "/register" access public form { email: Email, password: Secret min 10 } uses db.write, auth {
  let hash = password.hash(form.password)
  if let u = db.insert(User { email: form.email, password: hash }) {
    if auth.login(u.email, form.password) { return redirect("/tasks") }
  }
  return bad_request("That email is already in use.")
}
route POST "/logout" access signed_in(user) uses auth { auth.logout() return redirect("/login") }
```

## Habits from other languages that do not work here

Every line on the left is refused. Write the right side.

| Not this | This |
| --- | --- |
| `let s = "Hi " + form.title` | `let s = "Hi {form.title}"` |
| `let s = 'text'` | `let s = "text"` |
| `let n = notes[0]` | `let n = notes.get(0)` |
| `let n = notes.length` | `let n = notes.len()` |
| `let t = notes.map(n => n.title)` | `let t = [n.title for n in notes]` |
| `let t: Text? = null` | `let t: Text? = none` |
| `let s = form.on ? "a" : "b"` | `let s = if form.on { "a" } else { "b" }` |
| `if form.on && not form.on { return not_found() }` | `if form.on and not form.on { return not_found() }` |
| `if form.title.contains("a") { return not_found() }` | `if form.title contains "a" { return not_found() }` |
| `let n = 0 n = n + 1` | `var n = 0 n = n + 1` |
| `var n = 0 n += 1` | `var n = 0 n = n + 1` |
| `for i in 0..10 { log.info("{i}") }` | `for i in range(0, 10) { log.info("{i}") }` |
| `let s = "{time.now()}"` | `let s = time.now().iso()` |
| `let n = db.count(Note where owner == user.id)` | `let n = db.count(Note where .owner == user.id)` |
| `let n = db.all(Note where .owner == user.id)` | `let n = db.all(Note where .owner == user.id limit 100)` |
| `let n = db.one(Note where .owner == user.id).title` | `let n = db.one(Note where .owner == user.id)?.title` |
| `db.insert(Tag { name: "a" })` | `if let t = db.insert(Tag { name: "a" }) { log.info(t.name) }` |
| `let to = "/login" return redirect(to)` | `return redirect("/login")` |
| `let h = <p className="a">x</p>` | `let h = <p class="a">x</p>` |
| `let h = <button onclick="go()">x</button>` | `let h = <form method="post" action="/save"><button>x</button></form>` |
| `let h = <p>{form.on}</p>` | `let h = <p>{if form.on { "yes" } else { "no" }}</p>` |
| `fn twice(n) { return n * 2 }` | `fn twice(n: Int) -> Int { return n * 2 }` |
| `let l = notes.sort()` | `let l = [n for n in notes order n.title]` |
| `let l = [1] + [2]` | `let l = [1].concat([2])` |
| `let n = db.count(Note .views)` | `let n = db.sum(Note .views where .owner == user.id)` |
| `import "notes"` | `// all files are already one program` |

Also: `${x}` is a dollar sign followed by the value, so write `{x}`. There is no `try`, `null`, `class`, `async`, `await` or `while`.

## Tests

```
test "labels" {
  assert label_for(true) == "done"
}
```

Tests can only call functions without effects, so keep logic in such functions.

## Grammar

`{ x }` is any number of x, `[ x ]` is optional, `( a | b )` is a choice, quoted text is literal. `Name` starts uppercase, `name` lowercase. Commas between fields, choices and match arms are optional; in argument lists, `[ ]` lists and `Name { }` values they are required.

```ebnf
program   = { table | type | enum | fn | route | style | test } ;
table     = "table" Name [ "owned" "by" name ] "{" { field | ( "index" | "unique" ) columns } "}" ;
type      = "type" Name "{" { field } "}" ;
enum      = "enum" Name "{" { Name } "}" ;
field     = name ":" kind { "min" int | "max" int | "unique" | "cascade" | "=" expr } ;
kind      = ( Name | "Id" "<" Name ">" | "[" kind "]" ) [ "?" ] ;
columns   = "." name [ "desc" ] { "," "." name [ "desc" ] } ;
fn        = "fn" name "(" [ name ":" kind { "," name ":" kind } ] ")" [ "->" kind ] [ uses ] block ;
uses      = "uses" effect { "," effect } ;
route     = "route" METHOD path { access | input | uses } block ;
path      = '"' { "/" ( text | "{" name ":" kind "}" ) } '"' ;
access    = "access" ( "public" [ "(" name ")" ] | "signed_in" "(" name ")" [ "when" expr ] ) ;
input     = ( "query" | "form" | "body" ) "{" { field } "}" ;
style     = "style" '"""' css '"""' ;
test      = "test" string "{" { "assert" expr } "}" ;

block     = "{" { statement } "}" ;
statement = ( "let" | "var" ) name [ ":" kind ] "=" expr
          | name "=" expr
          | "if" cond block { "else" "if" cond block } [ "else" block ]
          | "for" name "in" expr block
          | "return" [ expr ]
          | expr ;
cond      = expr | "let" name "=" expr ;

(* loosest first *)
expr      = and { "or" and } ;
and       = compare { "and" compare } ;
compare   = "not" compare | default [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" | "contains" ) default ] ;
default   = sum { "??" sum } ;
sum       = product { ( "+" | "-" ) product } ;
product   = unary { ( "*" | "/" | "%" ) unary } ;
unary     = "-" unary | value { "." name | "(" [ expr { "," expr } ] ")" | "?" } ;
value     = int | float | string | "true" | "false" | "none" | name | Name "." Name
          | "(" expr ")" | "[" [ expr { "," expr } ] "]"
          | "[" expr "for" name "in" expr [ "if" expr ] [ "order" key { "," key } ] "]"
          | Name "{" [ name ":" expr { "," name ":" expr } ] "}"
          | "if" cond "{" expr "}" "else" ( "{" expr "}" | value )
          | "match" expr "{" { ( Name "." Name | "else" ) "=>" expr } "}"
          | query | html ;
key       = expr [ "desc" ] ;
string    = '"' { text | "{" expr "}" } '"' ;

(* the parts of a query come in this order *)
query     = "db." name "(" Name [ "any_owner" ] [ expr ] [ [ "into" Name ] "{" name ":" expr { "," name ":" expr } "}" ]
            [ "where" expr ] [ "set" "." name "=" expr { "," "." name "=" expr } ]
            [ "order" columns ] [ "limit" expr ] [ "offset" expr ] ")" ;
(* inside where, set, into and totals, a value can also be a column: "." name *)

html      = "<" tag { attr } ">" { content } "</" tag ">" | "<" tag { attr } "/>" | "<>" { content } "</>" ;
attr      = attrname [ "=" ( string | "{" expr "}" ) ] ;
content   = text | html | "{" node "}" ;
node      = "for" name "in" expr "{" { html | node } "}"
          | "if" cond "{" { html | node } "}" [ "else" ( "{" { html | node } "}" | node ) ]
          | expr ;
```

## Not in the language yet

Browser scripts, file uploads, calling other servers, sending email, background jobs, joins, packages, databases other than Postgres.
