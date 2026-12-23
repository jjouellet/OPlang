# OPlang

A programming language and web framework, built as one thing, for AI to write.

If AI writes the code and nobody reads it, the compiler has to be the reviewer. OPlang refuses to compile whole kinds of mistakes, and turns what is left into one fast native program.

```
route GET "/notes/{id: Id<Note>}" access signed_in(user) uses db.read {
  let note = db.one(Note where .id == id and .owner == user.id)?
  return page(note.title, <article><h1>{note.title}</h1><p>{note.body}</p></article>)
}
```

Take out `.owner == user.id` and it does not compile:

```
notes.opl:2:14: OP301: Note rows belong to `owner`, but this does not limit itself to the signed-in user.
    help: Add `.owner == user.id`, or write `Note any_owner` if this is meant to cross accounts.
```

**Status:** an early version that works. It has not been used in production or reviewed by a security expert. Do not put real people's data in it yet.

## Try it

You need Docker, nothing else.

```sh
./demo                            # a notes app with accounts and sharing, on http://localhost:8080
./demo examples/tracker           # an issue tracker, mostly written by an AI that had only read GUIDE.md
./demo examples/blog              # a blog with drafts and search, also written by an AI from GUIDE.md
./oplang check examples/notes     # find problems
./oplang explain examples/notes   # what the app can do, in plain English
./oplang build examples/notes     # one native program
./test                            # every test
bench/run.sh                      # the speed test
bench/record.sh                   # remakes the speed recording, before a release
```

To have an AI write OPlang, give it [GUIDE.md](GUIDE.md) and let it run `./oplang check --json`. In a chat app, attach that one file to the project. Coding agents find it through [AGENTS.md](AGENTS.md). What comes next is in [TODO.md](TODO.md).

## What does not compile

- A route that does not say who may use it
- A query on someone's data, or on accounts, that is not limited to the signed-in user (unless it says `any_owner`)
- Text put into a page, an address or a query without being made safe
- A password shown, logged, compared or sent
- Code that uses the database, clock or log without declaring it
- A link or form that leads to a route that does not exist, or a form that is missing a field
- A link that changes data
- A database read inside a loop, or one that could load a whole table

## Speed

Requests per second on 2 laptop cores, 64 connections. Median of 3 runs.

| | No database | One row | 50 rows |
| --- | --- | --- | --- |
| **OPlang** | **141,449** | **88,202** | **22,390** |
| OPlang without its speed recording | 116,114 | 77,825 | 21,628 |
| The same design, hand-written in Rust | 119,986 | 75,494 | 21,789 |
| Rust: Axum, tuned database access | 92,049 | 51,079 | 17,684 |
| Rust: Axum + sqlx, as usually written | 99,086 | 24,838 | 11,650 |
| Node: Fastify + pg | 25,250 | 11,626 | 3,631 |

The speed recording (profile-guided optimization, PGO) comes with OPlang and is used by every `./oplang build`. It was made from two example apps, not from these pages. The other Rust programs here do not use PGO. They could, and would probably gain from it too, so compare them with the second row.

Read this with care. These are three small read-only pages, measured by the author of the language, on one machine with the database next to it. The same program can vary by 15% between runs, so ignore small differences. In a real app, slow queries matter more than any of this.

## How it works

`.opl` files → the OPlang compiler checks them → Rust → one native program.

- `compiler/` has no dependencies.
- `runtime/` is the web server, database access and sign-in that every program is built with.
- [SPEC.md](SPEC.md) explains the design, what it protects against and the known gaps.

Missing so far: browser scripts, file uploads, calling other services, packages, and databases other than Postgres.
