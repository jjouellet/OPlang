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
- [x] Backups by themselves, to somewhere else than that server (`OP_BACKUP`), and `./oplang backup` and `restore`
- [x] A command that takes a site off a server (`./oplang remove`), and one that moves it to another (`./oplang move`)
- [x] A server with another kind of processor than the computer that builds (x86-64 and ARM)
- [x] Other systems than Debian and Ubuntu: AlmaLinux, Rocky Linux, CentOS Stream and Fedora
- [x] Sites behind Cloudflare or another proxy, where the app still knows who its visitors are (`OP_BEHIND`)
- [x] Settings of Postgres that fit the memory of the server
- [x] Dozens of sites on one server: one that nobody visits lets go of its connections to the database
- [x] The old and the new version of a site as two users, so that whoever breaks into the old one during an update cannot look into the new one

## 5. Safer programs
Found with small programs that the compiler accepts and that still go wrong. These come first, because the compiler will then refuse some programs that it accepts today, and that is best done before the repository is public.

- [ ] Dividing says what happens at zero: `/`, `%` and `divide` give an optional, like `get(i)`, unless they divide by a fixed number. In queries too. Now a page with `total / n` ends in an error 500 as long as there is nothing to count
- [ ] Numbers from visitors need a `min` and a `max`, as text needs a `max`. Now someone can order -5 pieces, or so many that every page that adds up the orders ends in an error 500
- [ ] The server ends when one of its threads breaks down outside a request, so that it gets started again. Now it goes on without that thread, and when all are gone, nobody gets in and nothing notices
- [ ] "Remember me" as a choice when signing in. Without it, the login ends when the browser closes. Now every login lasts 30 days, and the guide does not say so. The privacy regulators of the EU want people to agree to that first (opinion 04/2012, WP 194)
- [ ] A text for every form field, button and link, for people who cannot see the page, as pictures need an `alt`. The search box of `examples/blog` has none either
- [ ] What an app knows about people: `explain` names its cookies and how long they stay, where it now only says "sets cookies". And `AGENTS.md` tells the AI to ask which countries the app is for, to name the personal data and the other services that get it, and to leave what the law wants to a person
- [ ] A hint for a route that loads a row, changes it and saves it without `lock`. When two visitors do that at once, one of the two changes is lost
- [ ] A stored list needs a `max` when visitors can add to it. Now it can grow until the row is too large to load
- [ ] `offset` from a visitor needs a `max` too. Now someone can ask for page 1,000,000 of a list, and the database reads every row before it. And a hint for a list that is sorted or searched by a column without an index
- [ ] A hint for a secret in the path of a link, like `/reset/{token}`. Paths are written to the log when a request fails, and what comes after `?` is not
- [ ] A route can see whether its mail went into the queue. Now mail past the limit for one address is dropped, and the route goes on as if it was sent
- [ ] Mail addresses with letters outside of English after the `@`, like `bücher.example`. Now `Email` refuses them, because the mail code cannot send to them yet. It has to write such a name the way mail servers know it (`xn--bcher-kva.example`). An account that an older version made with such an address cannot sign in until then, because the sign-in form refuses the address
- [ ] Signing in with a link from a mail, without a password. Now `auth.redeem` says whose link it was, but only `auth.login` with the password signs someone in. An AI with only the guide built such a link, and it did nothing
- [ ] Ask for a confirmed address where an address picks the owner. Now whoever signs up first with the address in `when user.email == settings.owner` is the owner. The guide says so, and the compiler does not notice
- [ ] `when user.admin` picks someone only while no route that is open to everyone sets `admin`. A route that sets it after a check of its own counts as open too, so admins keep the limit of 100 mails there. Look at the check as well
- [ ] Decide whether a program may make an `Id` from a number or a text that it already has, like the number in a link from a mail. Now only a path, a form field or a row gives one
- [ ] A hint for a long row of `else if` in a page. From the 96th one the compiler only says "This is nested too deeply."
- [ ] The hint for a `Bool?` in a page names `if let`, and whoever follows it gets the next message, because a Bool cannot be shown either. Say at once: choose what to show with `if`, after `?? false`

## 6. Bigger apps
- [ ] Browser interactivity
- [ ] Live updates (server-sent events or WebSockets)
- [ ] Background and scheduled jobs
- [ ] Database joins
- [ ] Migrations that rename or remove a column
- [ ] Existing databases that do not follow OPlang's own table layout
- [ ] Database rules for the limits inside lists and stored types, and for the form of an `Email`. Now only the program checks those, so another program that writes to the same database is not held to them
- [ ] Databases other than Postgres, and encrypted database connections
- [ ] Sign-in with Google and others, two-factor codes, API keys
- [ ] Check ownership through links between tables, like comments on a private note. Now a row of one's own can point to the row of someone else, when the visitor sends that id
- [x] The visitor's real address behind a proxy, for the login limit
- [ ] Building an index on a large table while people keep saving to it (`CREATE INDEX CONCURRENTLY`, which cannot be part of a transaction)
- [ ] Reading only the columns that a page uses. Now `db.all` and `db.one` always load whole rows
- [ ] Caching

