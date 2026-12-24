# OPlang guide

Everything needed to write OPlang. It is written for an AI with no earlier knowledge of the language. The compiler is strict on purpose: when it refuses something, change the program, do not look for a way around it.

Workflow: write `.opl` files in one folder, run `oplang check --json`, fix every problem, repeat until `"ok":true`, then `oplang test`. `oplang run` starts the app, given a Postgres address in `DATABASE_URL`, and what its `settings` ask for.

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
- Pictures and other fixed files go in the folder `public` next to them, see Files for everyone.
- Top-level items: `table`, `type`, `enum`, `settings`, `fn`, `route`, `style`, `test`. Order does not matter.
- Types and enum choices start uppercase, everything else lowercase. Comments are `// ...`. No semicolons.
- Characters that nobody can see are refused, also in texts and comments, because with them a program can look different from what it does. Where a page needs one, write it like `&shy;` or `&#8203;`.

## Types

| Type | Notes |
| --- | --- |
| `Int` `Float` `Bool` `Text` | No automatic conversion. `n.to_float()`, `f.round()`, `t.to_int()` (gives `Int?`), `"{n}"` |
| `Email` | A valid, lowercase address. Usable wherever Text is, and `[Email]` where `[Text]` is, but not the other way around |
| `Decimal<2>` | An exact number with 2 decimals (0 to 12 are possible). For money, because a Float is not exact |
| `Time` | A moment. `time.now()`. Not a form field, so ask for a `Date` and a `TimeOfDay` |
| `Date` | A calendar day, like a birthday or a due date. Shown and read as `2026-01-31` |
| `TimeOfDay` | What a clock shows: `14:30`, or `14:30:15` |
| `Zone` | A time zone, shown and read as `Europe/Paris` |
| `Language` | A language that people read, shown and read as `nl` or `en-GB` |
| `Id<Table>` | Every table has `id` automatically. Ids of different tables do not mix |
| `T?` | Optional. The empty value is `none` |
| `[T]` | List |
| `Map<K, V>` | Lookup table, with one value for each key |
| `Html` `Xml` `Reply` | Markup, XML, and what a route returns |
| `Url` | An address, from `url.to("/tasks")` for a page of this site, or from `url.parse(text)`, which gives `Url?` |
| `Secret` | Password input. Can only go to `password.hash`, `auth.login` or `equals` of a `SecretKey` |
| `Password` | A stored hash. Cannot be shown, compared or sent |
| `SecretKey` | A key that only the server knows, see Settings and secret keys |
| `SignedIn` | The user from an `access` line. Has all User fields |

`type Card { title: Text, note: Text? }` declares a record. Make one with `Card { title: "x" }` (optional fields may be left out).
`enum Status { Open, Done }` declares choices, written `Status.Open`. `Status.all()` is the list of all of them. Everywhere outside the code (pages, `"{s}"`, JSON, form values, addresses) a choice is its exact name, `Open`. Form and query fields can be enums, so do not parse them from Text.

## Statements

```
let a = 1                      // never changes
var n = 0                      // can be assigned: n = n + 1
let t: Text? = none            // give a type when the value does not show it
if a > 0 { ... } else if b { ... } else { ... }
if let x = optional { ... } else { ... }
for x in list { ... }
for i in range(0, 10) { ... }  // 0 to 9
for key, value in table { ... }
return value
```

- Values never change. Only a `var` can be assigned, and only as a whole. There is no `while` and no recursion. A request whose loops run for 5 seconds is stopped.
- Names cannot be reused while the first is still in scope.
- A value that is not used is an error.

## Expressions

- `+ - * / %`, `== != < <= > >=`, `and or not`. Integer `/` drops the remainder. Dividing by zero ends the request with status 500, and so does a result that is too large, so check first and give numbers in input a `max`. `==` compares whole values, also lists, records and lookup tables (unless a `Password` or `Html` is in them).
- Text: `"Hello {name}, {n + 1}"`. Escapes: `\n \t \" \\ \{ \}`.
- Between three quotes, text is exactly what is written, without escapes or values: `"""\d{4} "x" {y}"""`. If it starts on a new line, that line break and the indentation are left out.
- Fixed days, times, zones and languages: `date("2026-01-31")`, `time_of_day("14:30")`, `zone("Europe/Paris")`, `language("nl")`. The compiler checks that they exist.
- `text contains part` (exact case), `item in list`
- Optionals: `x ?? default`, and `a ?? b ?? default` for the first one that is there. `x?` gives the value or stops: in a route it answers 404, in a function returning an optional it returns `none`. `x?` alone on a line is a guard. There is no `a?.b ?? c` as in other languages, because without an `a` it stops at the `?`.
- `if c { a } else if d { b } else { c }` and `match s { Status.Open => 1, else => 2 }` are values. A match must cover every choice, each of them once, with `else` last.
- `[f(x) for x in list if cond]` builds a list. `[1, 2]` is a list.
- `[l.sku for o in orders for l in o.lines]` goes through lists in lists. Build long lists this way, not with `concat` in a loop, because that copies the whole list every time.
- `[x for x in list order x.age desc, x.name]` builds a sorted list. Sort by any number, text, date, time or `Bool`. Capital letters sort before small ones, so use `x.name.lower()` for names. `none` comes last, and first with `desc`. Queries sort in the same way.
- `{"a": 1, "b": 2}` is a lookup table, and `{u.id: u.name for u in users if cond}` builds one. When a key comes twice, the last value counts, but the same key cannot be written out twice. `[x for x in list order x.name group x.kind]` builds one with a list for each kind.
- `key in table`, `table.get(key)` (optional). A lookup table keeps the order in which its keys were added. A key can be a choice, an id, a text, a date and so on, but not a Float.

