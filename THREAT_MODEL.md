# Threat model

What OPlang protects a site against, what you have to trust for that, and what it does not do. It is written for whoever has to decide whether to rely on it. How each protection works is in [SPEC.md](SPEC.md#what-it-protects-against), and where to go with a hole is in [SECURITY.md](SECURITY.md).

An AI wrote nearly all of OPlang, and nobody outside the project has reviewed it. Nothing in it is proven. Every search for mistakes so far has found some, so expect more.

## In short

**The compiler checks what a program says about its data. It cannot know whether the program says the right thing.** So one thing stays for a person: read what `oplang explain` says, above all who can see what.

## Who could attack

| Who | What OPlang does against it |
| --- | --- |
| **A visitor**, with or without an account, who sends anything at all | This is what most of it is for. They only see and change what the tables let them, cannot run code, and cannot take the whole server for themselves. If the app starts a program of the server with `program`, whoever may start it can do what that program lets them, and that can be anything |
| **Another site** that a visitor has open | It cannot send forms in their name, or show the site in a frame |
| **A script of someone else**, such as a map | It runs in a cage. It gets what the program gives it and nothing else, and what it gets counts as given away |
| **A service or a database** that sends nonsense | What comes in is checked like what a visitor sends |
| **Someone on the network** | Services and databases are called over encrypted connections. HTTPS for visitors comes from Caddy, which `deploy` sets up |
| **Another site on the same server** that was broken into | Each has users and a database of its own. It can still slow the others down |
| **A server that was broken into**, against the computer from which you look after it | It gets no keys, and what it says is only shown |
| **A folder with a program from a stranger** | Checking and building it runs nothing that came along. Running it does run it, but only this computer gets to it, whatever its `.env` says |
| **The AI that writes the program**, when it is careless | The compiler refuses what it knows to be wrong, and `explain` and `changes` say what the program can do |

An AI, or a person, who **wants** to do harm is not in this list. The rules find mistakes. Someone who wants to get around them can, and a program can always do what it openly says.

## What you have to trust

A mistake in any of these can open a site, whatever the program says:

- **The compiler.** It decides what is refused, and it writes the queries that ask whether someone may see a row. A small second part looks at the finished queries once more. It only sees whether each one asks for whom it is, and not whether it asks the right thing.
- **The part that is in every program** (`runtime/`): the web server, signing in, forms and files, and the connection to the database. It has no `unsafe` code of its own, but the packages that it uses do.
- **About 120 packages of others**, the Rust compiler, and Postgres, or MySQL and MariaDB where you use them.
- **Every program that the app starts** with `program`. It can do all that the user of `./app work` can. After `oplang deploy` that is a user of its own, which gets at neither the settings nor the database of the site. With `oplang run --programs`, it is you. `explain` lists them under `STARTS PROGRAMS`, with who can start each.
- **On the server:** Linux, systemd, Caddy, and whoever can sign in there as `root`.
- **On your computer:** Docker, and `oplang` itself. A checksum shows that it got to you whole. That it was built on GitHub from this code is only checked where GitHub's own tool `gh` is there and signed in.
- **GitHub**, which builds the releases, and whoever may press the button for one.
- **The browser** of the visitor, which keeps scripts in their cage and cookies to their site.

You do not have to trust the AI that wrote your program about anything that `explain` says. That comes from the code.

## What it does not do

- **Wrong rules.** When a program says that everyone may read the invoices, everyone can. The compiler only asks whose something is when a table points to a person, or to something that belongs to someone. **A table that does neither can be shown to everyone without an error.** That includes a copy of something private. `explain` lists what anyone can see, column by column.
- **Rights that people give themselves.** A route that lets people set their own `role` to anything is refused when a rule goes by it, or when another route asks for it. One that gets there in two steps, or through another table, is not. `explain` says so next to the rule or the route that goes by it, also where someone wrote down that it is meant. The same goes for a role in a list like `Member`: when a line lets people give a role that they do not have, and only a route makes a difference between the two, `explain` says it at that route.
- **Wrong calculations.** Whether a price is right is up to the tests of the program.
- **Everything at the same moment.** Many cases where two requests at once do something twice are refused, but not all.
- **Stolen passwords,** and a visitor's computer that someone else controls.
- **A flood of traffic** that fills the line to the server. That takes a service in front of it.
- **What the law asks for.**
- **Secrets that show in how long something takes,** or in how large an answer is, apart from the cases that SPEC.md names.

The full list, with the smaller ones, is in [SPEC.md](SPEC.md#known-gaps).

## How it was tested, and what that leaves open

- **The rules of the compiler:** more than 1,100 small programs, good and bad, each with what has to come out.
- **Who may see and change what:** random tables with random rules. A second version, written in another way and in another language, works out who may do what, and both have to agree. This is the part that is tested best.
- **A program that starts others:** the other one tries to stay when it should end, to say too much, to say its key, and to read the settings of the app, while workers and servers end in the middle.
- **A program that runs:** it is attacked over the network, with several databases, and with too little memory, slow visitors and lost connections.
- **Scripts of others:** one tries to get out of its cage, in Chrome and in Firefox. Not in Safari.
- **Putting a site online:** on 13 systems, in containers, and on three of them also in virtual machines with SELinux. Not yet on a rented server.
- **Random programs:** they have to be accepted by the compiler, by Rust and by Postgres.
- **What programs calculate:** random calculations, queries and totals, on Postgres, MariaDB and MySQL, and people who sign up, in and out in a random order. Plain Python works out a second time what has to come out, only from what the guide says. That is about the common part of the language: not about pages, mail, jobs or files.
- **The tests themselves:** a script puts small mistakes into the code, one at a time, like a condition the wrong way around, and lists those that no test notices (`tests/mistakes.sh`). On 2026-12-29, in the compiler 71 of 340 went unnoticed, and in the web server 25 of 60. Those that we looked at changed the wording of a message, a shortcut, what gets written to the log, or when memory is given back. **So a mistake of that size can get past the tests.** Not all tests took part: those with several databases, with little memory, in browsers and on servers would find some more. It is not done for each change.
- **Damaged input:** forms, JSON, files, what MySQL and a mail server say, and markup, each thousands of times with random damage, always the same. Long input of the worst kinds has to take about as much more work as it is longer. That is no proof that nothing can crash it.
- **Pages that the server keeps:** the same random requests of several people go to a server that keeps its answers and to one that does not, and both have to say the same.
- **Known holes in packages:** looked up for every change, and once a week. So are, once a week, those in Caddy and Postgres, and `deploy` says when a server has an older one.

What would tell more is in [TODO.md](TODO.md): a review by someone from outside, and a proof that what visitors send cannot crash it.
