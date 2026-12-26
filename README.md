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
./oplang deploy                   # puts an app on a server, see below
./test                            # every test
./test random                     # a minute of random programs, new ones each time
bench/run.sh                      # the speed test
bench/record.sh                   # remakes the speed recording, before a release
```

While trying an app out, `./oplang run` and `./demo` read its settings from a file `.env` in its folder, with lines like `APP_SHOP_NAME=My shop`. What is set already wins, and `./demo` always uses its own database, port and address. Keep that file out of git. `openssl rand -hex 32` makes a good secret key.

`./oplang` runs in Docker, and only sees the files in the folder where you start it. So the app has to be in there, and its `.env` cannot be a link to a file somewhere else.

It builds a program outside that folder, in a Docker volume named `oplang-build`, so a ready-made build that came with a folder from someone else is never used. `docker volume rm oplang-build` gives the space back. The next build then takes a few minutes.

To have an AI write OPlang, give it [GUIDE.md](GUIDE.md) and let it run `./oplang check --json`. In a chat app, attach that one file to the project. Coding agents find it through [AGENTS.md](AGENTS.md). What comes next is in [TODO.md](TODO.md).

## Put it on a server

```sh
./oplang deploy root@203.0.113.7 example.com examples/blog
```

You need a server with Debian 12 or Ubuntu 22.04, or newer, that you can reach with `ssh`, and a domain whose A record has the address of that server. This tests the app, builds it, and sets up the rest: [Caddy](https://caddyserver.com) for HTTPS, Postgres, and a service that starts again after a crash or a restart. The first time takes a few minutes. If `ssh` needs another port or key for that server, put those in your `~/.ssh/config`.

Run it again to put a new version online. Nobody on the site notices, because the old version goes on until the front page of the new one works. If that never happens, visitors keep the old one, and the database stays as that one needs it, or `deploy` says what is in the way. Only the front page is tried, so write `test` blocks for the rest: when one of them fails, nothing is sent to the server.

- **Settings** go in a file `.env.example.com` in the folder of the app. Keep it out of git. The server remembers them, so later the file only needs what changes. `HOST`, `PORT`, `OP_URL` and `OP_PROXIES` do not belong in it, because `deploy` knows them. With a `DATABASE_URL`, the app uses that database, and no Postgres is installed.
- **Several sites** can share a server. Each has a user and a database of its own, and cannot get at those of another. Each counts on 60% of the memory, unless you give it less with `OP_MEMORY_MB`.
- **Another web server**, such as nginx or Apache, cannot be on the same server. A Caddy that is there already keeps its own sites. Only its settings must not be open to every program on the server, as they normally are. `deploy` notices that, and says what to change.
- **The processor** has to be of the same kind as the one in your computer.
- **Cloudflare** has to be set to "DNS only". With its proxy in between, the sign-in limit counts many visitors as one.

To look after it, as root on the server:

| | |
| --- | --- |
| Read the log | `journalctl -u 'oplang-example.com@*'` |
| Look into the database | `cd / && runuser -u op_example_com -- psql` |
| Make someone the first admin, if the app has them | `cd / && runuser -u op_example_com -- psql -c "update \"user\" set admin = true where email = 'ann@example.com'"` |
| Make a backup | `cd / && runuser -u op_example_com -- pg_dump --clean --if-exists >/root/backup.sql` |
| Put it back, also on a new server after `deploy`. What was saved since then is gone | `cd / && runuser -u op_example_com -- psql -q1 -o /dev/null -v ON_ERROR_STOP=1 -f - </root/backup.sql`, then `systemctl restart 'oplang-example.com@*.service'`. After a backup from before an update, the program does not start: run `deploy` again, which updates the database |
| Take the site off, but keep its data. Another `deploy` brings it back | `systemctl disable --now oplang-example.com@{a,b}.{socket,service}`, then `rm /etc/caddy/oplang/example.com` and `systemctl reload caddy` |

Nothing makes backups by itself yet. Make them often, and keep them somewhere else than on that server. Everything about the people who use the site is in there, so nobody else may read them.

## Settings of a server

Without `deploy`, the program that `build` makes is all a server needs, next to Postgres. Run it with `migrate`, which makes and updates its tables, and then with `serve`. For an update without a break, run the new program with `migrate add` first, which leaves what the old one needs in the database, and with `migrate` once the old one has stopped. With `check` it only says whether its settings are right. It takes them from the environment:

| Setting | |
| --- | --- |
| `DATABASE_URL` | Such as `postgres://user:password@127.0.0.1/name` |
| `APP_...` | What the app itself asks for in its `settings`, such as `APP_SHOP_NAME`. `oplang explain` lists them. When one is missing or wrong, the app says so and does not start. An empty one counts as not set. A secret key can also be in a file, with `APP_LINK_KEY_FILE=/run/secrets/link_key` |
| `OP_URL` | What people type to get there, such as `https://example.com`. Feeds, sitemaps and shared links need it, because they hold whole addresses |
| `HOST`, `PORT` | Where to listen. Normally `127.0.0.1` and `8080`. With `StandardInput=socket`, systemd can give it a socket that only the proxy may use, as `deploy` does |
| `OP_MAIL`, `OP_MAIL_FROM` | Only for an app that sends mail: the mail server, such as `smtps://name:password@smtp.example.com` (or `smtp://` for port 587), and whom mail is from, such as `Shop <hello@example.com>`. `OP_MAIL=log` writes mail to the log instead, to try things out. In a password, write `%40` for `@`, `%2F` for `/` and `%25` for `%` |
| `OP_CA` | A file with certificates to trust as well, for services and mail servers inside a company |
| `OP_PROXIES` | How many proxies visitors come through, usually `1` for the one that does HTTPS. Without it, the sign-in limit counts everyone as one visitor. Only set it when nobody can reach the program any other way |
| `OP_THREADS`, `OP_READERS`, `OP_WRITERS` | Threads, and database connections for each. Normally chosen from the processors, the memory, and what the database allows. Each is at most 1024 |
| `OP_EXTRA_READERS`, `OP_EXTRA_WRITERS` | Connections that all threads share: for reading while a query is slow, and for requests that wait in the middle of saving, for a service or for their turn to hash a password. The second one is about how many people can pay at the same moment |
| `OP_MEMORY_MB` | How much memory to count on, at least 128. Normally all there is, or the limit of the container |