Methods:
- Text: `len() is_empty() trim() lower() upper() starts_with(t) ends_with(t) replace(a, b) first(n) split(t)`, and `to_int() to_decimal(2) to_date() to_time_of_day() to_zone() to_language()`, which give optionals. For patterns, see below.
- List: `len() is_empty() first() last() get(i) take(n) concat(list) without(value)`, `has_any(list) has_all(list)` (whether some or all of those values are in it), `join(t)` on `[Text]`, `sum()` on numbers, `min() max()` on numbers, text, dates and times. `first`, `last`, `get`, `min` and `max` give optionals. There is no `list[i]`.
- Map: `get(key) len() is_empty() keys() values()`.
- Int: `to_float() to_decimal(2) with_commas()` (`1,234,567`), `min(n) max(n)`. Float: `round() to_decimal(2) min(n) max(n)`. Optional: `is_some() is_none()`.
- Decimal: `round(2) divide(b, 2) to_float() with_commas() min(n) max(n)`, and `round(0).to_int()`.
- Date: `year() month() day() weekday()` (Monday is 1, Sunday is 7), `month_name() weekday_name()` (in English), `plus_days(n) plus_months(n)` (January 31 plus one month is the last day of February), `days_until(date)` (below 0 for an earlier one), `at(time, zone)` (the Time when clocks there show this), `start()` (its first moment in UTC).
- TimeOfDay: `hour() minute() am_pm()` (`2:30 PM`), `plus_minutes(n)` (after midnight it goes on at 00:00), `minutes_until(t)` (below 0 for an earlier one).
- Time: `date_in(zone) time_in(zone) plus_days(n) plus_seconds(n) seconds_until(time)`. In UTC: `date() time() hour() minute() iso() rfc2822()` (`Wed, 23 Dec 2026 14:30:00 +0000`, for feeds).
- Compare dates and times with `<`, `==` and so on. They cannot be subtracted: use `days_until` or `seconds_until`.
- Url: `full()` is the whole address as Text, for places outside of this site: `url.to("/posts/{id}").full()`. For pages of this site it starts with what the server has in `OP_URL`, like `https://example.com`. Without that, it only works on the server itself.

Time zones: a `Time` has none, so it is shown for a zone, and made from what someone types with `form.day.at(form.time, zone)`. Changes of the clocks are taken care of. A server cannot see which zone a visitor is in. Keep a `zone: Zone` in the User table, and let people choose: `<select name="zone">{for z in time.zones() { <option selected={z == user.zone}>{z}</option> }}</select>`.

Languages: dates and numbers are written differently in each. These methods take a `Language`:

| With `let l = language("nl")` | |
| --- | --- |
| `d.full(l)` `d.long(l)` `d.short(l)` | `woensdag 23 december 2026`, `23 december 2026`, `23-12-2026` |
| `d.month_name(l)` `d.weekday_name(l)` | `december`, `woensdag` |
| `t.short(l)`, for a TimeOfDay | `14:30`, and `2:30 PM` for `en` |
| `n.format(l)` `n.money("EUR", l)`, for an Int or a Decimal | `1.234,50`, `€ 1.234,50` |
| `l.name()` | `Nederlands`, the name in that language itself |

An amount keeps the decimals of its number, so an Int has none. All of this is written as browsers do it, so some of the spaces in there are ones where a line cannot break. In a test, compare with `n.money("EUR", l).replace_matches("""\s""", " ")`.

Digits are always 0 to 9 and years are like 2026, also in languages where browsers show others, such as `fa`, `bn` and `th`.

There are 94 languages, most without a country: `"nl-NL".to_language()` gives `nl`. Give the page its language too, with `PageInfo`. The words on your pages are not translated for you. To let people choose, name the ones that you have: `{for l in [language("en"), language("nl")] { <option value={l} selected={l == user.lang}>{l.name()}</option> }}`.

Patterns (regular expressions) are written in place, best between three quotes:

