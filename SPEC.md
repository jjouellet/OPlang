# OPlang: spec v0

A programming language and web framework, built as one thing, for AI to write.
Status: a first version works. The language itself is described in [GUIDE.md](GUIDE.md); this file records why it is the way it is.

## Rules that settle arguments

1. **The compiler is the reviewer.** No human reads the code, so anything we care about must be checked by the compiler, not left to convention.
2. **Secure by default.** If security and speed conflict, security wins, and we look for a way to do the check at compile time so it costs nothing at runtime.
3. **One way to do each thing.** Fewer choices means fewer AI mistakes and retries.
4. **Familiar syntax, strict meaning.** Models already know braces, functions and types. The new part is what the compiler refuses.

## What it looks like

```
table Note owned by owner {
  owner: Id<User> cascade
  title: Text max 200
  body: Text max 10_000
}

route GET "/notes/{id: Id<Note>}" access signed_in(user) uses db.read {
  let note = db.one(Note where .id == id and .owner == user.id)?
  return page(note.title, <article><h1>{note.title}</h1><p>{note.body}</p></article>)
}
```

- Leaving out `access` is a compile error. Public routes must say `public`.
- Leaving out `.owner == user.id` is a compile error, because notes belong to someone.
- Writing to the database here is a compile error, because the route only declares `db.read`, and because it is a GET.
- `note.body` is escaped automatically. Text cannot become HTML by accident.

## Design decisions

| Area | Decision | Why |
| --- | --- | --- |
| Output | Compiles to Rust, then to one native binary | Mature optimizer, and a second memory safety check on what we generate |
| Memory | No garbage collector. Each request gets its own memory block, freed all at once. Values never change, so all generated Rust types are plain copies and ownership never comes up | Speed without making the AI manage lifetimes |
| Shared state | Only through explicit, typed stores | No data races |
| Errors | Returned values that must be handled. No exceptions, no null | AI tends to hide exceptions |
| Side effects | Declared in every function signature | Shows exactly what code can touch |
| Database | Postgres first. Queries are checked against the schema at compile time | Bad queries fail before they ship |
| Input | Forms, addresses and JSON are read into declared types. A wrong kind, a missing or repeated field, or too much of anything is refused before the route runs | Nobody has to remember to check |
| Stored lists and JSON | Have a declared type too. The database gets a rule made from that type, and keeps out what the program could not read, whoever writes it. Names of zones and languages are looked up by a small function next to the tables | One bad row would break every page that lists it. A rule with 400 names in it would make every save slower |
| Changing part of them | `set .tags = .tags.concat([x])` and `set .address.city = x` are changes that the database makes itself, to what it has at that moment. For anything else there is `lock` | Load, change and save loses what someone else saved in between, and no test with one visitor shows it |
| Patterns in text | Written in place, and checked by the compiler with the library that later runs them. That library never tries again from an earlier place. The size of a pattern times the length of a text has a limit, and so has the memory for what it remembers | Elsewhere, one odd text can keep a pattern busy for years |
| Languages | How 94 languages write dates, numbers and amounts is part of the runtime, taken from the Unicode CLDR and compared with what browsers make of it | The answer must not depend on the server |
| Settings of a server | Declared with a type, like input. The server reads them before it does anything else, and does not start when one is missing or wrong. A key cannot become text: a program can sign with it, check a signature, and ask whether a visitor sent the same one | The other ways end with a password that was meant for testing, or with a key in a log |
| Fixed files | The folder `public` becomes part of the program. Every address in a page or style is checked, and gets the version of its file | One file to put on a server, no path that leads elsewhere, and browsers can keep everything until it changes |
| What went wrong | The same message as a page for people, which a program can design itself, and as JSON for other programs | Each can read it, and nobody has to write it twice |
| Money | `Decimal<2>` is exact, and how many decimals it has is part of the type. Rounding is always written out, and dividing says how many decimals to keep | Floats lose cents, and hidden rounding is where sums go wrong |
| Time | A moment has no zone. Showing it, or reading a day and a time, always names one. The rules of all zones are built into the program | "Which day is it?" has no answer without a zone, and the answer must not depend on the server |
| Order of text | By character, in the program and in the columns that it makes. Columns that were there before keep the order of their database | A sorted list must not depend on how the server was set up |
| Defaults | Written by the program with every insert. `migrate` uses them only to fill rows that are there already | The database would go on using the old one after a change |
| Web pages | Server-rendered HTML first, browser interactivity second | Fast, and a smaller first version |
| Compiler errors | Structured data with a suggested fix | Fewer AI retries |
| Learning it | One instruction file kept in step with the compiler | Models have no training data for it |

## Security

