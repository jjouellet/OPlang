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
  let tasks = db.all(Task for user order .created desc limit 100)
  return page("Tasks", <main>
    <h1>Tasks</h1>
    <ul>
      {for t in tasks {
        <li class={if t.done { "done" } else { "open" }}>{t.title} <small>{t.created.date()}</small></li>
      }}
    </ul>
    <form method="post" action="/tasks">
      <label>New task <input name="title" required/></label>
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

- All `.opl` files in the folder are one program. There are no imports. Names are global. Every file is whole on its own: nothing starts in one file and ends in the next. A file that is a link to somewhere outside the folder is refused.
- Pictures and other fixed files go in the folder `public` next to them, see Files for everyone.
- Top-level items: `table`, `type`, `enum`, `settings`, `service`, `fn`, `route`, `style`, `test`. Order does not matter.
- Types and enum choices start uppercase, everything else lowercase. Comments are `// ...`. No semicolons.
- Characters that nobody can see are refused, also in texts and comments, because with them a program can look different from what it does. Where a page needs one, write it like `&shy;` or `&#8203;`. Emoji and languages that are written with a joiner (U+200C, U+200D) or a variation selector stay as they are, because there it follows a character that English is not written with: `"❤️"` is fine, and a joiner after `admin` is not.

## Types

| Type | Notes |
| --- | --- |
| `Int` `Float` `Bool` `Text` | No automatic conversion. `n.to_float()`, `f.round()`, `t.to_int()` (gives `Int?`), `"{n}"` |
| `Email` | An address that mail can go to. What a visitor types in capitals is kept in small letters, so it is always written in one way. It can have plain letters, digits and signs like `.` `+` `-` `_` `'`, which every mail server takes. After the `@`, letters of all languages are fine, and are kept the way that mail servers write them: `info@bücher.example` becomes `info@xn--bcher-kva.example`. Usable wherever Text is, and `[Email]` where `[Text]` is, but not the other way around |
| `Decimal<2>` | An exact number with 2 decimals (0 to 12 are possible). For money, because a Float is not exact |
| `Time` | A moment. `time.now()`. Not a form field, so ask for a `Date` and a `TimeOfDay` |
| `Date` | A calendar day, like a birthday or a due date. Shown and read as `2026-01-31` |
| `TimeOfDay` | What a clock shows: `14:30`, or `14:30:15` |
| `Zone` | A time zone, shown and read as `Europe/Paris` |
| `Language` | A language that people read, shown and read as `nl` or `en-GB` |
| `Id<Table>` | Every table has `id` automatically, and a later row has a higher one. Ids of different tables do not mix |
| `T?` | Optional. The empty value is `none` |
| `[T]` | List |
| `Map<K, V>` | Lookup table, with one value for each key |
| `Html` `Xml` `Reply` | Markup, XML, and what a route returns |
| `Url` | An address, from `url.to("/tasks")` for a page of this site, or from `url.parse(text)`, which gives a `Url?`: `none` unless it starts with `https://`, `http://` or one `/` |
| `Secret` | A password or a key that someone sends. Can only go to `password.hash`, `auth.login` or `equals` of a `SecretKey` |
| `Password` | A stored hash. Cannot be shown, compared or sent |
| `SecretKey` | A key that only the server knows, see Settings and secret keys |
| `SignedIn` | The user from an `access` line or from `auth.redeem`. Has all User fields |
| `Image` `Upload` `File` | A picture or any file in a form, and a file that a column keeps, see Files from visitors |
| `HttpAnswer` | What another service answers, see Other services |

`type Card { title: Text, note: Text? }` declares a record. Make one with `Card { title: "x" }` (optional fields may be left out).
When others call a field something else, or something that cannot be a name here, say so: `kind: Text max 50 as "type"`. JSON, forms and addresses then have `type`, and the program has `kind`. This is for `type`, `form`, `query` and `body`, and not for a `type` that a column keeps.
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
- An expression whose value goes nowhere is an error: `n + 1` on a line of its own does nothing.

## Expressions

- `+ - * / %`, `== != < <= > >=`, `and or not`. Integer `/` drops the remainder. Nothing can be divided by 0, so `a / b` and `a % b` are optional: write `total / n ?? 0`, or `if let each = total / n { ... } else { ... }`. In a longer sum, that goes in parentheses: `1 + (total / n ?? 0)`. Only with a fixed number, like `n / 2`, there always is a result. One that is too large ends the request with status 500, so give numbers in input a `max` that your sums can take. That goes for a Float too: there is no `Infinity` and no `NaN`, not in a program and not in the database, and `f.round()` ends the request when the result does not fit an Int. `==` compares whole values, also lists, records and lookup tables (unless a `Password` or `Html` is in them).
- Text: `"Hello {name}, {n + 1}"`. Escapes: `\n \t \" \\ \{ \}`.
- Between three quotes, text is exactly what is written, without escapes or values: `"""\d{4} "x" {y}"""`. If it starts on a new line, that line break and the indentation are left out.
- Fixed days, times, zones and languages: `date("2026-01-31")`, `time_of_day("14:30")`, `zone("Europe/Paris")`, `language("nl")`. The compiler checks that they exist.
- `text contains part` (exact case), `item in list`
- Optionals: `x ?? default`, and `a ?? b ?? default` for the first one that is there. `x?` gives the value or stops: in a route it answers 404, in a function returning an optional it returns `none`. `x?` alone on a line is a guard. There is no `a?.b ?? c` as in other languages, because without an `a` it stops at the `?`.
- `if c { a } else if d { b } else { c }` and `match s { Status.Open => 1, else => 2 }` are values. A match must cover every choice, each of them once, with `else` last.
- `[f(x) for x in list if cond]` builds a list. `[1, 2]` is a list.
- `[l.sku for o in orders for l in o.lines]` goes through lists in lists. Build long lists this way, not with `concat` in a loop, because that copies the whole list every time.
- `all(x > 0 for x in list)` says whether that is true for each of them, and `any(x > 0 for x in list)` whether it is for one at least. Without anything to go through, `all` is true and `any` is false. Both work in queries too, see Searching.
- `[x for x in list order x.age desc, x.name]` builds a sorted list. Sort by any number, text, date, time or `Bool`. Capital letters sort before small ones, so use `x.name.lower()` for names. `none` comes last, and first with `desc`. Queries sort in the same way.
- `{"a": 1, "b": 2}` is a lookup table, and `{u.id: u.name for u in users if cond}` builds one. When a key comes twice, the last value counts, but the same key cannot be written out twice. `[x for x in list order x.name group x.kind]` builds one with a list for each kind.
- `key in table`, `table.get(key)` (optional). A lookup table keeps the order in which its keys were added. A key can be a choice, an id, a text, a date and so on, but not a Float.

Methods:
- Text: `len() is_empty() trim() lower() upper() starts_with(t) ends_with(t) replace(a, b) first(n) split(t)`, and `to_int() to_decimal(2) to_date() to_time_of_day() to_zone() to_language() to_id(Note)`, which give optionals. For patterns, see below.
- List: `len() is_empty() first() last() get(i) take(n) concat(list) without(value)`, `has_any(list) has_all(list)` (whether some or all of those values are in it), `join(t)` on `[Text]`, `sum()` on numbers, `min() max()` on numbers, text, dates and times. `first`, `last`, `get`, `min` and `max` give optionals. There is no `list[i]`.
- Map: `get(key) len() is_empty() keys() values()`.
- Int: `to_float() to_decimal(2) with_commas()` (`1,234,567`), `min(n) max(n)`. Float: `round() to_decimal(2) min(n) max(n)`. Optional: `is_some() is_none()`.
- Decimal: `round(2) divide(b, 2)` (optional, like `/`) `to_float() with_commas() min(n) max(n)`, and `round(0).to_int()`.
- Date: `year() month() day() weekday()` (Monday is 1, Sunday is 7), `month_name() weekday_name()` (in English), `plus_days(n) plus_months(n)` (January 31 plus one month is the last day of February), `days_until(date)` (below 0 for an earlier one), `at(time, zone)` (the Time when clocks there show this), `start()` (its first moment in UTC).
- TimeOfDay: `hour() minute() am_pm()` (`2:30 PM`), `plus_minutes(n)` (after midnight it goes on at 00:00), `minutes_until(t)` (below 0 for an earlier one).
- Time: `date_in(zone) time_in(zone) plus_days(n) plus_seconds(n) seconds_until(time)`. In UTC: `date() time() hour() minute() iso() rfc2822()` (`Wed, 23 Dec 2026 14:30:00 +0000`, for feeds).
- Compare dates and times with `<`, `==` and so on. They cannot be subtracted: use `days_until` or `seconds_until`.
- Dates and times stay within the years 1 to 9999. When `plus_days`, `plus_months` or `plus_seconds` would leave them, the request ends with status 500, like for a number that is too large.
- Url: `full()` is the whole address as Text, for places outside of this site: `url.to("/posts/{id}").full()`. For pages of this site it starts with what the server has in `OP_URL`, like `https://example.com`. Without that, it only works on the server itself.

Time zones: a `Time` has none, so it is shown for a zone, and made from what someone types with `form.day.at(form.time, zone)`. Changes of the clocks are taken care of. A server cannot see which zone a visitor is in. Keep a `zone: Zone` in the User table, and let people choose: `<select name="zone" aria-label="Time zone">{for z in time.zones() { <option selected={z == user.zone}>{z}</option> }}</select>`.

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

There are 94 languages. A country only stays where it makes a difference: `"nl-NL".to_language()` gives `nl`, and `"nl-BE"` stays `nl-BE`. Give the page its language too, with `PageInfo`. The words on your pages are not translated for you. To let people choose, name the ones that you have: `{for l in [language("en"), language("nl")] { <option value={l} selected={l == user.lang}>{l.name()}</option> }}`.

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
- There is no `/`, because the result may never end. `a.divide(b, 2)` says how many decimals to keep. It is optional unless `b` is a fixed number: `total.divide(n, 2) ?? 0`.
- With other Ints and Floats, convert first: `n.to_decimal(2)`. A Float is rounded as it reads, like the database does: `1.005.to_decimal(2)` is `1.01`.

## Functions and effects

```
fn label(t: Task) -> Text { return if t.done { "done" } else { "open" } }
fn open_count(user: SignedIn) -> Int uses db.read { return db.count(Task for user where .done == false) }
```

`uses` lists exactly the effects used, including those of functions it calls. Too many is also an error.

| Effect | Needed for |
| --- | --- |
| `db.read` | `db.one` `db.all` `db.count` `db.sum` `db.avg` `db.min` `db.max` `db.group` |
| `db.write` | `db.insert` `db.update` `db.delete` |
| `auth` | `auth.login` `auth.sign_in` `auth.logout` `auth.token` `auth.redeem` `password.hash` `password.none` |
| `secrets` | Reading a `SecretKey` from `settings` |
| `clock` `random` `log` | `time.now()`, `random.token()`, which gives 32 letters and digits that nobody can guess, `log.info(text)` |
| `request` | `request.header` `request.bearer` `request.language` `cookie.get` |
| `cookies` | `cookie.set` `cookie.remove` |
| `http.read` | `get` of a service |
| `http.write` | `post` `post_form` `put` `patch` `delete` of a service |
| `mail` | `mail.send` |

## Tables

```
table Post owned by author {
  author: Id<User> cascade        // deleted together with the user
  slug: Text max 80 unique
  body: Text max 10_000
  status: Status = Status.Open    // default, may be left out of an insert
  parent: Id<Post>?               // optional
  read by everyone where .status == Status.Open
}
```

Field words: `max n`, `min n`, `unique`, `cascade`, `= default` (a fixed value like `0`, `"x"`, `[]`, `Status.Open`, `time_of_day("09:00")`, `zone("UTC")` or `language("en")`, `now` for Time, `today` for Date in UTC). Only columns and settings have defaults. A changed default counts for new rows, and rows that are there stay as they are. Do not declare `id`. Without `cascade`, a row cannot be deleted while another one refers to it: that ends in an error.

A column can also hold a list, a `type`, or a list of a `type`, which is stored as JSON: `tags: [Text max 20] max 9 = []`, `address: Address?`, `lines: [Line] max 50`. They are loaded as a whole, but an update can change one value in there (see Database). A list that something is added to needs a `max`, because without one it grows until the row is too large to load. Ids do not go in there, so use a table with a row for each link. When a `type` that is already stored gets another field, make it optional, or `migrate` refuses the rows that lack it.

`index .author, .status, .id desc` on a line of its own inside the table makes queries that filter and sort by those columns fast. `unique` and `Id<...>` columns already have an index. The compiler asks for one where a query would read the whole table to find its rows, and says which. With `or`, each side needs one, and so does a value between two others, also when the list is sorted by something else. `contains` cannot use an index. `index .tags` makes looking in a list fast. All text in one `index` or `unique` together can have at most 2600 letters, so give those columns a `max`.

`unique .post, .user` on a line of its own allows each combination once, such as one vote per person per post. A row where one of these columns is `none` never counts as taken. The line is also an index for queries on its first columns. `migrate` refuses to add it while the table holds duplicates.

## Who may do what

The table says it, once, and then no page can forget it. `owned by owner` names the column with the person that a row belongs to. The owner may do everything with it. Others may do nothing, unless a line in the table lets them:

```
table Paper owned by owner {
  owner: Id<User> cascade
  title: Text max 120
  text: Text max 10_000
  public: Bool = false
  read by everyone where .public                          // also who has no account
  read by Share.person                                    // who is in Share for this paper
  change .title, .text by Share.person where .can_edit    // .can_edit is a column of Share
}
table Share owned by paper {                              // whoever has the paper has its shares
  paper: Id<Paper> cascade
  person: Id<User> cascade
  can_edit: Bool = false
  unique .paper, .person
  read, delete by .person                                 // the person in that column
}
table Remark owned by author {
  paper: Id<Paper> cascade
  author: Id<User> cascade
  body: Text max 500
  read by .paper                                          // whoever may read the paper
  delete by .paper                                        // whoever may change the paper
}
```

Every query on such a table says for whom it is, right after the name of the table:

```
db.all(Paper for user order .id desc limit 100)                    // all that this person may read
db.all(Paper where .owner == user.id order .id desc limit 100)     // only their own
db.all(Paper for everyone order .id desc limit 50)                 // what anyone may read, also without an account
db.one(Paper for user where .id == id)?                            // 404 if they may not read it
db.one(Paper for user to change where .id == id)?                  // 404 if they may not change it, for the page with the form. Also `to delete`
db.update(Paper for user where .id == id set .text = form.text)    // 0 if they may not
db.delete(Remark for user where .id == id)                         // 0 if they may not
db.insert(Paper { owner: user.id, title: form.title, text: "" })   // a new one of their own
let s = db.insert(Share for user { paper: id, person: friend.id }) // ends in 404 if they may not
```

- A line has `read`, `change .a, .b`, `add` or `delete`, or several of them, like `read, add, delete by .paper`. After `by` comes who: `everyone`, `signed_in` for everyone with an account, a column, or a column of a table that lists people. Whoever may change or delete a row may read it too.
- A column after `by` or `owned by` has a person, or a row of another table that says who may do what. In `by .paper`, `read` is for whoever may read that paper, and `change`, `add` and `delete` for whoever may change something in it.
- `by Share.person` is whoever has a row in `Share` for the same thing. The compiler finds out how the two belong together: here by `Share.paper`, and for a table that has a `paper` itself, by both of those. The list has to be `owned by` the column with the thing that it is for. Otherwise people could let themselves in. And nobody chooses there what they may do themselves: not `add by .person`, but `add by .person where not .can_edit`, or `add by Share.person where .can_edit`. With `change .accepted by .person where not .accepted`, someone accepts an invitation, and then only others may add them, like `add by Share.person where .accepted`.
- `where` compares columns with fixed values: `where .role == Role.Editor and .until > time.now()`. After `by Share.person` these are columns of `Share`, and otherwise of the table itself.
- `for` takes the name from `signed_in(user)` or `public(visitor)`, a parameter like `who: SignedIn?`, or `everyone`. A visitor without an account may do what `everyone` may do.
- A row that someone adds with `for user` has to be theirs, by `owner: user.id` or because they own what it hangs on, or a line with `add` has to let them. And they have to be able to read what it hangs on: nobody adds a remark to a paper that they cannot see. `add by .author` lets everyone add what has them in `author`.
- A table without an owner needs a line with `add`, like `add by .sender` for a message that has a `sender` and a `to`. Only something without people in it that belongs to nothing else can be added without one, like a new team.
- A group has no owner, but lines. Whoever starts it gets the first place in its list:

```
table Team {
  name: Text max 80
  read by Member.person
  change .name by Member.person where .admin
}
table Member owned by team {
  team: Id<Team> cascade
  person: Id<User> cascade
  admin: Bool = false
  unique .team, .person
  read by Member.person
  add, delete by Member.person where .admin
}
route POST "/teams" access signed_in(user) form { name: Text min 1 max 80 } uses db.write {
  let team = db.insert(Team { name: form.name })
  db.insert(Member { team: team.id, person: user.id, admin: true })?
  return redirect("/teams")
}
```

- `any_owner` in the place of `for user` asks nothing. It is for what the app does itself, like `db.update(Paper any_owner where .id == id set .views = .views + 1)`, and for what no line can say, like a link with a secret code. Then the route has to look who may do it. People review every `any_owner`, so do not write it where a line in the table can say the same.
- A table with an `Id<User>` that has no owner and no lines says `owned by nobody`. Then every route decides who may see its rows, and people review that too.
- **Accounts:** `User` has no such lines. Use `.id == user.id`, or `User any_owner` to look up other people. `db.insert(User { ... })` needs neither.

## Database

Columns are written with a leading dot, everything else is an ordinary value:

```
db.one(Post for everyone where .slug == slug)                     // Post?
db.all(Post for user where not (.body contains "x")
       order .created desc, .id limit 50 offset 100)              // [Post]
db.count(Post for user where .status == Status.Open)              // Int
db.insert(Post { author: user.id, slug: s, body: b })             // Post, or Post? if the table has anything unique
db.update(Post for user where .id == id set .body = b, .edits = .edits + 1)  // Int, rows changed
db.delete(Post for user where .id == id)                          // Int, rows deleted
```

- In `where`: comparisons, `and or not`, `.col contains text`, `.col in list`, `value in .tags`, `.col == none`. An optional value that is `none` finds the rows where the column is empty, so take a code or key out first: `.code == query.code?`. When a field of a search can stay empty, every row has to fit then: `(term == "" or .title contains term)`, and for a choice `.kind in kinds`, after `let kinds = if let k = query.kind { [k] } else { Kind.all() }`. In a query, `contains` ignores upper and lower case. Queries cannot look inside JSON: give what you search or sort by a column of its own. Text in a column that another program made sorts by the rules of that database.
- The only functions on a column are `.created.date()` (the day in UTC), `.created.date_in(zone)`, `.price.round(2)`, also as `(.price * 1.055).round(2)`, and for lists `.tags.has_any(list)` and `.tags.has_all(list)`.
- `limit` is required on `db.all`, and never gives more than 10_000 rows. `where` is required on one, update and delete.
- For pages, use `offset`. The database reads all rows that it passes over, so if that is not a fixed number, say how far it goes, at most `100_000`: `limit 50 offset (query.page - 1) * 50 max 5_000`. After that, the list is empty. In a longer list, go on after the last row that someone has seen: `where .id < query.before order .id desc limit 50`.
- In a query, `/` and `%` are optional too: `set .each = .cents / .amount ?? 0`. There is no `%` for a Float there.
- To find a day in a Time column, compare with its start: `.created >= d.start() and .created < d.plus_days(1).start()`. No index helps with `.created.date() == d`, so the compiler only takes that when something else finds the rows. For a zone, the start is `d.at(time_of_day("00:00"), zone)`.
- There are no joins. Load related rows with a second query: `where .id in [p.author for p in posts]`.
- Reading inside a loop is refused. Load everything first, then loop. Writing in a loop is allowed, but slow: keep it short.
- An insert into a table with a `unique` column or line gives `none` if the value or combination is taken: `if let p = db.insert(...) { ... }`. An update that hits a taken value is undone and answered with 409; there is no need to look first.
- A value outside the `min` or `max` of its column is not saved, and answered with 400, also when it is one too many for a stored list. Give the form the same limits, so that the message says what is wrong.
- Setting a `Password` with `db.update` signs that person out everywhere. To keep them signed in, call `auth.login` afterwards.
- Everything a non-GET route does is one transaction. It is undone if the route crashes or answers with an error.
- **Two people at once:** do not load a value, change it and save it, because what someone else saved in between gets lost. The compiler refuses that where it sees it. Let the update itself do it:

```
db.update(Post for user where .id == id set .edits = .edits + 1)
db.update(Post for user where .id == id set .tags = .tags.concat([tag]))                   // adds to a list
db.update(Post for user where .id == id set .tags = .tags.without(tag))                    // takes out every value like this
db.update(Post for user where .id == id set .address.city = city, .address.note = none)    // fields inside a stored `type`
```

  The other fields stay as they are. Where the record around a field is `none`, nothing changes. In a list of records, one record cannot be reached like this.
- When a new value needs more than that, load the row with `lock`, the last word in the query: `let p = db.one(Post for user to change where .id == id lock)?`. Then calculate and save. Until this request is done, others wait before they change or lock that row. It works on `db.one` and `db.all`, and needs `uses db.read, db.write`. Use it in every route that calculates this value. The compiler asks for it where a row is saved with something that was worked out from what it had, also when functions lie in between, and when it is only the next state: `if task.state == State.Open { State.Busy } else { State.Done }`. When a route locks several rows, load them with one `db.all` that has an `order`. Two requests that wait for each other's rows cannot both go on, and one of them is answered with 409.
- Looking first and then saving has the same problem: two people can both see that there is one place left, and both take it. So load the row that they share with `lock` before you look: `let course = db.one(Course where .id == id lock)?`, then `if db.count(Booking where .course == id) >= course.places { return bad_request("Full.") }`, and then `db.insert(...)`. The same goes for spending what is left, and for a new number, like `db.max(Invoice .number)` plus 1. An update can also ask for it itself: `db.update(Course where .id == id and .taken < .places set .taken = .taken + 1)` gives 0 when it is full. Where there can only be one, `unique` in the table is enough. The compiler asks for one of these.
- While someone has a form open, nothing can be locked. Give the table `version: Int = 1`, send that along in the form, and count it up: `db.update(Page where .id == id and .version == form.version set .text = form.text, .version = .version + 1)` gives 0 if someone else was faster. A `Bool` or an enum cannot do that, because it can be the same again.

### Searching, and one condition for several queries

```
route GET "/search" access signed_in(user) query { q: Text? max 100, page: Int? min 1 max 500 } uses db.read {
  let words = [w for w in (query.q ?? "").split(" ") if w != ""]
  let found = Paper for user where all(.title contains w or .text contains w for w in words)
  let papers = db.all(found order .id desc limit 20 offset ((query.page ?? 1) - 1) * 20 max 10_000)
  return page("{db.count(found)} papers", <main><ul>{for p in papers { <li>{p.title}</li> }}</ul></main>)
}
```

- `all(... for w in words)` finds the rows where this is true for every word, and `any(...)` those where it is for one at least. So without words, `all` finds every row. It can end with an `if`: `for w in words if w.len() > 1`.
- In a query, this goes through a list of plain values, or through a column that is a list: `any(t contains part for t in .tags)`. Nothing can be done with a value there but comparing it, so make the list ready before the query.
- `let found = Paper for user where ...` loads nothing. It is a name for these rows, and every query that uses it has all of this in it: `db.all(found order .id desc limit 20)`, `db.count(found)`, `db.sum(found .price)`, `db.group(found into ...)`, `db.one(found)`, `db.update(found set ...)` and `db.delete(found)`. A query can ask for more: `db.count(found where .public)`, and so can another name: `let open = found where .public`. So the rows on a page, how many there are and what they add up to always go by the same condition.
- Search in the database, and not in a list with all rows. That works until there are more rows than fit in it.

### Totals

```
db.sum(Sale for user .cents where .shop == id)              // the type of the column, 0 if there are no rows
db.sum(Sale for user .cents * .amount where .shop == id)    // columns can be calculated with
db.avg(Sale for user .cents where .shop == id)              // Float?, none if there are no rows
db.min(Sale for user .day)   db.max(Sale for user .day)     // none if there are no rows
```

For totals per something, or several at once, declare a `type` and fill it with `db.group`:

```
type PerDay { day: Date, n: Int, cents: Int }

db.group(Sale for user into PerDay { day: .created.date(), n: count(), cents: sum(.cents) }
         where .shop == id order .day desc limit 31)                      // [PerDay]
```

- Each field is a column to group by (`.status`, `.created.date()`, or `.created.date_in(zone)`), or a total: `count()`, `sum(.x)`, `avg(.x)`, `min(.x)`, `max(.x)`. `order` uses the field names of the type.
- Without a column to group by there is exactly one row, and no `limit` is needed. Then `avg`, `min` and `max` can be `none`, so declare those fields optional.
- Do not load rows only to count or add them up.
- `db.all` loads whole rows. For a long list that needs little of them, `db.group` can load just a few columns, when one of them is `unique`: `db.group(Post for everyone into Listed { slug: .slug, title: .title } order .slug limit 10_000)`.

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
- For several choices, use a list: `colors: [Color] max 3`, or `tags: [Text max 20] min 1 max 5`. It takes every input with that name, like `{for c in Color.all() { <label><input type="checkbox" name="colors" value={c} checked={c in chosen}/> {c}</label> }}` or a `<select name="colors" multiple>`. Empty ones are left out, and nothing chosen gives an empty list.
- Text of several lines comes from `<textarea name="body">{post.body}</textarea>`. A page shows its line breaks where the style says `white-space: pre-wrap`.
- Path parameters are `Id<Table>`, `Int` or `Text`, and fill a whole segment, which is never empty. An Id or an Int only fits a number, and an Int only one within its limits, which it needs: `"/weeks/{n: Int min 1 max 53}"`. What nobody else may see, like a token, does not go in a path, but in `query` or `form`: paths are written to the log when a request fails. A last one of type `[Text]` takes all the rest of the path, at least one segment: `route GET "/docs/{path: [Text]}"`. A link to it can have a list too: `href="/docs/{path}"`. When several routes fit, fixed text wins from a parameter, and a parameter from the rest.
- `access` is required: `public`, `public(visitor)`, `signed_in(user)`, `signed_in(user) when condition`, or `signed_by(...)`, see What other services send.
- With `public(visitor)` anyone may come in, and `visitor` is `SignedIn?`. Use `if let user = visitor { ... }` for things like a menu or owner controls.
- Input is one of `query { }` (GET), `form { }` or `body { }` (JSON). Read it as `query.x`, `form.x`, `body.x`. Text needs a `max`, and a number both a `min` and a `max`. Otherwise someone orders -5 pieces, or so many that nothing can add them up. Bad input is answered with 400 before your code runs. An unchecked checkbox is `false`. A Bool also takes `true`, `yes`, `1`, `false`, `no` and `0`. An optional field that is missing or empty (`?q=`, `<option value="">`) is `none`, and so is an `Upload?` when no file was chosen.
- JSON can be nested: `type Line { sku: Text max 20, count: Int min 1 max 99 }` and `body { lines: [Line] min 1 max 50 }`. Every number, Text and list in it needs its limits. A field that is not optional must be there, with the right kind of value. Fields that are not declared are ignored.
- In JSON, an Id is a number, a Time is a number (whole seconds since 1970, only the key of a lookup table keeps its fraction), and a Decimal is sent as text (`"19.99"`), because many programs read numbers as Float. What comes in can have an Id and a Decimal as a number or as text. Dates, choices and languages look as they do everywhere.
- GET routes cannot use `db.write`, `auth`, `cookies`, `http.write` or `mail`, because browsers and mail programs open links by themselves. Use a POST route and a form. A form needs no secret token, because the server refuses what other sites make a browser send. Other programs can post to the same routes.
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
| `file(photo.file)` | A file that a column keeps, see Files from visitors |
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
- An attribute, and a part of an address, need a value. For one that can be missing, say what to write then: `value={note ?? ""}` for a Text, and `value={if let d = due { "{d}" } else { "" }}` for others. Only directly in a page, an `if` needs no `else`.
- Addresses start with a fixed path, and the route or file must exist: `href="/posts/{p.id}"`. Outside links are written in full, or come from `url.parse`: `if let u = url.parse(text) { <a href={u}>link</a> }`.
- Every `{value}` inside an address is encoded for you, also after `?`: `href="/?q={search}&page={n}"` is right for any text. A list is repeated: `href="/items?tag={tags}"` becomes `/items?tag=a&tag=b`, and an empty one is read as empty. Only names in that route's `query` can be used, and the required ones must be there. Do not encode or replace anything yourself. In a path, a value that is empty, `.` or `..` becomes `%00`, which is never found, so no value can lead to another page or site than the one you wrote. The address must be written where it is used: a `Text` variable or parameter cannot be an `href`, `action` or `redirect`. A `Url` can be an `href`, `src` or `cite`. To share form fields between pages, put the inputs in a function and write each `<form>` in place.
- A form's inputs must match the fields of the route it submits to, and only a list takes more than one value. A `<button name="to" value={x}>` counts as one too. Inputs that a function makes are not checked, so look at those yourself. A `Secret` needs `type="password"`, and an `Image` or `Upload` `type="file"`. Browsers do not send an input that is `disabled`, so use `readonly`. In a form without `method="post"` they drop what comes after `?` in the `action`, so use a hidden input.
- **People who cannot see the page** have it read to them, and that needs words. So every field has a label, `<label>Title <input name="title"/></label>`, or `<label for="t">Title</label>` and the `id="t"` on the field. A label is only for the first field in it. Where there is no room for one, use `aria-label="Search"`. A `placeholder` is not enough. Every button and link has text in it, or an `aria-label`. Every `<img>` has an `alt` that says what it shows, and `alt=""` if it is only there for its looks.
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
  let posts = db.group(Post for everyone into Listed { slug: .slug } order .slug limit 10_000)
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
- A `.css` file in there is not part of any page, and no page can link to one: styles go in a `style` block.
- Nothing in there is secret, so never put a key in one of these files.
- Names have letters without accents, digits, `-`, `_` and `.`, and no spaces. Files and folders that start with a dot are left out, except a folder `.well-known`. All files together can be 100 MB.
- Pictures, video and sound can also have an `https://` address. Styles and fonts cannot, so put a font in `public`: `@font-face { font-family: "Inter"; src: url("/inter.woff2") }`.

## Files from visitors

```
table Photo owned by owner { owner: Id<User> cascade title: Text max 80 file: File }
route GET "/photos/new" access signed_in(user) {
  return page("New photo", <form method="post" action="/photos">
    <label>Title <input name="title"/></label>
    <label>Picture <input name="picture" type="file" accept="image/*"/></label>
    <button>Send</button>
  </form>)
}
route POST "/photos" access signed_in(user) form { title: Text max 80, picture: Image max 5_000_000 } uses db.write {
  let p = db.insert(Photo { owner: user.id, title: form.title, file: form.picture })
  return redirect("/photos/{p.id}")
}
route GET "/photos/{id: Id<Photo>}" access signed_in(user) uses db.read {
  let p = db.one(Photo for user where .id == id)?
  return page(p.title, <main><img src="/photos/{p.id}/file" alt={p.title}/></main>)
}
route GET "/photos/{id: Id<Photo>}/file" access signed_in(user) uses db.read {
  return file(db.one(Photo for user where .id == id)?.file)
}
```

- `Image` takes a PNG, JPEG, GIF, WebP or AVIF, and looks inside the file for that. `Upload` takes any file. Both need a `max` in bytes, of at most `25_000_000`. Several files are a list, `papers: [Upload max 1_000_000] max 5`, with `<input type="file" name="papers" multiple/>`. All files of one form together can be 100 MB. The form gets its `enctype` by itself.
- A column keeps a `File`. Give it the `Image` or `Upload` of a form, or the `File` of another row. The files are in the database, so a backup has them too. One that no row has any more is removed by itself, within two hours.
- `file(p.file)` sends one. That route decides who gets it, so look up its row like on any other page. Browsers ask each time whether it is still the same, so a new picture can have the address of the old one. Browsers show pictures, video and sound. Everything else is saved, because the file of a stranger could have a script in it.
- What a form has can also be asked: `form.picture.name()`, `.kind()`, like `image/png` or `application/pdf`, which comes from what is in the file and not from what the browser says, `.size()` in bytes, and `.text()`, a `Text?` that is there if the file is text, such as a CSV file.
- Files stay as they are. A photo from a phone often says where it was taken, so tell people when others can open it.

## Headers and cookies

```
fn languages() -> [Language] { return [language("en"), language("nl")] }
fn speaks() -> Language uses request {
  if let picked = (cookie.get("language") ?? "").to_language() {
    if picked in languages() { return picked }
  }
  return request.language(languages())
}
route POST "/language" access public form { to: Language } uses cookies {
  cookie.set("language", "{form.to}", 365)
  return redirect("/login")
}
```

- `request.language([...])` gives the one of these languages that the visitor's browser likes best, or else the first. Someone who asks for `nl-BE` gets `nl`.
- `request.header("user-agent")` is a `Text?`, and `request.bearer()` a `Secret?`: the key in `Authorization: Bearer ...`, to check with `settings.api_key.equals(key)`. A visitor can send any header, so none of the others says who someone is.
- `cookie.set(name, text, days)` keeps up to 3500 bytes for up to 400 days, `cookie.get(name)` is a `Text?`, and there is `cookie.remove(name)`. Only this site gets them. People can change what is in them, so what they must not change belongs in the database. An answer that is an error sets no cookies. `oplang explain` lists every cookie and how long it stays.
- The names of headers and cookies are written in place, in small letters.

## Accounts

Signing in needs `table User` with `email: Email unique` and `password: Password`. Who is not signed in is sent to `/login`, if that route exists, when opening a page in a browser, and gets 401 otherwise. A program signs in like a browser: it posts the login form and keeps the cookie. `auth.login` already limits guessing, to 10 tries per visitor and account in 5 minutes. After that the answer is status 429. A `Password` that another program stored works too, if it is an Argon2 hash that takes at most 128 MB to check, and at most a quarter of the server's memory.

```
route GET "/login" access public {
  return page("Sign in", <form method="post" action="/login">
    <label>Email <input name="email" type="email"/></label>
    <label>Password <input name="password" type="password"/></label>
    <label><input name="remember" type="checkbox"/> Keep me signed in on this device</label>
    <button>Sign in</button>
  </form>)
}
route POST "/login" access public form { email: Email, password: Secret, remember: Bool } uses auth {
  if auth.login(form.email, form.password, form.remember) { return redirect("/tasks") }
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

Someone stays signed in until the browser closes, and for 16 hours at most. With `true` as the last value of `auth.login`, it is 30 days. That is for them to say, so ask with a box like this one, and do not tick it for them.

A forgotten password needs mail, see Mail:

```
route POST "/forgot" access public form { email: Email } uses db.read, auth, mail {
  if let user = db.one(User any_owner where .email == form.email) {
    let token = auth.token(user.id, "reset password", 60)
    mail.send(user.email, "A new password", <p><a href="/reset?token={token}">Choose a new password</a></p>)
  }
  return page("Sent", <main>If this address has an account, there is mail for it.</main>)
}
route GET "/reset" access public query { token: Text max 100 } {
  return page("New password", <form method="post" action="/reset">
    <input type="hidden" name="token" value={query.token}/>
    <label>New password <input name="password" type="password" minlength="10"/></label>
    <button>Save</button>
  </form>)
}
route POST "/reset" access public form { token: Text max 100, password: Secret min 10 } uses db.write, auth {
  let user = auth.redeem(form.token, "reset password")?
  let hash = password.hash(form.password)
  db.update(User where .id == user.id set .password = hash)
  return redirect("/login")
}
```

In the same way, a link can let someone in without a password:

```
route POST "/link" access public form { email: Email } uses db.read, auth, mail {
  if let user = db.one(User any_owner where .email == form.email) {
    let token = auth.token(user.id, "sign in as {form.email}", 15)
    mail.send(user.email, "Sign in", <p><a href="/enter?token={token}&email={form.email}">Sign in</a></p>)
  }
  return page("Sent", <main>If this address has an account, there is mail for it.</main>)
}
route GET "/enter" access public query { token: Text max 100, email: Email } {
  return page("Sign in", <form method="post" action="/enter">
    <input type="hidden" name="token" value={query.token}/><input type="hidden" name="email" value={query.email}/>
    <label><input name="remember" type="checkbox"/> Keep me signed in on this device</label>
    <button>Sign in as {query.email}</button>
  </form>)
}
route POST "/enter" access public form { token: Text max 100, email: Email, remember: Bool } uses db.write, auth {
  let user = auth.redeem(form.token, "sign in as {form.email}")?
  if not user.confirmed { db.update(User where .id == user.id set .confirmed = true, .password = password.none()) }
  auth.sign_in(user, form.remember)
  return redirect("/tasks")
}
```

- **A token shows that someone reads the mail at an address, and not that the account is theirs.** Anyone can have signed up with that address, and knows the password then. So `/enter` takes the password away when nobody has confirmed the address yet, with `confirmed: Bool = false` in `User`. And a route that confirms an address, changes it, or makes someone an admin is only for who is signed in to that account, like `/email/confirm` below.
- `auth.sign_in(user, remember)` signs in a `SignedIn`, which only a token gives, or the session that someone already has. The page says as whom, and because the address is part of what the token is for, that is always true. Otherwise someone could send people a link into an account of their own, and read what they write there.
- For accounts that only work with such links, let people join in the same way, with `db.insert(User { email: form.email, password: password.none() })` in the place of `db.one(...)`. No password fits that one.
- `auth.token(user.id, "what it is for", minutes)` makes a token for one person, for at most 30 days. Whoever sends it back got the message that it was in. `auth.redeem(token, "what it is for")` uses it up and gives that person, a `SignedIn?`. A token has 64 letters and digits, works once, and only for the thing in that text, which is written in place and the same on both sides. A new token does not end the ones before it. When a route ends in an error, its token still works.
- Whoever has a token gets into that account. So it can only be written inside `mail.send(...)`, to the address of that account, or inside a call to a `service` that passes it on, for example as a text message. And the id has to be the `.id` of a `User`, like the one that `db.one(User any_owner ...)` finds or `db.insert(User { ... })` gives, and not one from a form or another row.
- When a token is about a value, put that in the text, and send it along. Only whoever reads the mail at a new address can then make it theirs:

```
route POST "/email" access signed_in(user) form { email: Email } uses auth, mail {
  let token = auth.token(user.id, "change address to {form.email}", 60)
  mail.send(form.email, "Your new address", <p><a href="/email?token={token}&email={form.email}">Use this address</a></p>)
  return page("Sent", <main>There is mail for {form.email}.</main>)
}
route GET "/email" access signed_in(user) query { token: Text max 100, email: Email } {
  return page("New address", <form method="post" action="/email/confirm">
    <input type="hidden" name="token" value={query.token}/><input type="hidden" name="email" value={query.email}/><button>Use {query.email}</button>
  </form>)
}
route POST "/email/confirm" access signed_in(me) form { token: Text max 100, email: Email } uses db.write, auth {
  let user = auth.redeem(form.token, "change address to {form.email}")?
  if user.id != me.id { return forbidden() }
  db.update(User where .id == user.id set .email = form.email, .confirmed = true)
  return redirect("/tasks")
}
```

- A new password signs that person out everywhere and ends their tokens, also when another program sets it. A new email address ends the tokens too.
- To know that an address is theirs, send a token for `"confirm address"` to `user.email` after signing up, and set `.confirmed = true` in the same way, also after `if user.id != me.id { return forbidden() }`. Let the link open a page with a button, as above, because mail programs open links by themselves. Someone who opens it on another device signs in there first. Or make both routes `public`, and let the page ask for the password too: `if not auth.login(user.email, form.password) { return bad_request("The password is wrong.") }`.
- Until then, anyone can sign up with an address that is not theirs. So where the address says who someone is, ask for both: `when user.confirmed and user.email == settings.owner`, or `if user.confirmed and user.email.ends_with("@example.com") { ... }`. To send everyone else away, put both in one condition: `if not (user.confirmed and user.email == settings.owner) { return forbidden() }`. A route that changes the address needs a token for the new one, as above, or also sets `.confirmed = .confirmed and .email == form.email`. Do not make someone an admin for their address when they sign up, but in the route that takes the token: `set .confirmed = true, .admin = user.email == settings.owner`. Find an invitation by a code that was sent there, and not by the address: `db.one(Invite where .code == form.code)`, with `random.token()` in `.code`. Anything else that is found by the address needs `if not user.confirmed { return forbidden() }` before it, like `db.all(Order where .email == user.email limit 50)`. The compiler looks after all this.
- Answer the same whether or not there is an account, as `/forgot` does.
- Someone who comes back by a link on another site, such as after paying there, is still signed in.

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
- `./oplang deploy you@server example.com <folder>` puts a program online, with its database and HTTPS, and later updates it there. Its settings come from a file `.env.example.com`, which also stays out of git. `./oplang backup`, `restore`, `move` and `remove` save a site there, put a backup back, take it to another server and take it off. All of these change a real server or hold what people have saved, so only run them when the person asks for it and says which server and domain. `restore` and `remove` want the domain typed before they take anything away: leave that to the person.
- Without `deploy`, `oplang build` makes one program. Run it with `migrate`, which makes and updates the tables, and then with `serve`. Next to these settings it needs `DATABASE_URL`, `OP_URL` when it gives out whole addresses, and for mail what is in Mail. HTTPS comes from a proxy in front of it.
- A test does not see the server, so there a setting has its default. For one without, let the function take the value as a parameter.

A `SecretKey` has 16 to 200 characters, unless it has a `min` or `max` of its own. A longer one also needs that `max` on the `Secret` field that it is compared with. It cannot be shown, logged, saved or compared with `==`, and it is never optional and has no default. The only place that it can be sent to is a service, see Other services. Never write a key in the code, not even in a comment, and never ask a person to tell you one: say that they can make it with `openssl rand -hex 32`. A function or route that reads a key needs `uses secrets`. There are three things to do with one there:

```
// Sign something. Only this program can make this link, and anyone who has it can read one note.
route GET "/notes/{id: Id<Note>}/share" access signed_in(user) uses db.read, secrets {
  let note = db.one(Note for user where .id == id)?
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
- Only programs written in OPlang can check a signature of `sign`, and only with the same key. For what other services sign, see below.

## Other services

```
settings { github_key: SecretKey }
service github "https://api.github.com" { "authorization": "Bearer {settings.github_key}" }

type Repo { name: Text, about: Text? as "description", stars: Int as "stargazers_count" }

route GET "/repos/{owner: Text}/{name: Text}" access public uses http.read {
  let answer = github.get("/repos/{owner}/{name}")
  if answer.status() == 404 { return not_found() }
  if let repo = answer.read(Repo) {
    return page(repo.name, <main>{repo.about ?? "No description"}, {repo.stars} stars</main>)
  }
  return with_status(503, page("Later", <main>GitHub does not answer. Try again soon.</main>))
}
```

- A program can only call the services that it declares. The address is written in place, or is a setting of the type Text: `service pay settings.pay_url`. It starts with `https://`, except for a server on your own computer or network.
- After it come the headers that every call has. The values are fixed text and settings, and this is the only place where a `SecretKey` goes out. A header for a key, like `authorization`, `x-api-key` or `cookie`, needs a `SecretKey` in it. If what goes there is no secret, let the name of its setting say so, like `public_user`. A service that wants a name and a password gets `"authorization": basic("{settings.pay_name}:{settings.pay_key}")`.
- `github.get(path)` and `github.delete(path)` send nothing else. `github.post(path, value)`, `put` and `patch` send JSON, and `github.post_form(path, {"name": form.name})` sends a form. The path is written in place, and every value in it is encoded.
- An answer has a `status()`, which is 0 if there was none, `ok()` for 200 to 299, and `text()`, a `Text?`. `answer.read(Repo)` reads JSON as a `type`, and `answer.read([Repo])` a list of them. Both give an optional: `none` when the answer is not `ok()`, or does not have what the type says, and then the log says what is missing. `answer.read_error(Problem)` reads what comes with an error. Declare only the fields that you need. A Text in such a type can do without `max`.
- A call takes at most 10 seconds and an answer has at most 5 MB. A redirect is an answer like any other. The visitor waits, so keep what you need often in a table, and renew it in a route like `/jobs/report` above, which something outside calls every hour.
- What a service did stays done when the route fails later. So call it last, and give it an id of your own to recognize the same order twice, if it takes one in what you send. Headers are the same in every call.
- After such a call, other than a `get`, the route goes on to its end so that it can save what came out of it, also when the visitor leaves or the server is busy. Then there may be no time or room for a further call. That one is left out, and its `status()` is 0. So save what the first one did before you make the next.
- A row that a route changes stays locked until the route ends, so also during every call after that. When many people change the same row, like the one that says how many of a product are left, they would all wait for each other's calls. So make no further call after changing it: save what is left to do, and let a route like `/jobs/report` do it.

## What other services send

```
settings { stripe_hook: SecretKey }
table Order { paid: Bool = false }
type Event { kind: Text max 100 as "type", data: EventData }
type EventData { object: Checkout }
type Checkout { order: Id<Order>? as "client_reference_id" }

route POST "/hooks/stripe" access signed_by(stripe, settings.stripe_hook) body Event uses db.write, log {
  if body.kind == "checkout.session.completed" {
    let order = body.data.object.order?
    if db.update(Order where .id == order and not .paid set .paid = true) == 1 { log.info("Order {order} is paid") }
  }
  return plain_text("ok")
}
```

- `signed_by(way, key)` lets in only what was signed with that key, and nobody else. The key comes from `settings`, and it is the one that the service shows for this, often called a signing secret. It needs no `uses secrets`. Numbers in such a message need no `min` and `max`.
- The ways are `stripe`, `slack` and `standard`, which is what standardwebhooks.com says and many services do. For others, it is the name of the header that has an HMAC-SHA256 of the message, in hex or base64: `signed_by("x-hub-signature-256", settings.github_hook)`.
- Services send a message again when they are not sure that it arrived. So do everything only once, as above, or keep the id of the message in a `unique` column, and answer a second one with success. Someone who gets hold of a message cannot use it later: after 5 minutes it is refused, except with a header of its own, which does not say when it was signed.

## Mail

```
settings { office: Email }
route POST "/contact" access public form { from: Email, text: Text max 2000 } uses mail {
  mail.send(settings.office, "A question from {form.from}", <><p>{form.text}</p><p><a href="mailto:{form.from}">Answer</a></p></>)
  return redirect("/login")
}
```

- `mail.send(to, subject, html)` sends to an `Email`. People who do not see markup get the same as plain text. Links to your own pages become whole addresses. There are no styles in mail yet. An address that the program knows is a setting, like `settings.office`.
- Mail goes out when the route has ended well, so an error sends none. When the mail server does not answer, it is tried again for two days. After that it is gone, and the log says so.
- The server needs `OP_MAIL=smtps://name:password@smtp.example.com`, `OP_MAIL_FROM="Shop <hello@example.com>"` and `OP_URL`. While trying things out, `OP_MAIL=log` writes mail to the log instead.
- When a `public` route sends mail, the server limits it: 10 times in 5 minutes for each visitor, and 10 messages for each address. Such a route also always takes about the same time, so that nobody can tell from that who has an account. With `signed_in`, each person can send 10 messages in 5 minutes to the same address, and 100 in all. What goes to an address from `settings` does not count, and neither does what a service asks for with `signed_by`.
- When there are too many for one address, that mail is left out and the route goes on. `mail.send` gives `false` then, so `if not mail.send(...) { ... }` can say so. `true` means that it goes out, and not that it arrived. In a `public` route it always gives `true`, because the answer would tell who has an account.
- With more than 100 in all, the whole request ends with status 429, and nothing of it is saved or sent. So a loop over 200 people sends nothing. Only after a call to a service, which nobody can take back, a mail that is too much is left out instead, with `false`.
- Only a route for people that someone picked can write to everyone: `when user.admin` for a `Bool` that is not on from the start, `when user.role == Role.Editor` for a choice that nobody starts with, `when user.confirmed and user.email == settings.owner`, or the same with `user.email.ends_with("@example.com")`. What everyone can get picks nobody: when a `public` route, or one for every signed-in person, sets `.confirmed = true` or makes accounts with `role: Role.Editor`, then `when user.confirmed` and `when user.role == Role.Editor` keep the limit. Such a route may set it after it has asked for someone who was picked, like `if not user.admin { return forbidden() }`. `explain` says which routes send any number of mails.

## Habits from other languages that do not work here

Every line on the left is refused. Write the right side.

| Not this | This |
| --- | --- |
| `let s = "Hi " + form.title` | `let s = "Hi {form.title}"` |
| `let s = 'text'` | `let s = "text"` |
| `let n = notes[0]` | `let n = notes.get(0)` |
| `if user.email contains "@example.com" { return not_found() }` | `if user.email.ends_with("@example.com") { return not_found() }` |
| `let m = {a: 1}` | `let m = {"a": 1}` |
| `let m = {"a": 1} let n = m["a"]` | `let m = {"a": 1} let n = m.get("a")` |
| `var m = {"a": 1} m["b"] = 2` | `let m = {"a": 1, "b": 2}` |
| `let g = notes.group_by(n => n.title)` | `let g = [n for n in notes group n.title]` |
| `let n = notes.length` | `let n = notes.len()` |
| `let t = notes.map(n => n.title)` | `let t = [n.title for n in notes]` |
| `if notes.every(n => n.views > 1) { return not_found() }` | `if all(n.views > 1 for n in notes) { return not_found() }` |
| `let t: Text? = null` | `let t: Text? = none` |
| `let s = form.on ? "a" : "b"` | `let s = if form.on { "a" } else { "b" }` |
| `if form.on && not form.on { return not_found() }` | `if form.on and not form.on { return not_found() }` |
| `if form.title.contains("a") { return not_found() }` | `if form.title contains "a" { return not_found() }` |
| `let n = 0 n = n + 1` | `var n = 0 n = n + 1` |
| `var n = 0 n += 1` | `var n = 0 n = n + 1` |
| `for i in 0..10 { log.info("{i}") }` | `for i in range(0, 10) { log.info("{i}") }` |
| `for i, n in notes { log.info("{i} {n.title}") }` | `for i in range(0, notes.len()) { log.info("{i} {notes.get(i)?.title}") }` |
| `let d: Date = "2026-01-31"` | `let d = date("2026-01-31")` |
| `let each: Int = 100 / notes.len()` | `let each = 100 / notes.len() ?? 0` |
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
| `let h = <input name="q" placeholder="Search"/>` | `let h = <input name="q" aria-label="Search"/>` |
| `let h = <p>{form.on}</p>` | `let h = <p>{if form.on { "yes" } else { "no" }}</p>` |
| `fn twice(n) { return n * 2 }` | `fn twice(n: Int) -> Int { return n * 2 }` |
| `let l = notes.sort()` | `let l = [n for n in notes order n.title]` |
| `let l = [1] + [2]` | `let l = [1].concat([2])` |
| `let n = db.count(Note .views)` | `let n = db.sum(Note for user .views)` |
| `let n = db.all(Note limit 5)` | `let n = db.all(Note for user limit 5)` |
| `db.update(Note where .title == "a" set .views = 1)` | `db.update(Note for user where .title == "a" set .views = 1)` |
| `import "notes"` | `// all files are already one program` |
| `let name = process.env.SHOP_NAME` | `let name = settings.shop_name` |

Also: `${x}` is a dollar sign followed by the value, so write `{x}`. There is no `try`, `null`, `class`, `async`, `await`, `while` or `fetch`.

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
program   = { table | type | enum | settings | service | fn | route | style | test } ;
table     = "table" Name [ "owned" "by" ( name | "nobody" ) ] "{" { field | ( "index" | "unique" ) columns | line } "}" ;
line      = may { "," may } "by" ( "everyone" | "signed_in" | "." name | Name "." name ) [ "where" expr ] ;
may       = "read" | "change" "." name { "," "." name } | "add" | "delete" ;
type      = "type" Name "{" { field } "}" ;
enum      = "enum" Name "{" { Name } "}" ;
settings  = "settings" "{" { field } "}" ;
service   = "service" name expr [ "{" { string ":" expr } "}" ] ;          (* expr: a string without values, or settings.name *)
field     = name ":" kind { limit | "unique" | "cascade" | "=" expr | "as" string } ;
limit     = ( "min" | "max" ) [ "-" ] ( int | float ) ;
kind      = ( Name | "Id" "<" Name ">" | "Decimal" "<" int ">" | "Map" "<" kind "," kind ">" | "[" kind { limit } "]" ) [ "?" ] ;
columns   = "." name [ "desc" ] { "," "." name [ "desc" ] } ;
fn        = "fn" name "(" [ name ":" kind { "," name ":" kind } ] ")" [ "->" kind ] [ uses ] block ;
uses      = "uses" effect { "," effect } ;
route     = "route" METHOD path { access | input | uses } block ;
path      = '"' { "/" ( text | "{" name ":" kind { limit } "}" ) } '"' ;  (* a kind here is Id<Name>, Int or Text, or [Text] at the end *)
access    = "access" ( "public" [ "(" name ")" ] | "signed_in" "(" name ")" [ "when" expr ] | "signed_by" "(" ( name | string ) "," expr ")" ) ;
input     = ( "query" | "form" | "body" ) ( Name | "{" { field } "}" ) ;
style     = "style" '"""' css '"""' ;
test      = "test" string "{" { "assert" expr } "}" ;

block     = "{" { statement } "}" ;
statement = ( "let" | "var" ) name [ ":" kind ] "=" expr
          | "let" name "=" ( rows [ "where" expr ] | name "where" expr )  (* a name for rows, which a query then starts with *)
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
          | ( "all" | "any" ) "(" expr "for" turns { "for" turns } [ "if" expr ] ")"
          | Name "{" [ name ":" expr { "," name ":" expr } ] "}"
          | choice
          | "match" expr "{" { ( Name "." Name | "else" ) "=>" expr } "}"
          | query | html | xml ;
choice    = "if" cond "{" expr "}" "else" ( "{" expr "}" | choice ) ;
key       = expr [ "desc" ] ;
string    = '"' { text | "{" expr "}" } '"' | '"""' text '"""' ;

(* the parts of a query come in this order *)
query     = "db." name "(" ( rows | name ) [ expr ]
            [ [ "into" Name ] "{" name ":" expr { "," name ":" expr } "}" ]
            [ "where" expr ] [ "set" change { "," change } ]
            [ "order" columns ] [ "limit" expr ] [ "offset" expr [ "max" int ] ] [ "lock" ] ")" ;
rows      = Name [ "any_owner" | "for" ( name | "everyone" ) [ "to" ( "change" | "delete" ) ] ] ;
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

Browser scripts, background jobs, joins, packages, databases other than Postgres.