```
fn is_code(t: Text) -> Bool { return t.matches("""[A-Z]{2}-[0-9]{4}""") }           // the whole text has to fit
fn first_number(t: Text) -> Text? { return t.find("[0-9]+") }                       // the first part that fits
fn hashtags(t: Text) -> [Text] { return t.find_all("""#\w+""") }                    // all of them
fn year_and_month(t: Text) -> [Text]? { return t.groups("([0-9]+)-([0-9]+)") }      // what is in the parentheses, in the first place that fits
fn one_space(t: Text) -> Text { return t.replace_matches("""\s+""", " ") }          // the new text is plain, so `$1` means nothing
```

- There is no looking ahead or back, and no `\1`, because such patterns can run forever. `(?i)` at the start ignores upper and lower case.
- `\d`, `\w` and `\s` stand for the digits, letters and spaces of all languages. For codes and addresses, write `[0-9]` and `[a-z0-9_]`.
- For a fixed text, use `contains`, `starts_with`, `split` or `replace`.
- The size of the pattern times the length of the text has a limit, and going over it ends the request with status 500. Short patterns can take hundreds of thousands of letters. Give the field a `max`, or check `text.len()` first.

Exact numbers: a number in the code is a Decimal where one is needed (`price * 1.21`, `price > 0`, `Item { price: 9.90 }`), and an Int can multiply one (`price * count`). Where nothing asks for one, `5.00` is a Float: write `let price: Decimal<2> = 5.00`.

- `+ - *` lose nothing, so a product has the decimals of both sides: `Decimal<2>` times `Decimal<4>` gives `Decimal<6>`. Where fewer are expected, round: `(price * rate).round(2)`. Halves go away from zero.
- There is no `/`, because the result may never end. `a.divide(b, 2)` says how many decimals to keep.
- With other Ints and Floats, convert first: `n.to_decimal(2)`.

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
| `secrets` | Reading a `SecretKey` from `settings` |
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

Field words: `max n`, `min n`, `unique`, `cascade`, `= default` (a fixed value like `0`, `"x"`, `[]`, `Status.Open`, `time_of_day("09:00")` or `zone("UTC")`, `now` for Time, `today` for Date in UTC). Only columns and settings have defaults. A changed default counts for new rows, and rows that are there stay as they are. Do not declare `id`.

A column can also hold a list, a `type`, or a list of a `type`, which is stored as JSON: `tags: [Text max 20] max 9 = []`, `address: Address?`, `lines: [Line] max 50`. They are loaded as a whole, but an update can change one value in there (see Database). Ids do not go in there, so use a table with a row for each link. When a `type` that is already stored gets another field, make it optional, or `migrate` refuses the rows that lack it.

`index .author, .status, .id desc` on a line of its own inside the table makes queries that filter and sort by those columns fast. `unique` and `Id<...>` columns already have an index. Add one for each common `where` plus `order`. `contains` cannot use an index. `index .tags` makes looking in a list fast. All text in one `index` or `unique` together can have at most 2600 letters, so give those columns a `max`.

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

- In `where`: comparisons, `and or not`, `.col contains text`, `.col in list`, `value in .tags`, `.col == none`. In a query, `contains` ignores upper and lower case. Queries cannot look inside JSON: give what you search or sort by a column of its own. Text in a column that another program made sorts by the rules of that database.
- The only functions on a column are `.created.date()` (the day in UTC), `.created.date_in(zone)`, `.price.round(2)`, also as `(.price * 1.055).round(2)`, and for lists `.tags.has_any(list)` and `.tags.has_all(list)`.
- `limit` is required on `db.all`, and never gives more than 10_000 rows. For pages use `offset`. `where` is required on one, update and delete.
- To find a day in a Time column, compare with its start, which can use an index: `.created >= d.start() and .created < d.plus_days(1).start()`. For a zone, the start is `d.at(time_of_day("00:00"), zone)`.
- There are no joins. Load related rows with a second query: `where .id in [p.author for p in posts]`.
- Reading inside a loop is refused. Load everything first, then loop. Writing in a loop is allowed, but slow: keep it short.
- An insert into a table with a `unique` column or line gives `none` if the value or combination is taken: `if let p = db.insert(...) { ... }`. An update that hits a taken value is undone and answered with 409; there is no need to look first.
- A value outside the `min` or `max` of its column is not saved, and answered with 400, also when it is one too many for a stored list. Give the form the same limits, so that the message says what is wrong.
- **Owned tables:** every query on a table `owned by owner` must include `.owner == user.id`, where `user` comes from the route's `access` line (or a `SignedIn` parameter). When crossing accounts is the point, such as public posts or sharing, write `any_owner` after the table name: `db.all(Post any_owner where .status == Status.Open limit 50)`. People review every `any_owner`, so use it only when needed.
- **Accounts:** `User` works the same way without `owned by`: use `.id == user.id`, or `User any_owner` to look up other people. `db.insert(User { ... })` needs neither.
- Setting a `Password` with `db.update` signs that person out everywhere. To keep them signed in, call `auth.login` afterwards.
- Everything a non-GET route does is one transaction. It is undone if the route crashes or answers with an error.
- **Two people at once:** do not load a value, change it and save it, because what someone else saved in between gets lost. Let the update itself do it:

