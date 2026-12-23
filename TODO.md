# To do

Gaps found by comparing OPlang with PHP (Laravel), Node (Next.js), Django and Rails, in the order to build them. Every new feature needs cases in `tests/cases.opl` or checks in `tests/live.py`, and a place in `GUIDE.md`.

## 1. Language basics
- [x] Dates: a date in a form, reading one from text, year/month/day, the time between two dates
- [ ] A time of day in a form, time zones, month names, and writing a fixed date in code
- [x] Lists: sort, sum, join two lists together
- [x] Database totals: sum, average, smallest, largest, grouped counts
- [x] Unique together, like one vote per person per post
- [ ] Several choices for one form field, and nested JSON input
- [ ] Exact decimals for money
- [ ] Lookup tables (maps)
- [ ] JSON and list columns
- [ ] Pattern matching in text (regex), without patterns that can run forever

## 2. A real public website
- [ ] Images, favicon and other fixed files
- [ ] Page description, preview image and language, for search engines and sharing
- [ ] Custom error pages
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
- [ ] `./oplang deploy you@server yourdomain.com`: build, upload, set up Postgres, migrate, keep it running after a crash or reboot (systemd), HTTPS through Caddy. Running it again updates the site. Test it on a throwaway server in Docker. Can move up if something should go online sooner.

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
- [ ] The visitor's real address behind a proxy, for the login limit
- [ ] Caching

## 6. Tools
- [ ] Tests that request whole pages
- [ ] Live reload while writing
- [ ] Code formatter and editor support
- [ ] Ready-made admin area
- [ ] Grow `examples/blog` into a small site like WordPress: pages as well as posts, a menu to edit, more than one author role
- [ ] Packages. Last, because they are the biggest security risk

## Project
- [ ] Just before the first public release: build apps with a ready-made recording of real use (PGO). In a trial, a recording of one app made a different app 19% (no database), 13% (one row) and 3% (50 rows) faster. Needs: a fixed Rust version in the Dockerfile, a script that remakes the recording, and `./test` failing when it is out of date. Remake it after every change to `runtime/`, `compiler/app.lock` or the Rust version. Say in the README when speed numbers include it.
- [ ] Choose a license
- [ ] The full comparison in SPEC.md: the same app by AI in OPlang, TypeScript and Rust
- [ ] A security review by someone outside the project
- [ ] Regular scans for known security holes: `cargo audit` on `compiler/app.lock`, `runtime/Cargo.lock` and `bench/*/Cargo.lock`, `npm audit` in `bench/node`, and the Docker images (Rust and Postgres), which have never been scanned
