# To do

Gaps found by comparing OPlang with PHP (Laravel), Node (Next.js), Django and Rails, in the order to build them. Every new feature needs cases in `tests/cases.opl` or checks in `tests/live.py`, and a place in `GUIDE.md` and `tests/random_programs.py`.

## 1. Language basics
- [x] Dates: a date in a form, reading one from text, year/month/day, the time between two dates
- [x] A time of day in a form, time zones, month names, and writing a fixed date in code
- [x] Lists: sort, sum, join two lists together
- [x] Database totals: sum, average, smallest, largest, grouped counts
- [x] Unique together, like one vote per person per post
- [x] Several choices for one form field, and nested JSON input
- [x] Exact decimals for money
- [x] Lookup tables (maps)
- [x] JSON and list columns
- [x] Changing one value in a stored list or in stored JSON, so that two people can do it at the same moment
- [x] Month names, dates and amounts in other languages than English
- [x] Declaring a set of form fields once, for routes that take the same ones, such as adding and editing
- [x] Pattern matching in text (regex), without patterns that can run forever

## 2. A real public website
- [x] Images, favicon and other fixed files
- [x] Page description, preview image and language, for search engines and sharing
- [x] Custom error pages, and errors in JSON for programs
- [x] Plain text and XML replies, for sitemaps, RSS and robots.txt
- [x] Other status codes, permanent redirects, and redirects to other sites
- [x] Catch-all paths
- [x] Video and audio

## 3. The outside world
- [x] Settings and secret keys, which cannot be shown or logged
- [x] Calling other services, limited to the addresses an app declares
- [x] Sending email
- [x] Password reset and email confirmation
- [x] File and image uploads
- [x] Reading request headers and setting cookies, for example to follow the language of a visitor's browser, or to remember their choice
- [x] Webhooks: checking what another service has signed, such as a payment

## 4. Deploy
- [x] `./oplang deploy you@server yourdomain.com`: build, upload, set up Postgres, migrate, keep it running after a crash or reboot (systemd), HTTPS through Caddy (with `OP_PROXIES=1`). Running it again updates the site
- [ ] Backups by themselves, to somewhere else than that server
- [ ] A command that takes a site off a server, and one that moves it to another
- [ ] A server with another kind of processor than the computer that builds (x86-64 and ARM)
- [ ] Other systems than Debian and Ubuntu
- [ ] Sites behind Cloudflare or another proxy, where the app still knows who its visitors are
- [ ] Settings of Postgres that fit the memory of the server. Now only the number of connections does, and the rest is for a small computer
- [ ] Dozens of sites on one server. Now each keeps the connections to the database that it once needed, also when nobody visits it

## 5. Bigger apps
- [ ] Browser interactivity
- [ ] Live updates (server-sent events or WebSockets)
- [ ] Background and scheduled jobs
- [ ] Database joins
- [ ] Migrations that rename or remove a column
- [ ] Existing databases that do not follow OPlang's own table layout
- [ ] Databases other than Postgres, and encrypted database connections
- [ ] Sign-in with Google and others, two-factor codes, API keys
- [ ] Check ownership through links between tables, like comments on a private note
- [x] The visitor's real address behind a proxy, for the login limit
- [ ] Building an index on a large table while people keep saving to it (`CREATE INDEX CONCURRENTLY`, which cannot be part of a transaction)
- [ ] Reading only the columns that a page uses. Now `db.all` and `db.one` always load whole rows
- [ ] Caching

## 6. Tools
- [ ] Tests that request whole pages
- [ ] The line in the `.opl` file for a crash in the log. Now it is a line of the Rust code that was made from it
- [ ] A way to put the first rows in a new database, like the first pages of a site
- [ ] Live reload while writing
- [ ] Code formatter and editor support
- [ ] Ready-made admin area, and a command that makes someone the first admin
- [ ] Grow `examples/blog` into a small site like WordPress: pages as well as posts, a menu to edit, more than one author role
- [ ] Packages. Last, because they are the biggest security risk

## 7. More of the outside world
- [ ] Making pictures smaller, and taking out where a photo was taken
- [ ] Files larger than 25 MB, and keeping them outside the database, such as in S3
- [ ] Colors and fonts in mail, and files that go with it
- [ ] A header for one call, such as `Idempotency-Key`, so that a payment cannot be made twice
- [ ] An `access` for programs that send a key in `Authorization: Bearer`, so that no route can forget to check it
- [ ] The headers of an answer, such as where the next page of a list is, and services that want every call signed, such as AWS

## Project
- [x] Build apps with a ready-made recording of real use (PGO)
- [ ] Before every release, or after changing the Rust version: run `bench/record.sh`, then `./test` and `bench/run.sh`, and update the numbers in the README
- [ ] A few times a year: take over the new rules for time zones (`tzdb_data` in `runtime/Cargo.toml`, then `runtime/src/zones.txt` and `compiler/app.lock`), because countries change their clocks. Apps get them when they are built again. In the same way, take over whom to trust for HTTPS (`webpki-roots`)
- [ ] Once a year: take over how languages write dates and amounts, with `node runtime/languages.mjs > runtime/src/languages.txt` and a new version of Node.js. It compares everything with what Node.js makes of it
- [ ] Random programs (`./test random`) with owned tables, accounts and forms too, and running them instead of only compiling them
- [x] Choose a license: Apache 2.0
- [ ] The full comparison in SPEC.md: the same app by AI in OPlang, TypeScript and Rust
- [ ] A security review by someone outside the project
- [ ] Regular scans for known security holes: `cargo audit` on `compiler/app.lock`, `runtime/Cargo.lock` and `bench/*/Cargo.lock`, `npm audit` in `bench/node`, and the Docker images (Rust and Postgres), which have never been scanned. The Rust image is pinned to one exact build, so a new one has to be picked by hand