```
db.update(Post where .id == id set .views = .views + 1)
db.update(Post where .id == id set .tags = .tags.concat([tag]))                   // adds to a list
db.update(Post where .id == id set .tags = .tags.without(tag))                    // takes out every value like this
db.update(Post where .id == id set .address.city = city, .address.note = none)    // fields inside a stored `type`
```

  The other fields stay as they are. Where the record around a field is `none`, nothing changes. In a list of records, one record cannot be reached like this.
- When a new value needs more than that, load the row with `lock`, the last word in the query: `let p = db.one(Post where .id == id lock)?`. Then calculate and save. Until this request is done, others wait before they change or lock that row. It works on `db.one` and `db.all`, and needs `uses db.read, db.write`. Use it in every route that calculates this value. When a route locks several rows, load them with one `db.all` that has an `order`. Two requests that wait for each other's rows cannot both go on, and one of them is answered with 409.

### Totals

```
db.sum(Sale .cents where .shop == id)              // the type of the column, 0 if there are no rows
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

- Each field is a column to group by (`.status`, `.created.date()`, or `.created.date_in(zone)`), or a total: `count()`, `sum(.x)`, `avg(.x)`, `min(.x)`, `max(.x)`. `order` uses the field names of the type.
- Without a column to group by there is exactly one row, and no `limit` is needed. Then `avg`, `min` and `max` can be `none`, so declare those fields optional.
- Do not load rows only to count or add them up.
- `db.all` loads whole rows. For a long list that needs little of them, `db.group` can load just a few columns, when one of them is `unique`: `db.group(Post into Listed { slug: .slug, title: .title } order .slug limit 10_000)`.
- `any_owner` goes right after the table name, as everywhere: `db.sum(Sale any_owner .cents)`.

## Routes

```
route POST "/posts/{id: Id<Post>}/edit"
  access signed_in(user) when user.admin
  form { body: Text max 10_000, pin: Bool, tag: Text? max 20 }
  uses db.write
{ ... }
```

- When routes take the same fields, declare them once as a `type`, and write its name instead: `form PostInput`, and also `query` and `body`. Then `form` is a `PostInput`, so a function can check it. A table does not work there, because people could fill in every column.

```
type PostInput { title: Text min 1 max 200, body: Text max 10_000 }
fn problem(p: PostInput) -> Text? { return if p.title.lower() contains "spam" { "No spam." } else { none } }
route POST "/posts" access signed_in(user) form PostInput uses db.write { ... }
route POST "/posts/{id: Id<Post>}/edit" access signed_in(user) form PostInput uses db.write { ... }
```

- For a day, use a `Date` field and `<input type="date" name="due"/>`. For a time, `TimeOfDay` and `type="time"`. For money, `Decimal<2>` and `type="number" step="0.01"`.
- For several choices, use a list: `colors: [Color] max 3`, or `tags: [Text max 20] min 1 max 5`. It takes every input with that name, like `{for c in Color.all() { <input type="checkbox" name="colors" value={c} checked={c in chosen}/> }}` or a `<select name="colors" multiple>`. Nothing chosen gives an empty list.
- Path parameters are `Id<Table>`, `Int` or `Text`, and fill a whole segment, which is never empty. An Id or an Int only fits a number. A last one of type `[Text]` takes all the rest of the path, at least one segment: `route GET "/docs/{path: [Text]}"`. A link to it can have a list too: `href="/docs/{path}"`. When several routes fit, fixed text wins from a parameter, and a parameter from the rest.
- `access` is required: `public`, `public(visitor)`, `signed_in(user)`, or `signed_in(user) when condition`.
- With `public(visitor)` anyone may come in, and `visitor` is `SignedIn?`. Use `if let user = visitor { ... }` for things like a menu or owner controls.
- Input is one of `query { }` (GET), `form { }` or `body { }` (JSON). Read it as `query.x`, `form.x`, `body.x`. Text needs `max`. Bad input is answered with 400 before your code runs. An unchecked checkbox is `false`. A Bool also takes `true`, `yes`, `1`, `false`, `no` and `0`. An optional field that is missing or empty (`?q=`, `<option value="">`) is `none`.
- JSON can be nested: `type Line { sku: Text max 20, count: Int min 1 max 99 }` and `body { lines: [Line] min 1 max 50 }`. Every Text and list in it needs `max`. A field that is not optional must be there, with the right kind of value. Fields that are not declared are ignored.
- In JSON, sent or received, an Id is a number, a Time is a number (whole seconds since 1970, only the key of a lookup table keeps its fraction), and a Decimal is text (`"19.99"`), because many programs read numbers as Float. Dates, choices and languages look as they do everywhere.
- GET routes cannot use `db.write` or `auth`. Use a POST route and a form. A form needs no secret token, because the server refuses what other sites make a browser send. Other programs can post to the same routes.
- Every way through a route ends in a reply:

| Reply | |
| --- | --- |
| `page(title, html)` | A web page. It can have a third value, see Pages for search engines |
| `json(value)` | Not for rows that contain a `Password`. Build a `type` with the fields to send |
| `plain_text(text)` | For `/robots.txt` and such |
| `xml(<urlset>...</urlset>)` | See XML |
| `redirect("/posts/{id}")` | To a page of this site, such as after a form |
| `moved("/new/{id}")` | The same, for a page that has another address from now on. Can also be a whole address, `https://...` |
| `redirect_outside("https://pay.example.com/{id}")` | To another site. The part before the first single `/` is written in place, or it is a `Url`. With a `Url` that a visitor gave, your site sends people anywhere, so only do that if it is the point |
| `not_found()` `forbidden()` `bad_request(text)` | 404, 403 and 400 |
| `with_status(201, json(post))` | Any of these with another status, except the redirects. 204 sends no content. For an error, the status has to be 400 or more |