Told to stop, it answers the requests that have arrived and finishes what it is doing, within 8 seconds. Only when someone has just paid it takes longer, at most 78 seconds. Docker ends it after 10 seconds, unless it was started with `--stop-timeout 80`.

## What does not compile

- A route that does not say who may use it
- A query on someone's data, or on accounts, that is not limited to the signed-in user (unless it says `any_owner`)
- Text put into a page, an address or a query without being made safe
- A password or secret key that is shown, logged or sent, and a key written in the code or in a file that everyone can open
- A character that nobody can see, because with it a program can look different from what it does
- Code that uses the database, clock or log without declaring it
- A link, form or picture that leads to a route or file that does not exist, or a form that lacks a field which the route needs
- A call to another server that is not declared, or that lets a visitor choose where it goes
- A link that changes data
- A database read inside a loop, or one that could load a whole table

## Speed

Requests per second on one laptop core (two hardware threads), 64 connections. Median of 5 runs, in random order.

| | No database | One row | 50 rows |
| --- | --- | --- | --- |
| **OPlang** | **162,352** | **89,927** | **22,332** |
| OPlang without its speed recording | 135,217 | 79,789 | 21,912 |
| The same design, hand-written in Rust | 134,582 | 79,981 | 21,869 |
| Rust: Axum, tuned database access | 115,463 | 55,883 | 18,894 |
| Rust: Axum + sqlx, as usually written | 114,311 | 25,859 | 11,665 |
| Node: Fastify + pg | 31,287 | 12,483 | 3,681 |

The speed recording (profile-guided optimization, PGO) comes with OPlang and is used by every `./oplang build`. It was made from two example apps, with and without files and calls to other services, and not from these pages. The other Rust programs here do not use PGO. They could, and would probably gain from it too, so compare them with the second row.

Read this with care. These are three small read-only pages, measured by the author of the language, on one machine with the database next to it, and without HTTPS, which Caddy adds in front. The same program can vary by 15% between runs, so ignore small differences. In a real app, slow queries matter more than any of this.

## How it works

`.opl` files → the OPlang compiler checks them → Rust → one native program.

- `compiler/` uses one library, for patterns in text (`regex`), so that it can check them the way they will run.
- `runtime/` is the web server, database access and sign-in that every program is built with.
- `deploy/` puts a program on a server.
- [SPEC.md](SPEC.md) explains the design, what it protects against and the known gaps.

Missing so far: browser scripts, packages, and databases other than Postgres.

## License

Copyright 2026 the OPlang authors. OPlang is free software under the [Apache License 2.0](LICENSE). How dates and amounts look in each language comes from the Unicode CLDR, which has [a license of its own](LICENSE-UNICODE).

A program that you build contains OPlang's runtime and about 80 other open-source libraries. Running it on your own server asks nothing of you. When you give the program itself to others, their license notices have to go with it.
