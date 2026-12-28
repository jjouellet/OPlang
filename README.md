# OPlang

A programming language and web framework, built as one thing, for AI to write.

If AI writes the code and nobody reads it, the compiler has to be the reviewer. OPlang refuses to compile whole kinds of mistakes, and turns what is left into one fast native program.

```
route GET "/notes/{id: Id<Note>}" access signed_in(user) uses db.read {
  let note = db.one(Note for user where .id == id)?
  return page(note.title, <article><h1>{note.title}</h1><p>{note.body}</p></article>)
}
```

Take out `for user` and it does not compile:

```
notes.opl:2:14: OP301: Note rows belong to `owner`, but this does not limit itself to the signed-in user.
    help: Write `Note for user`, or `Note any_owner` if this is meant to cross accounts. If others may do this too, say who in the table, like `read by everyone where .published`.
```

Who else may read or change a row is said once, in the table, and then no page can forget it:

```
table Note owned by owner {
  owner: Id<User> cascade
  title: Text max 200
  body: Text max 10_000
  read by Share.person
  change .title, .body by Share.person where .can_edit
}
```

It works with a database that is there already, too: tables that another program made, in Postgres, MySQL or MariaDB, under the names that they have there.

**Status:** an early version that works. It has not been used in production or reviewed by a security expert. Do not put real people's data in it yet.

## Try it

You need Docker, nothing else.

```sh
./demo                            # a notes app with accounts and sharing, on http://localhost:8080
./demo examples/tracker           # an issue tracker, mostly written by an AI that had only read GUIDE.md
./demo examples/blog              # a blog with drafts and search, also written by an AI from GUIDE.md
./oplang check examples/notes     # find problems
./oplang explain examples/notes   # what the app can do, in plain English
./oplang changes examples/notes   # what it can do now that it could not do at the last commit
./oplang build examples/notes     # one native program
./oplang deploy                   # puts an app on a server, see below. Also backup, restore, move and remove
./test                            # every test
./test random                     # a minute of random programs, new ones each time
bench/run.sh                      # the speed test
bench/record.sh                   # remakes the speed recording, before a release
bench/ai/run.sh                   # has AI write a site, and tries it with checks that it has not seen
```

While trying an app out, `./oplang run` and `./demo` read its settings from a file `.env` in its folder, with lines like `APP_SHOP_NAME=My shop`. What is set already wins, and `./demo` always uses its own database, port and address. Keep that file out of git. `openssl rand -hex 32` makes a good secret key.

`./oplang` runs in Docker, and only sees the files in the folder where you start it. So the app has to be in there, and its `.env` cannot be a link to a file somewhere else.

It builds a program outside that folder, in a Docker volume named `oplang-build`, so a ready-made build that came with a folder from someone else is never used. `docker volume rm oplang-build` gives the space back. The next build then takes a few minutes.

To have an AI write OPlang, give it [GUIDE.md](GUIDE.md) and let it run `./oplang check --json`. In a chat app, attach that one file to the project. Coding agents find it through [AGENTS.md](AGENTS.md). What comes next is in [TODO.md](TODO.md).

## Put it on a server

```sh
./oplang deploy root@203.0.113.7 example.com examples/blog
```