- An error is a status with a short message: 400 for bad input, 401 signed out, 403 not allowed, 404 not found, 409 taken, 500 for a mistake in the program. Browsers get a page. Programs that do not ask for `text/html` get JSON: `{"error":"Not found.","status":404}`.
- To give that page the look of your site, write this function. It is used by itself for every error, so do not call it. Only 503, when the server is too busy, always gets a short page. It cannot have `uses`, and does not know who is signed in.

```
fn error_page(status: Int, message: Text) -> Reply {
  return page("Error {status}", <main><h1>{message}</h1><a href="/tasks">Back to your tasks</a></main>)
}
```

## HTML

Written in place, like JSX. `<>...</>` groups elements.

```
<ul class="list {extra}">
  {for p in posts { <li><a href="/posts/{p.id}">{p.title}</a></li> }}
  {if posts.is_empty() { <li>None yet</li> } else { <li>That is all</li> }}
  {if let n = note { <li>{n}</li> }}
  {for p in posts { if p.pinned { <li>{p.title}</li> } else { "-" } }}
</ul>
```

- Directly inside a block, another `for`, `if` or value takes no braces of its own, like in the last line. To put a value next to something else there, group them: `<>{n} <b>x</b></>`.

- `{value}` takes Text, numbers, an Id, Date, TimeOfDay, Zone, Language, an enum or Html. It is always escaped.
- A true or false attribute: `checked={is_on}`, or just `required`. Others, like `aria-hidden={is_on}`, get the text `true` or `false`. Close empty elements: `<br/>`, `<input name="q"/>`.
- Addresses start with a fixed path, and the route or file must exist: `href="/posts/{p.id}"`. Outside links are written in full, or come from `url.parse`: `if let u = url.parse(text) { <a href={u}>link</a> }`.
- Every `{value}` inside an address is encoded for you, also after `?`: `href="/?q={search}&page={n}"` is right for any text. A list is repeated: `href="/items?tag={tags}"` becomes `/items?tag=a&tag=b`, and an empty one is read as empty. Only names in that route's `query` can be used, and the required ones must be there. Do not encode or replace anything yourself. In a path, a value that is empty, `.` or `..` becomes `%00`, which is never found, so no value can lead to another page or site than the one you wrote. The address must be written where it is used: a `Text` variable or parameter cannot be an `href`, `action` or `redirect`. A `Url` can be an `href`, `src` or `cite`. To share form fields between pages, put the inputs in a function and write each `<form>` in place.
- A form's inputs must match the fields of the route it submits to, and only a list takes more than one value. A `Secret` needs `type="password"`. Browsers do not send an input that is `disabled`, so use `readonly`. In a form without `method="post"` they drop what comes after `?` in the `action`, so use a hidden input.
- Pictures in sizes: `<img src="/small.jpg" srcset="/small.jpg 480w, /large.jpg 1200w" sizes="100vw" alt="A tree"/>`. Video and sound: `<video controls src="/intro.mp4" poster="/intro.jpg"></video>` and `<audio controls src="/song.mp3"></audio>`, with `<source src="..." type="..."/>` and `<track src="..." kind="captions" srclang="en"/>` inside if needed.
- Not available: scripts, frames, `on...` attributes, `style` attributes. Put CSS in a top-level block: `style """ .list { margin: 0 } """`. It is plain CSS, so braces there mean nothing special.
- A shared layout is a function: `fn layout(title: Text, body: Html) -> Reply { return page(title, <main>{body}</main>) }`.

### Pages for search engines

```
return page(post.title, <article>...</article>, PageInfo {
  description: post.summary,                  // under a search result, and next to a shared link
  image: url.to("/photos/{post.photo}.jpg"),  // next to a shared link
  language: language("nl"),                   // of this page. Without it, `en`
  address: url.to("/posts/{post.slug}"),      // the main one, if the page has several
  feed: url.to("/feed.xml"),                  // RSS
  hidden: post.draft                          // `true` keeps search engines away
})
```

