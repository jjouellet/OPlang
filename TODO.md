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
- [ ] Changing one value in a stored list or in stored JSON. Now an update sets the whole thing, so of two at the same moment the last one wins
- [ ] Month names, dates and amounts in other languages than English
- [ ] Declaring a set of form fields once, for routes that take the same ones, such as adding and editing
- [ ] Pattern matching in text (regex), without patterns that can run forever

## 2. A real public website
- [ ] Images, favicon and other fixed files
- [ ] Page description, preview image and language, for search engines and sharing
- [ ] Custom error pages, and errors in JSON for programs. Now every error is a short HTML page with the right status
- [ ] Plain text and XML replies, for sitemaps, RSS and robots.txt
- [ ] Other status codes, permanent redirects, and redirects to other sites
- [ ] Catch-all paths
- [ ] Video and audio

## 3. The outside world
- [ ] Settings and secret keys, which cannot be shown or logged
- [ ] Calling other services, limited to the addresses an app declares
- [ ] Sending email
- [ ] Password reset and email confirmation
- [ ] File and image uploads
- [ ] Reading request headers and setting cookies

## 4. Deploy
- [ ] `./oplang deploy you@server yourdomain.com`: build, upload, set up Postgres, migrate, keep it running after a crash or reboot (systemd), HTTPS through Caddy (with `OP_PROXIES=1`). Running it again updates the site. Test it on a throwaway server in Docker. Can move up if something should go online sooner.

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
- [ ] Building an index on a large table while people keep saving to it (`CREATE INDEX CONCURRENTLY`, which cannot be part of the one transaction that `migrate` is now)
- [ ] Caching

## 6. Tools
- [ ] Tests that request whole pages
- [ ] Live reload while writing
- [ ] Code formatter and editor support
- [ ] Ready-made admin area, and a command that makes someone the first admin
- [ ] Grow `examples/blog` into a small site like WordPress: pages as well as posts, a menu to edit, more than one author role
- [ ] Packages. Last, because they are the biggest security risk

## Project
- [x] Build apps with a ready-made recording of real use (PGO)
- [ ] Before every release, or after changing the Rust version: run `bench/record.sh`, then `./test` and `bench/run.sh`, and update the numbers in the README
- [ ] A few times a year: take over the new rules for time zones (`tzdb_data` in `runtime/Cargo.toml`, then `runtime/src/zones.txt` and `compiler/app.lock`), because countries change their clocks. Apps get them when they are built again
- [ ] Random programs (`./test random`) with owned tables, accounts and forms too, and running them instead of only compiling them
- [ ] Choose a license
- [ ] The full comparison in SPEC.md: the same app by AI in OPlang, TypeScript and Rust
- [ ] A security review by someone outside the project
- [ ] Regular scans for known security holes: `cargo audit` on `compiler/app.lock`, `runtime/Cargo.lock` and `bench/*/Cargo.lock`, `npm audit` in `bench/node`, and the Docker images (Rust and Postgres), which have never been scanned. The Rust image is pinned to one exact build, so a new one has to be picked by hand