You need a server that you can reach with `ssh`, and a domain whose A record has the address of that server. The server can have Debian 12, Ubuntu 22.04, AlmaLinux 9, Rocky Linux 9 or CentOS Stream 9, or a newer one of these, or Fedora. This tests the app, builds it, and sets up the rest: [Caddy](https://caddyserver.com) for HTTPS, Postgres, and a service that starts again after a crash or a restart. The first time takes a few minutes. If `ssh` needs another port or key for that server, put those in your `~/.ssh/config`.

Where a line begins with `root@203.0.113.7:`, it is that server that says so, and not your own computer. Someone may have broken into it, so think before you do what it asks for.

Run it again to put a new version online. Nobody on the site notices, because the old version goes on until the front page of the new one works. If that never happens, visitors keep the old one, and the database stays as that one needs it, or `deploy` says what is in the way. Only the front page is tried, so write `test` blocks for the rest: when one of them fails, nothing is sent to the server.

- **Settings** go in a file `.env.example.com` in the folder of the app. Keep it out of git. The server remembers them, so later the file only needs what changes. `HOST`, `PORT`, `OP_URL` and `OP_PROXIES` do not belong in it, because `deploy` knows them. With a `DATABASE_URL`, the app uses that database, and no Postgres is installed. Whoever runs that one then has to make its backups.
- **Several sites** can share a server. Each has users and a database of its own, and cannot get at those of another. Each counts on 60% of the memory, unless you give it less with `OP_MEMORY_MB`.
- **Another web server**, such as nginx or Apache, cannot be on the same server. A Caddy that is there already keeps its own sites. Only its settings must not be open to every program on the server, as they normally are. `deploy` notices that, and says what to change.
- **The processor** can be x86-64 or a 64-bit ARM, whatever your computer has.
- **Another system** will do if it has systemd, and glibc 2.34 or newer. `deploy` then says what to install yourself.
- **Cloudflare**, or another proxy in front of the server: put the site online without it first ("DNS only"). Then add `OP_BEHIND=cloudflare` to the settings, or the addresses of the other proxy, like `OP_BEHIND=203.0.113.0/24`, and run `deploy` again. After that, switch it on, with the encryption mode "Full (strict)". Without that setting, the sign-in limit counts many visitors as one.

### Backups

```sh
./oplang backup root@203.0.113.7 example.com            # all that the site keeps, in a file on this computer
./oplang restore root@203.0.113.7 example.com file      # puts that back
```

That is what the site has in the Postgres on its server. A database of another program is not in there, and neither is one that `DATABASE_URL` names.

The server also makes one by itself every day, if you say where to. Not on that same server, because then they are gone together with it. Put these in `.env.example.com`, and run `deploy`, which makes the first one right away and says so if that does not work:

| Setting | |
| --- | --- |
| `OP_BACKUP` | Where to: storage that speaks S3, which most hosting companies rent out, like `s3:https://s3.eu-central-1.amazonaws.com/my-backups`. Or another server, like `sftp:me@backup.example.net:/home/me/backups`. `deploy` then says which key that one has to let in |
| `OP_BACKUP_KEY` | They are locked with this before they leave the server: `openssl rand -hex 32` makes a good one. **Keep it somewhere else too.** Without it nobody can open them, also not you |
| `OP_BACKUP_USER`, `OP_BACKUP_PASSWORD` | The name and the password for that storage. S3 calls them access key and secret key |

It keeps the newest 7, and one for each of the last 7 days, 5 weeks and 12 months. Everything about the people who use the site is in there, so older ones go. `./oplang restore root@203.0.113.7 example.com` shows them all, and with the name of one behind it, it puts that one back. It asks first, and what the site had up to then comes to your computer. When Postgres on the server has not been updated since August 2025, it only says how to do that, because a backup that someone has changed could do more there than fill a database. Everyone has to sign in again after that, because a session that someone ended since could be in there. Links that work once, such as for a new password, stop working too, because someone may have used them. Mail that had not gone out yet is left out, and so are jobs whose time has come since, or both would happen twice.

The app does not know where its backups are, so whoever breaks into it cannot get at them. [restic](https://restic.net) makes them, so they can be opened without OPlang too.

### Another server

```sh
./oplang move root@203.0.113.7 root@198.51.100.9 example.com examples/blog
```

This sets the site up on the new server with all it has, and tries it there. Then the old one shows a page for a moment that says so, while the last of the data goes over. After that it sends everyone on to the new one, so the site works before and after you change the domain. Up to then, only the old one runs its jobs. If anything goes wrong on the way, the site goes on where it was.

If someone broke into the old server, do not move the site, because its settings and its data come along, and both could have been changed. Put it on a new one with `deploy`, with new keys and passwords in `.env.example.com`, and then `restore` a backup from before that.

To take a site off a server, with its database: `./oplang remove root@203.0.113.7 example.com`. It asks first, stops the site, and saves all that it has on your computer before anything goes. If it breaks off halfway, run it again. Caddy and Postgres stay.

### Looking after it

As root on the server:

| | |
| --- | --- |
| Read the log | `journalctl -u 'oplang-example.com@*'` |
| Read what its backups say | `journalctl -u oplang-backup-example.com` |
| Look into the database | `cd / && runuser -u op_example_com -- psql` |
| Make someone the first admin, if the app has them | `cd / && runuser -u op_example_com -- psql -c "update \"user\" set admin = true where email = 'ann@example.com'"` |
| Take the site offline, but keep its data. Another `deploy` brings it back | `systemctl disable --now oplang-example.com@{a,b}.{socket,service}`, then `rm /etc/caddy/oplang/example.com` and `systemctl reload caddy` |

## Settings of a server

Without `deploy`, the program that `build` makes is all a server needs, next to Postgres. Run it with `migrate`, which makes and updates its tables, and then with `serve`. For an update without a break, run the new program with `migrate add` first, which leaves what the old one needs in the database, and with `migrate` once the old one has stopped. With `check` it only says whether its settings are right. It takes them from the environment:

| Setting | |
| --- | --- |
| `DATABASE_URL` | Such as `postgres://user:password@127.0.0.1/name`. Outside of your own network, the connection is encrypted unless the address itself says `sslmode=disable`, and the database has to show who it is: with a certificate that someone known has signed, or with one in `OP_CA`. Many who rent out databases sign their own. Then a password of at least 16 letters, made by chance, will do as well |
| `APP_...` | What the app itself asks for in its `settings`, such as `APP_SHOP_NAME`. `oplang explain` lists them. When one is missing or wrong, the app says so and does not start. An empty one counts as not set. A secret key can also be in a file, with `APP_LINK_KEY_FILE=/run/secrets/link_key` |
| `OP_URL` | What people type to get there, such as `https://example.com`. Feeds, sitemaps and shared links need it, because they hold whole addresses |
| `HOST`, `PORT` | Where to listen. Normally `127.0.0.1` and `8080`. With `StandardInput=socket`, systemd can give it a socket that only the proxy may use, as `deploy` does |
| `OP_MAIL`, `OP_MAIL_FROM` | Only for an app that sends mail: the mail server, such as `smtps://name:password@smtp.example.com` (or `smtp://` for port 587), and whom mail is from, such as `Shop <hello@example.com>`. `OP_MAIL=log` writes mail to the log instead, to try things out. In a password, write `%40` for `@`, `%2F` for `/` and `%25` for `%` |
| `OP_CA` | Certificates to trust as well, for databases, and for services and mail servers inside a company: the name of a file, or the text itself |
| `OP_PROXIES` | How many proxies visitors come through, usually `1` for the one that does HTTPS. Without it, the sign-in limit counts everyone as one visitor. Only set it when nobody can reach the program any other way |
| `OP_THREADS`, `OP_READERS`, `OP_WRITERS` | Threads, and database connections for each. Normally chosen from the processors, the memory, and what the database allows. Each is at most 1024. After a minute without visitors, the connections are closed |
| `OP_EXTRA_READERS`, `OP_EXTRA_WRITERS` | Connections that all threads share: for reading while a query is slow, and for requests that wait in the middle of saving, for a service or for their turn to hash a password. The second one is about how many people can pay at the same moment |
| `OP_JOBS` | Only for an app with jobs: how many of them run at the same time, normally up to 4. Each needs a database connection. With `0`, this server leaves them all to others that have the same database |
| `OP_MEMORY_MB` | How much memory to count on, at least 128. Normally all there is, or the limit of the container |

Told to stop, it answers the requests that have arrived and finishes what it is doing, within 8 seconds. Only when someone has just paid it takes longer, at most 78 seconds. A job that needs more than that is undone, and runs again when a server is there. Docker ends it after 10 seconds, unless it was started with `--stop-timeout 80`.

## What does not compile

- A route that does not say who may use it
- A query on someone's data, or on accounts, that does not ask what the signed-in user may do (unless it says `any_owner`)
- A change to something shared that its table lets nobody but the owner make
- A row that points to something which the visitor chose, like a project, without asking whether they may see that
- A table that points to a person, but does not say whose its rows are
- Text put into a page, an address or a query without being made safe
- A password or secret key that is shown, logged or sent, and a key written in the code or in a file that everyone can open
- A character that nobody can see, because with it a program can look different from what it does
- Code that uses the database, clock or log without declaring it
- A link, form or picture that leads to a route or file that does not exist, or a form that lacks a field which the route needs
- A call to another server that is not declared, or that lets a visitor choose where it goes
- A link that changes data
- A database read inside a loop, one that could load a whole table, or one that searches all of it because an index is missing
- A row that is loaded, changed and saved while someone else could change it too
- A status that changes when nothing says which one may follow which. Once it does, the database refuses every other step, so nothing that was rejected gets paid
- A division that has no answer when there is nothing to count
- A field, button, link or picture without a text for people who cannot see it

## Speed

Requests per second on one laptop core (two hardware threads), 64 connections. Median of 5 runs, in random order.

| | No database | One row | 50 rows |
| --- | --- | --- | --- |
| **OPlang** | **148,094** | **88,717** | **22,834** |
| OPlang without its speed recording | 120,813 | 76,228 | 21,785 |
| The same design, hand-written in Rust | 122,982 | 77,917 | 21,575 |
| Rust: Axum, tuned database access | 118,174 | 55,419 | 20,799 |
| Rust: Axum + sqlx, as usually written | 115,274 | 26,389 | 12,090 |
| Node: Fastify + pg | 31,115 | 12,390 | 3,743 |

The speed recording (profile-guided optimization, PGO) comes with OPlang and is used by every `./oplang build` and `deploy`, but so far only from one x86-64 processor to another, not with ARM. It was made from two example apps, with and without files and calls to other services, and not from these pages. The other Rust programs here do not use PGO. They could, and would probably gain from it too, so compare them with the second row.

Read this with care. These are three small read-only pages, measured by the author of the language, on one machine with the database next to it, and without HTTPS, which Caddy adds in front. The same program can vary by 15% between runs, so ignore small differences. In a real app, slow queries matter more than any of this.

## How it works

`.opl` files → the OPlang compiler checks them → Rust → one native program.

- `compiler/` uses one library, for patterns in text (`regex`), so that it can check them the way they will run.
- `runtime/` is the web server, database access and sign-in that every program is built with. What a program does not use, like MySQL, is left out.
- `deploy/` puts a program on a server.
- [SPEC.md](SPEC.md) explains the design, what it protects against and the known gaps.

Missing so far: browser scripts and packages. An app keeps its own tables in Postgres, and works with those of other programs in Postgres, MySQL and MariaDB, but not in SQL Server, Oracle or SQLite.

## License

Copyright 2026 the OPlang authors. OPlang is free software under the [Apache License 2.0](LICENSE). How dates and amounts look in each language comes from the Unicode CLDR, which has [a license of its own](LICENSE-UNICODE).

A program that you build contains OPlang's runtime and about 100 other open-source libraries. Running it on your own server asks nothing of you. When you give the program itself to others, their license notices have to go with it.