Leave out what you do not need. For values that every page shares, make the `PageInfo` in your layout function.

### XML

Inside `xml(...)`, in a function that returns `Xml` and after `let x: Xml =`, elements are XML. Every name is fine, also `<media:title>`, and every element is closed. There is one element around everything. Values are escaped, and `Html` in there becomes text. Feeds want that for the text of an item, because their readers take it for HTML. It has to come from a function that returns `Html`: an element written inside `xml(...)` is XML, also between braces.

```
type Listed { slug: Text }
route GET "/sitemap.xml" access public uses db.read {
  let posts = db.group(Post any_owner into Listed { slug: .slug } where .status == Status.Open order .slug limit 10_000)
  return xml(<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
    {for p in posts { <url><loc>{url.to("/posts/{p.slug}").full()}</loc></url> }}
  </urlset>)
}
```

For the times, RSS wants `.rfc2822()`, and sitemaps and Atom want `.iso()`.

## Files for everyone

Everything in the folder `public` becomes part of the program, and anyone can open it: `public/img/logo.png` is at `/img/logo.png`.

- Use it like any address: `<img src="/img/logo.png" alt="Logo"/>`, `href="/manual.pdf"`, `url.to("/img/logo.png")`, or `url("/img/back.jpg")` in a style. The compiler checks that the file exists. Browsers keep it until it changes.
- An address can have a value in it, like `src="/flags/{country.code}.svg"`, as long as some file fits. A file wins from a route with a parameter.
- `favicon.svg`, `favicon.png` or `favicon.ico`, directly in `public`, is the icon of every page.
- Nothing in there is secret, so never put a key in one of these files.
- Names have letters without accents, digits, `-`, `_` and `.`, and no spaces. Files and folders that start with a dot are left out, except a folder `.well-known`. All files together can be 100 MB.
- Pictures, video and sound can also have an `https://` address. Styles and fonts cannot, so put a font in `public`: `@font-face { font-family: "Inter"; src: url("/inter.woff2") }`.

## Accounts

Signing in needs `table User` with `email: Email unique` and `password: Password`. Who is not signed in is sent to `/login`, if that route exists, when opening a page in a browser, and gets 401 otherwise. A program signs in like a browser: it posts the login form and keeps the cookie. `auth.login` already limits guessing, to 10 tries per visitor and account in 5 minutes.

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

For admins, add `admin: Bool = false` to `User`, and write `when user.admin` after `access`. Someone has to make the first one in the database: `update "user" set admin = true where email = 'ann@example.com'`.

## Settings and secret keys

What differs from one server to another does not go in the code, and neither does a key that nobody may see. Declare it, and the server has to give it:

```
settings {
  shop_name: Text = "My shop"   // APP_SHOP_NAME on the server
  support: Email                // APP_SUPPORT. The program does not start without it
  notice: Text?                 // `none` if the server does not set it
  link_key: SecretKey
  job_key: SecretKey min 32
}
```

- Read one as `settings.shop_name`, anywhere. It never changes while the program runs.
- The types are `Text`, `Int`, `Float`, `Decimal<2>`, `Bool`, `Email`, `Date`, `TimeOfDay`, `Zone`, `Language`, an enum, and `SecretKey`. `min` and `max` work as in a form, but here Text can do without.
- On the server the name is `APP_` and then the name in capitals. An empty value counts as not set. When something is missing or wrong, the program says what, and does not start. So tell the person which names to set, and what they are for.
- `oplang run` also reads them from a file `.env` next to the `.opl` files, with lines like `APP_SUPPORT=ann@example.com`. That file has to stay out of git.
- For a server, `oplang build` makes one program. Run it with `migrate`, which makes and updates the tables, and then with `serve`. Next to these settings it needs `DATABASE_URL`, and `OP_URL` when it gives out whole addresses. HTTPS comes from a proxy in front of it.
- A test does not see the server, so there a setting has its default. For one without, let the function take the value as a parameter.

A `SecretKey` has 16 to 200 characters, unless it has a `min` or `max` of its own. A longer one also needs that `max` on the `Secret` field that it is compared with. It cannot be shown, logged, saved, sent or compared with `==`, and it is never optional and has no default. Never write a key in the code, not even in a comment, and never ask a person to tell you one: say that they can make it with `openssl rand -hex 32`. A function or route that reads a key needs `uses secrets`. There are three things to do with one:

```
// Sign something. Only this program can make this link, and anyone who has it can read one note.
route GET "/notes/{id: Id<Note>}/share" access signed_in(user) uses db.read, secrets {
  let note = db.one(Note where .id == id and .owner == user.id)?
  let sig = settings.link_key.sign("read note {note.id}")
  return page("Share", <main><a href="/shared/{note.id}?sig={sig}">The link to give away</a></main>)
}
// Check what was signed.
route GET "/shared/{id: Id<Note>}" access public query { sig: Text max 64 } uses db.read, secrets {
  if not settings.link_key.verify("read note {id}", query.sig) { return forbidden() }
  let note = db.one(Note any_owner where .id == id)?
  return page(note.title, <main><h1>{note.title}</h1></main>)
}
// Let another program in, which has the same key and sends it as a form field.
route POST "/jobs/report" access public form { key: Secret } uses db.read, secrets {
  if not settings.job_key.equals(form.key) { return forbidden() }
  return json(db.count(Note any_owner))
}
```