| Threat | Defense |
| --- | --- |
| SQL injection, cross-site scripting | Queries and HTML are their own types. Raw text cannot become either |
| Missing permission checks | Every route must declare access |
| Reading or changing other people's data | Queries on owned tables, and on `User`, must limit themselves to the signed-in user, or say `any_owner` |
| Forged requests from other sites | Refused by the server. GET routes cannot change anything |
| Links that lead people astray | `redirect` cannot leave the site. Leaving it is another function, with the site written in place or a checked `Url`, and `oplang explain` lists every one. No value in a path changes where it goes: an empty one, `.` or `..` becomes `%00`, which is never found. Browsers get a list of the sites that a form may end up at |
| A made-up name for the server | Whole addresses, as in feeds, start with the setting `OP_URL`, and never with what a request says |
| Files that should not be public | Only what is in `public` when the program is built. Links to elsewhere, parts of the program and hidden files stay out. Scripts in drawings and in web pages from there do not run |
| Runaway requests | No recursion or `while`, plus limits on loops, memory, rows, time and body size. A loop is stopped after 100 million turns, or after 5 seconds without a pause |
| Slow or vanishing clients | Clients that take their answer too slowly are dropped, sooner when memory runs short. Password hashing is capped even when the client hangs up |
| One visitor, or a crowd, taking everything | Connections, waiting answers and uploads, pages being made, and password hashing each get a fixed share of the memory. One address gets at most a quarter of the connections and of the line for hashing. A request that does not fit is told "busy" at once |
| Guessing passwords | 10 tries per address and account in 5 minutes. An account has at most 100 sessions |
| Trouble during updates | A server that is told to stop finishes what it is doing. A new one refuses to start when the database does not fit the program. `migrate` never waits long for a table, because that would hold up everyone else. Others can read and save while it compares the rows with a new rule |
| Leaked secrets | What people type as a password (`Secret`) and the keys of a server (`SecretKey`) cannot be logged, shown, stored or sent. The compiler knows private keys, and the keys of 17 well-known services, by their looks. It refuses them anywhere in the code, also in a comment, and in the files of `public`. It does not repeat them, and `oplang explain` lists which code uses which key. What is said about a wrong setting never has its value in it |
| A program that looks different from what it does | Characters that nobody can see, or that show others in another order, are refused, also in texts and comments. What `oplang explain` shows of the code is on one line and without comments, so that nothing in it can pass for an answer |
| Links and requests that someone made up | A signature needs the key (HMAC-SHA256). What it is for is part of it, and so is where each value begins and ends, so none can be used for something else. Comparing takes as long for a wrong one that is almost right |
| Poisoned packages | There are no packages yet. When there are: no install scripts, and no access unless granted |
| An AI agent overreaching | Effects are declared on every function and route, and `oplang explain` lists them. Blocking a change that adds one is not built yet |
| Memory bugs | No unsafe code in the language |

**Known gaps:** the connection to Postgres is not encrypted, so keep the database on the same machine or a private network. The server speaks plain HTTP and needs a proxy for HTTPS. `OP_PROXIES` has to say so, or the login limit sees every visitor as one address, and an attacker could briefly lock someone out. Passwords are not wiped from memory after use, and the keys of a server stay there. A signature has no end of its own, and only a new key takes it back, together with all others. Signatures are only for programs written in OPlang, not for other services. The rules for time zones are as old as the build, so an app has to be built again when a country changes its clocks. `.date_in(zone)` in a query goes by the rules that Postgres has, which can be older or newer. `migrate` builds indexes in one go, and nobody can save to a table while that takes. `.without(zone)` on a stored list does not find an older name for the same zone that another program wrote. Ownership is only known for tables marked `owned by`: a table that points at an owned one, like comments on a private note, is not checked by itself. A read that shares a connection with one that turns slow within the same 20 ms still waits for it. Nobody outside the project has reviewed any of this.

**Not covered:** wrong business rules, stolen passwords, bugs in the operating system, Rust or Postgres, and mistakes in our own compiler. No language can promise "secure against everything."

## Left out of v0

Mobile and desktop apps, databases other than Postgres, a public package registry, and calling arbitrary Rust libraries.

## Build order

1. **Speed proof.** Done, see `bench/`.
2. **Compiler.** Done, see `compiler/`.
3. **Web layer.** Done, see `runtime/`.
4. **The test** below. Not done.
5. **Later.** Browser interactivity, file uploads, calling other services, packages.

## The test

AI builds the same app several times in OPlang, TypeScript and Rust: a multi-user notes app with login, search, sharing and file upload. Same models, same prompt, same hidden tests.

| Measure | Target |
| --- | --- |
| Works | Hidden-test pass rate at least equal to TypeScript |
| Security | Fewer holes than both, using the same attack suite |
| Speed | Within 10% of the hand-written Rust version (met, see the README) |
| AI cost | Fewer total tokens than Rust |

If it misses on security or speed, the design changes before we add features.

## Open questions

- How browser interactivity works: generated JavaScript, WebAssembly or both.
- How long-lived connections fit the per-request memory model.