## 7. Tools
- [ ] Tests that request whole pages
- [ ] The line in the `.opl` file for a crash in the log. Now it is a line of the Rust code that was made from it
- [ ] A way to put the first rows in a new database, like the first pages of a site
- [ ] Live reload while writing
- [ ] Code formatter and editor support
- [ ] Ready-made admin area, and a command that makes someone the first admin
- [ ] Grow `examples/blog` into a small site like WordPress: pages as well as posts, a menu to edit, more than one author role
- [ ] Packages. Last, because they are the biggest security risk

## 8. More of the outside world
- [ ] Making pictures smaller, and taking out where a photo was taken
- [ ] Files larger than 25 MB, and keeping them outside the database, such as in S3
- [ ] Colors and fonts in mail, and files that go with it
- [ ] A header for one call, such as `Idempotency-Key`, so that a payment cannot be made twice
- [ ] An `access` for programs that send a key in `Authorization: Bearer`, so that no route can forget to check it
- [ ] The headers of an answer, such as where the next page of a list is, and services that want every call signed, such as AWS

## Project
- [x] Build apps with a ready-made recording of real use (PGO)
- [ ] A speed recording for ARM too, and for programs that are built on one kind of processor for the other. It knows functions by names that Rust makes from both, so the one from x86-64 fits none of those programs
- [ ] Before every release, or after changing the Rust version: run `bench/record.sh`, then `./test` and `bench/run.sh`, and update the numbers in the README
- [ ] A few times a year: take over the new rules for time zones (`tzdb_data` in `runtime/Cargo.toml`, then `runtime/src/zones.txt` and `compiler/app.lock`), because countries change their clocks. Apps get them when they are built again. In the same way, take over whom to trust for HTTPS (`webpki-roots`)
- [ ] Once a year: take over how languages write dates and amounts, with `node runtime/languages.mjs > runtime/src/languages.txt` and a new version of Node.js. It compares everything with what Node.js makes of it
- [ ] Once a year: compare `deploy/cloudflare` with https://www.cloudflare.com/ips/, and try `tests/deploy.sh` on the newest versions of all systems that the README names. The key in `deploy/caddy.repo` ends in October 2028
- [ ] Run `./test` on GitHub for every push, and look for known holes in the packages once a week (`cargo audit`, or `cargo deny` with a `deny.toml`). Both use the minutes of the GitHub account, so they wait for a yes
- [ ] Replace the fixed pauses that are left in `tests/outside.py` by waiting for the thing itself, as `tests/live.py` and `tests/limits.py` do
- [ ] Three checks compare seconds and fail when the computer is busy with something else: "a crowd at the sign-in is told at once" (`tests/limits.py`), "up to the limit and not more" and "whoever sends almost nothing is in nobody's way" (`tests/outside.py`). Make them count something instead, as "everyone can go on while a new rule is compared with all rows" does now: it asks the database how long someone waited. Two servers in `tests/outside.py` also start with half a second or a second for every statement, and on a busy computer the first questions of a server can take longer
- [ ] Measure when there is time: the memory of the mail worker, a pattern search in a long text, and packages that are built in two versions (`cargo tree -d`)
- [ ] Random programs (`./test random`) with owned tables, accounts and forms too, and running them instead of only compiling them
- [ ] Prove with a tool like Kani that the code that reads what visitors send cannot crash, such as `input.rs`, `parse.rs`, `json.rs` and `upload.rs` in `runtime/src`. Tests only try some values
- [x] Choose a license: Apache 2.0
- [ ] The full comparison in SPEC.md: the same app by AI in OPlang, TypeScript and Rust
- [ ] Try `deploy` and its relatives on real servers from a hosting company, also an ARM one, with rented storage for the backups and with Cloudflare in front. Until now they have only run on throwaway ones on one computer
- [ ] A security review by someone outside the project
- [ ] Regular scans for known security holes: `cargo audit` on `compiler/app.lock`, `runtime/Cargo.lock` and `bench/*/Cargo.lock`, `npm audit` in `bench/node`, and the Docker images (Rust and Postgres), which have never been scanned. The Rust image is pinned to one exact build, so a new one has to be picked by hand