- The text to sign is written in place, and the same in `sign` and `verify`: first what it is for, and then every value that nobody may change. Whatever is not in there can be changed by anyone who has the link.
- A signature stays good. To let it end, sign the last day too, as in `"read note {id} until {query.until}"`, and also check `query.until >= time.now().date()`.
- Another key makes all earlier signatures useless, and so do other words in the text.
- Use each key for one thing. A program that sends you a key also knows it, so it could sign links with it.
- Only programs written in OPlang can check a signature, and only with the same key. A key for another service has no use yet, because a program cannot call other servers.

## Habits from other languages that do not work here

Every line on the left is refused. Write the right side.

| Not this | This |
| --- | --- |
| `let s = "Hi " + form.title` | `let s = "Hi {form.title}"` |
| `let s = 'text'` | `let s = "text"` |
| `let n = notes[0]` | `let n = notes.get(0)` |
| `let m = {a: 1}` | `let m = {"a": 1}` |
| `let m = {"a": 1} let n = m["a"]` | `let m = {"a": 1} let n = m.get("a")` |
| `var m = {"a": 1} m["b"] = 2` | `let m = {"a": 1, "b": 2}` |
| `let g = notes.group_by(n => n.title)` | `let g = [n for n in notes group n.title]` |
| `let n = notes.length` | `let n = notes.len()` |
| `let t = notes.map(n => n.title)` | `let t = [n.title for n in notes]` |
| `let t: Text? = null` | `let t: Text? = none` |
| `let s = form.on ? "a" : "b"` | `let s = if form.on { "a" } else { "b" }` |
| `if form.on && not form.on { return not_found() }` | `if form.on and not form.on { return not_found() }` |
| `if form.title.contains("a") { return not_found() }` | `if form.title contains "a" { return not_found() }` |
| `let n = 0 n = n + 1` | `var n = 0 n = n + 1` |
| `var n = 0 n += 1` | `var n = 0 n = n + 1` |
| `for i in 0..10 { log.info("{i}") }` | `for i in range(0, 10) { log.info("{i}") }` |
| `for i, n in notes { log.info("{i} {n.title}") }` | `for i in range(0, notes.len()) { log.info("{i} {notes.get(i)?.title}") }` |
| `let d: Date = "2026-01-31"` | `let d = date("2026-01-31")` |
| `let each = 100.to_decimal(2) / 3` | `let each = 100.to_decimal(2).divide(3, 2)` |
| `let s = "{time.now()}"` | `let s = time.now().iso()` |
| `let t = notes.first()?.tag ?? "none"` | `let t = if let n = notes.first() { n.tag ?? "none" } else { "none" }` |
| `let n = db.count(Note where owner == user.id)` | `let n = db.count(Note where .owner == user.id)` |
| `let n = db.all(Note where .owner == user.id)` | `let n = db.all(Note where .owner == user.id limit 100)` |
| `let n = db.one(Note where .owner == user.id).title` | `let n = db.one(Note where .owner == user.id)?.title` |
| `db.insert(Tag { name: "a" })` | `if let t = db.insert(Tag { name: "a" }) { log.info(t.name) }` |
| `let to = "/login" return redirect(to)` | `return redirect("/login")` |
| `return redirect("https://example.com/")` | `return redirect_outside("https://example.com/")` |
| `return json({"error": "Gone"}, 410)` | `return with_status(410, json({"error": "Gone"}))` |
| `if form.title.matches(/a+/) { return not_found() }` | `if form.title.matches("a+") { return not_found() }` |
| `let h = <p className="a">x</p>` | `let h = <p class="a">x</p>` |
| `let h = <button onclick="go()">x</button>` | `let h = <form method="post" action="/save"><button>x</button></form>` |
| `let h = <p>{form.on}</p>` | `let h = <p>{if form.on { "yes" } else { "no" }}</p>` |
| `fn twice(n) { return n * 2 }` | `fn twice(n: Int) -> Int { return n * 2 }` |
| `let l = notes.sort()` | `let l = [n for n in notes order n.title]` |
| `let l = [1] + [2]` | `let l = [1].concat([2])` |
| `let n = db.count(Note .views)` | `let n = db.sum(Note .views where .owner == user.id)` |
| `import "notes"` | `// all files are already one program` |
| `let name = process.env.SHOP_NAME` | `let name = settings.shop_name` |

Also: `${x}` is a dollar sign followed by the value, so write `{x}`. There is no `try`, `null`, `class`, `async`, `await` or `while`.

## Tests

