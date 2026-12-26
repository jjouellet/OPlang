# For AI agents

**Writing an app in OPlang:** read [GUIDE.md](GUIDE.md) first, all of it. It is the whole language. You have not seen OPlang before, so do not fill gaps from other languages. `examples/` has three complete apps.

1. Write `.opl` files in one folder.
2. Run `./oplang check --json <folder>` after every change and fix each problem it reports.
3. When it passes, write `test` blocks and run `./oplang test <folder>`.
4. Run `./oplang explain <folder>` and compare what it says with what was asked for.
5. If the app keeps anything about people, ask which countries it is for. Then tell the person which data about people it keeps (`DATA`), which cookies it sets and how long they stay (`COOKIES`), and which other services get some of it (`OTHER SERVICES`, `SENDS MAIL`). Say that the law in those countries can ask for more, like a privacy statement, a question before a cookie is set, or a way to delete an account, and that someone who knows that law has to say what. Do not decide that yourself, and do not write that the app follows it.

Never add `any_owner`, make a route `public`, or widen `uses` only to silence an error. If the app needs it, tell the person why. Never ask for a secret key, and never write one down: say which setting needs one, and that `openssl rand -hex 32` makes it.

**Putting it online:** `./oplang deploy`, `restore`, `move` and `remove` change a real server, and `backup` brings everything that people have saved to this computer. Only run them when the person asks for it, with the server and the domain that they name. `restore` and `remove` ask to type the domain, because they take data away: that is for the person, not for you. README.md says what all of them need.

**Changing OPlang itself:** design in `SPEC.md`, compiler in `compiler/`, web server and database code in `runtime/`, putting a program on a server in `deploy/`. Only Docker is needed. `./test` runs everything and must pass. A new rule needs a case in `tests/cases.opl`, new runtime behavior a check in `tests/live.py` (or `tests/limits.py`, when it needs a server of its own, or `tests/outside.py`, for files, mail, cookies and other services), a change to `./oplang` one in `tests/wrapper.py`, what `deploy` and its relatives do on a server one in `tests/deploy.py` (`tests/deploy.sh ubuntu:24.04` or `almalinux:10` tries it on another system), and a language change goes in `GUIDE.md` too, including its grammar, and in `Writer` in `tests/random_programs.py`. That writes random programs which have to be accepted, by the compiler, by Rust and by Postgres. `./test` does a little of it, always the same. After a language change, also run `./test random` a few times. What it finds is either a mistake in the compiler, or in the test: the guide decides. `runtime/src/languages.txt` is made by `runtime/languages.mjs`, so do not edit it by hand. When `./test` says the speed recording is out of date, that is fine until a release. Then run `bench/record.sh`.