```
test "labels" {
  assert label_for(true) == "done"
}
```

A test holds nothing but `assert` lines. They can only call functions without effects, so keep logic in such functions.

## Grammar

`{ x }` is any number of x, `[ x ]` is optional, `( a | b )` is a choice, quoted text is literal. `Name` starts uppercase, `name` lowercase. Commas between fields, choices and match arms are optional; in argument lists, `[ ]` lists and `Name { }` values they are required.

```ebnf
program   = { table | type | enum | settings | fn | route | style | test } ;
table     = "table" Name [ "owned" "by" name ] "{" { field | ( "index" | "unique" ) columns } "}" ;
type      = "type" Name "{" { field } "}" ;
enum      = "enum" Name "{" { Name } "}" ;
settings  = "settings" "{" { field } "}" ;
field     = name ":" kind { limit | "unique" | "cascade" | "=" expr } ;
limit     = ( "min" | "max" ) [ "-" ] ( int | float ) ;
kind      = ( Name | "Id" "<" Name ">" | "Decimal" "<" int ">" | "Map" "<" kind "," kind ">" | "[" kind { limit } "]" ) [ "?" ] ;
columns   = "." name [ "desc" ] { "," "." name [ "desc" ] } ;
fn        = "fn" name "(" [ name ":" kind { "," name ":" kind } ] ")" [ "->" kind ] [ uses ] block ;
uses      = "uses" effect { "," effect } ;
route     = "route" METHOD path { access | input | uses } block ;
path      = '"' { "/" ( text | "{" name ":" kind "}" ) } '"' ;            (* a kind here is Id<Name>, Int or Text, or [Text] at the end *)
access    = "access" ( "public" [ "(" name ")" ] | "signed_in" "(" name ")" [ "when" expr ] ) ;
input     = ( "query" | "form" | "body" ) ( Name | "{" { field } "}" ) ;
style     = "style" '"""' css '"""' ;
test      = "test" string "{" { "assert" expr } "}" ;

block     = "{" { statement } "}" ;
statement = ( "let" | "var" ) name [ ":" kind ] "=" expr
          | name "=" expr
          | "if" cond block { "else" "if" cond block } [ "else" block ]
          | "for" turns block
          | "return" [ expr ]
          | expr ;
turns     = name [ "," name ] "in" expr ;
cond      = expr | "let" name "=" expr ;

(* loosest first *)
expr      = and { "or" and } ;
and       = compare { "and" compare } ;
compare   = "not" compare | default [ ( "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" | "contains" ) default ] ;
default   = sum [ "??" default ] ;
sum       = product { ( "+" | "-" ) product } ;
product   = unary { ( "*" | "/" | "%" ) unary } ;
unary     = "-" unary | value { "." name | "(" [ expr { "," expr } ] ")" | "?" } ;
value     = int | float | string | "true" | "false" | "none" | name | Name "." Name | Name ".all()"
          | "(" expr ")" | "[" [ expr { "," expr } ] "]"
          | "[" expr "for" turns { "for" turns } [ "if" expr ] [ "order" key { "," key } ] [ "group" expr ] "]"
          | "{" [ expr ":" expr { "," expr ":" expr } ] "}" | "{" expr ":" expr "for" turns { "for" turns } [ "if" expr ] "}"
          | Name "{" [ name ":" expr { "," name ":" expr } ] "}"
          | choice
          | "match" expr "{" { ( Name "." Name | "else" ) "=>" expr } "}"
          | query | html | xml ;
choice    = "if" cond "{" expr "}" "else" ( "{" expr "}" | choice ) ;
key       = expr [ "desc" ] ;
string    = '"' { text | "{" expr "}" } '"' | '"""' text '"""' ;

(* the parts of a query come in this order *)
query     = "db." name "(" Name [ "any_owner" ] [ expr ] [ [ "into" Name ] "{" name ":" expr { "," name ":" expr } "}" ]
            [ "where" expr ] [ "set" change { "," change } ]
            [ "order" columns ] [ "limit" expr ] [ "offset" expr ] [ "lock" ] ")" ;
change    = "." name { "." name } "=" expr ;
(* inside where, set, into and totals, a value can also be a column: "." name. A total starts with a column, a number, `-` or `(` *)

html      = "<" tag { attr } ">" { content } "</" tag ">" | "<" tag { attr } "/>" | "<>" { content } "</>" ;
attr      = attrname [ "=" ( string | "{" expr "}" ) ] ;
content   = text | html | "{" node "}" ;
xml       = html ;     (* inside xml(...), in a function that returns Xml, and after `let x: Xml =`. Names can also have `:`, `.` and `_` *)
node      = "for" turns "{" { html | node } "}"
          | "if" cond "{" { html | node } "}" [ "else" ( "{" { html | node } "}" | node ) ]
          | expr ;
```

## Not in the language yet

Browser scripts, file uploads, calling other servers, sending email, background jobs, joins, packages, databases other than Postgres.
