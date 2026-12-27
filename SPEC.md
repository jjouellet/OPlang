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
  read by Share.person
}

route GET "/notes/{id: Id<Note>}" access signed_in(user) uses db.read {
  let note = db.one(Note for user where .id == id)?
  return page(note.title, <article><h1>{note.title}</h1><p>{note.body}</p></article>)
}
```

- Leaving out `access` is a compile error. Public routes must say `public`.
- Leaving out `for user` is a compile error, because notes belong to someone. With it, the query finds what the lines in the table let this person read: their own notes, and those that someone shared with them.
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
| Database | Postgres. Queries are checked against the schema at compile time | Bad queries fail before they ship |
| Related rows | A dot follows the link: `.author.name`, anywhere in a query. There is no `join ... on`, the row of a missing link is `none`, and no row comes back twice. What someone may not see is `none` as well | The link is in the table already, so writing down again what belongs together only makes room for mistakes. And a list does not get shorter because somebody deleted their account |
| Tables of other programs | `existing "customers"`: they keep their names, types and rules, and `migrate` only compares and never changes anything there. Only a column with `cascade` in one of its own tables makes a foreign key to them. Rows come in through the same checks as everything from outside, and one that does not fit ends the request, with the column in the log | Most apps that someone needs have to work with data that is there. That other program goes on using it, so nothing may change under its feet |
| MySQL and MariaDB | Only for tables of other programs, with a client of our own of about 1,700 lines. A program's own tables are always in Postgres. One query looks at one database. A request that saves in two saves there first, then here | Everything that the compiler promises about a program's own tables, such as rules made from types, `lock`, and indexes that nobody waits for, would have to be built and proven a second time. And there is no way to save in two databases as one thing that never leaves one of them waiting for the other |
| Changing tables | A new name keeps the old one in the database, with `as "title"`. What the program does not mention stays. Only `drop` takes something away, and it says what | An update has two versions running at once, and it can fail. Each step has to work for both, and only a word that nobody writes by accident may lose data |
| Who may do what | Lines in the table, `for user` in the query, and nothing in between. The compiler makes one condition for each way in which someone can have a right, and joins them with `or`. A list of people is read first, as `id = any(array(select ...))` | A rule that each page has to repeat gets forgotten on one of them. With a million papers and two million shares, a page of 100 that someone may read took 0.2 ms like this, and 170 with `exists` or `in` |
| Searching | `all(... for w in words)` and `any(...)` in a condition, worked out by the database. Rows can get a name, and the compiler writes its whole condition into each query that uses it before it checks them | In the comparison with TypeScript, three of six programs in OPlang wrote out every word by hand, in 33 to 60 lines, and the other three loaded all rows and searched in memory. And a list, its count and its sum have to go by the same condition, also after someone changes it |
| Input | Forms, addresses and JSON are read into declared types. A wrong kind, a missing or repeated field, or too much of anything is refused before the route runs. A text, a list or a number without a limit does not compile | Nobody has to remember to check |
| Mail addresses | In small letters, and what comes after the `@` as mail servers know it: `bücher.example` is kept as `xn--bcher-kva.example` | However people type it, they are the same person, and mail arrives |
| Stored lists and JSON | Have a declared type too. The database gets a rule made from that type, and keeps out what the program could not read, whoever writes it. That includes the limits of fields inside a stored `type`, how long each text in a list is, and what an address of mail looks like. Names of zones and languages, addresses, and what is inside lists are looked at by small functions next to the tables | One bad row would break every page that lists it. A rule with 400 names in it would make every save slower |
| What a query loads | Only the columns that the route does something with, worked out by the compiler | Nobody has to think of it, and a column that is added later makes no old page slower |
| Changing part of them | `set .tags = .tags.concat([x])` and `set .address.city = x` are changes that the database makes itself, to what it has at that moment. For anything else there is `lock`. A row that is loaded, changed and saved without it does not compile, and neither does looking how many there are and then adding one | Load, change and save loses what someone else saved in between, two people can both take the last place, and no test with one visitor shows it |
| Patterns in text | Written in place, and checked by the compiler with the library that later runs them. That library never tries again from an earlier place. The size of a pattern times the length of a text has a limit, and so has the memory for what it remembers | Elsewhere, one odd text can keep a pattern busy for years |
| Languages | How 94 languages write dates, numbers and amounts is part of the runtime, taken from the Unicode CLDR and compared with what browsers make of it | The answer must not depend on the server |
| Settings of a server | Declared with a type, like input. The server reads them before it does anything else, and does not start when one is missing or wrong. A key cannot become text: a program can sign with it, check a signature, and ask whether a visitor sent the same one | The other ways end with a password that was meant for testing, or with a key in a log |
| Fixed files | The folder `public` becomes part of the program. Every address in a page or style is checked, and gets the version of its file | One file to put on a server, no path that leads elsewhere, and browsers can keep everything until it changes |
| Files from visitors | The database keeps them, saved together with the row that they belong to. Large ones go in and out piece by piece, as fast as the visitor takes them. One that no row has any more is removed | One backup has everything, no row is ever without its file, and there is no folder that someone can break out of. It has a price: a file can be 25 MB at most |
| Mail | Saved together with everything else that a request does, and sent after that by the program itself, 4 at a time. Whoever sent the least goes first | Nobody gets mail about something that did not happen, and nobody waits for a mail server, or for someone who writes to a hundred people |
| Other services | Declared in one place, with their address and the headers with keys. In a call, the path is written in place | A few lines show everyone that a program talks to, and no value can send a key to someone else |
| Leaving halfway | Undoes everything that the request did. Only when it has already told a service to do something, or has saved its part in another database, it goes on to its end, also when the server is busy. For that it gets up to 70 seconds, from the database too, and some memory that is only for such requests | A payment cannot be undone, so the program has to be able to save that it was made |
| Names from elsewhere | `kind: Text as "type"` | Other services do not follow our rules for names, and the rest of the program does not have to know theirs |
| What went wrong | The same message as a page for people, which a program can design itself, and as JSON for other programs | Each can read it, and nobody has to write it twice |
| Money | `Decimal<2>` is exact, and how many decimals it has is part of the type. Rounding is always written out, and dividing says how many decimals to keep | Floats lose cents, and hidden rounding is where sums go wrong |
| Dividing | Gives an optional, in queries too, unless it is by a fixed number that is not 0 | Otherwise a page with an average works until the day that there is nothing to count |
| Time | A moment has no zone. Showing it, or reading a day and a time, always names one. The rules of all zones are built into the program | "Which day is it?" has no answer without a zone, and the answer must not depend on the server |
| Order of text | By character, in the program and in the columns that it makes. Columns that were there before keep the order of their database | A sorted list must not depend on how the server was set up |
| Defaults | Written by the program with every insert. `migrate` uses them only to fill rows that are there already | The database would go on using the old one after a change |
| Going online | One command sets up a plain server over `ssh`, with Debian, Ubuntu or a relative of Red Hat: Caddy for HTTPS, Postgres, and systemd, which keeps the program running. A new version starts next to the old one. With each request, Caddy looks up in a small file which of them is the current one | No account with anyone, and nothing else to learn or install. Telling Caddy about every update would cut off visitors who are just connecting |
| People who cannot see the page | A field, button, link or picture without a text for them does not compile | Whoever makes the page can see it, and does not notice that something is missing |
| Web pages | Server-rendered HTML first, browser interactivity second | Fast, and a smaller first version |
| Compiler errors | Structured data with a suggested fix | Fewer AI retries |
| Learning it | One instruction file kept in step with the compiler | Models have no training data for it |

## Security

| Threat | Defense |
| --- | --- |
| SQL injection, cross-site scripting | Queries and HTML are their own types. Raw text cannot become either |
| Missing permission checks | Every route must declare access |
| Reading or changing other people's data | A table that points to a person says whose its rows are, or that they are nobody's. It also says who else may read, change, add or delete them, or only some of their columns: everyone, accounts of some kind, the person in a column, whoever is in a list, whoever may do that with what the row belongs to, or whoever knows a code that nobody can guess. A query `for user` can only do what that allows, because the database gets it as a part of the same query, so nothing can happen in between. Without `for` it must limit itself to what is theirs, or say `any_owner`. Adding a row to something, or moving it there, takes a right to that as well. So does letting a row point to anything that not everyone may see, when its id comes from a visitor. What a query finds by following a link is `none` where they may not see it, and it does not compile when it would give them more of an account than a line lets them see. Who is in a list is up to whoever has the thing that it is for. When a line lets others decide that too, or change what an account is like, the compiler looks for people who could give more than they have, and refuses the line if there can be any: it tries every value that makes a difference for its conditions. People cannot choose there what they may do themselves, unless a line says how far that goes, and nobody can both add themselves and say yes to it. A line that lets people read a code gives them what the code opens, so that counts as well. `oplang explain` marks each line with which people let themselves in, or change who may do what. A calculation can go wrong, and that would say something about a row that they may not see, so the database only calculates with a row after it has found that they may. A token that opens an account can only be made for a person whom such a query has found, and it can only go out by mail or to a service. `oplang explain` lists every one of these |
| Signing up with the address of someone else | An address counts for nothing until the person has shown that they read its mail. When a program lets people sign up, an access rule, a condition or a query that goes by the address, like `user.email == settings.owner`, has to ask for that too, or it does not compile. Neither does a route for signing up that makes someone an admin because of their address. A token from a mail shows that someone reads it, and not that they made the account, because whoever signed up with that address knows the password. So a route that confirms an address, or gives an account another one, has to ask who is signed in, or for the password. One that only makes the account then has to ask for a new password. And one that lets someone in with a link has to take away a password that nobody has confirmed |
| Forged requests from other sites | Refused by the server. GET routes cannot change anything |
| Links that lead people astray | `redirect` cannot leave the site. Leaving it is another function, with the site written in place or a checked `Url`, and `oplang explain` lists every one. No value in a path changes where it goes: an empty one, `.` or `..` becomes `%00`, which is never found. Browsers get a list of the sites that a form may end up at |
| Making the server call an address that a visitor chose | A program can only call the services that it declares. Where a call goes is settled before the first request, values in a path are encoded, and a redirect is not followed. Keys only go into the headers of a service, over HTTPS and after checking who is at the other end |
| Messages that only look like they are from a service | `signed_by` checks the signature before anything in the message is read. What was signed more than 5 minutes ago is refused, if the way of signing has a time |
| Harmful files from visitors | Nobody can send one before the access rule has let them in. What it is comes from the file itself, and never from its name. Browsers only show pictures, video and sound, where no script can run, and save all others |
| Taking over an account by mail | A token has 256 random bits, works once and for one thing, and ends after a time, and when the password or the address changes, whoever changes them. One that lets someone in, or sets a password, does not compile when it is mailed to another address than that of its account. Asking for more of them does not end it. What it is for can have a value in it, so one that went to a new address cannot confirm another. The database only has its hash. A GET route cannot use one, because mail programs open links. Someone can sign in with one instead of a password, and that ends like any other session |
| A login that stays behind on a computer that others use | It ends when the browser closes, and after 16 hours at most. Only when the program asks for more, as it should after someone has ticked a box for that, it stays for 30 days. `oplang explain` lists every cookie, and how long it stays |
| Finding out who has an account, or filling a mailbox | A route that sends mail for anyone takes the same time with and without an account, and waits for the disk in both cases. It works 10 times in 5 minutes for each visitor, and each address gets at most 10 messages in that time. Someone who is signed in cannot send more than that to one address either, and nobody can send more than 100 in all, except for people that someone picked, such as an admin |
| Text that becomes a header, in an answer or in mail | A subject is one line, an address is checked, and cookies are encoded |
| A made-up name for the server | Whole addresses, as in feeds, start with the setting `OP_URL`, and never with what a request says |
| Files that should not be public | Only what is in `public` when the program is built. Links to elsewhere, parts of the program and hidden files stay out. Scripts in drawings and in web pages from there do not run |
| Runaway requests | No recursion or `while`, plus limits on loops, memory, rows, time and body size. A loop is stopped after 100 million turns, or after 5 seconds without a pause. Numbers from visitors have limits, and so do lists that they can add to. A query passes over at most 100,000 rows. One that reads a whole table because an index is missing does not compile, and only `contains` and `all` have none that could help |
| Slow or vanishing clients | Clients that take their answer too slowly are dropped, sooner when memory runs short. Whoever sends a form or a file may be as slow as a phone on a weak network, 8 kB a second. Less than that runs out of time, with status 408. Password hashing is capped even when the client hangs up |
| One visitor, or a crowd, taking everything | Connections, waiting answers and uploads, pages being made, and password hashing each get a fixed share of the memory. What someone sends takes room when it arrives, and not when it is announced. One address gets at most a quarter of the connections, of the line for hashing, of the calls to other services, of the room for files on their way and for large answers, and of the places for requests that wait for something in the middle of saving. A request that does not fit is told "busy", at once or after 5 seconds. Whoever waits for a service in the middle of saving leaves room for people who only save something. When all places for that are taken, the next one is told so before it calls the service. When there is no room for all files on their way, the one that has come furthest goes first, and the others wait up to 30 seconds |
| Guessing passwords | 10 tries per address and account in 5 minutes, then status 429. A password that another program stored is only checked if that takes at most 128 MB, a quarter of the memory, and 13 times the work of our own, or for bcrypt a cost of 14, and for PBKDF2 5 million rounds. So nobody who can write a hash can use up the server. Every try takes as long as the hardest one that is there, also without such an account. An account has at most 100 sessions that end the same day and 100 that stay longer, so neither kind pushes out the other, and each ends with the password that it was started with, also if that changes at the same moment |
| A server that only looks as if it runs | When a thread that answers visitors breaks down, and not just one request, the server finishes what it is doing and ends with an error. Then systemd starts it again |
| Trouble during updates | A server that is told to stop answers the requests that have arrived and finishes what it is doing, within 8 seconds. Only for requests that have told a service to do something it takes longer, at most 70 seconds more. A new one refuses to start when the database does not fit the program. `migrate` first makes the indexes on columns that are there. On a table of 16 MB or more, people go on saving meanwhile. Then it changes the tables as a whole or not at all, and never waits long for one, because that would hold up everyone else. When that fails for another reason than a busy table, the indexes go again, so that a new `unique` does not refuse what the version that runs saves. Others can read and save while it compares the rows with a new rule, or fills in what an older version did not have. With `deploy`, the old version goes on until the front page of the new one works. Until then the database keeps what the old one needs to start again: `migrate add` only adds, and what is left over goes once the new one has the visitors. When the new one does not work, the old one's own `migrate` takes its rules out again, and empties what the new one had filled in for it |
| Someone on the way to the database | Outside of a network of its own, the connection is always encrypted, and there is no setting that takes any certificate. One that nobody known has signed is only enough for Postgres together with a long password: it shows that it knows that password, and that it is at the other end of this same connection. Whoever only passes things on has another certificate. For MySQL, the certificate has to be known |
| Tables that another program fills | Nothing in there is trusted. A value that its type cannot have ends the request, and the page does not say what it was. No code opens anything with fewer than 16 characters, in there or in a table of our own, where an older version can have put one. `migrate` lets the program try each of its queries before it goes online. It refuses two names for one table, because the lines of one would not count for the other, and links that take `A` and `a` for the same where the ids do not |
| Trouble with the database | Nobody waits forever for one that has gone silent: a visitor waits at most 30 seconds, and a program that starts or runs `migrate` gives up too. When the answer to a save gets lost, the program asks over another connection what became of it, for up to 10 seconds, so whoever saved something hears whether it is there. Only when that gives no answer either, or none that is certain, as after some crashes, they hear that nobody knows |
| Losing everything with the server | `deploy` sets up a daily backup in another place, once the settings say where. It is locked before it leaves the server, with a key that also has to be kept somewhere else. The first one is made right away, so that a mistake shows, and a later `deploy` says so when the last one is older than two days. One that breaks off halfway does not count. The program knows nothing of them: another user makes them. Putting one back tries the program with it next to the site, and ends all logins, because a stolen one could be in there. What the site had up to that moment only goes when all of it has arrived on the computer of whoever asked for this |
| One program on a server harming the others | `deploy` gives each users and a database of its own, without any rights, and systemd shows it little else. Its settings are out of its own reach as well: systemd reads them and hands them over. The old and the new version are two users, so whoever breaks into the old one during an update cannot look into the new one, or stop it. Nor can the old one stay: 80 seconds after it has been told to stop, it is gone. It cannot change what Caddy does, which normally every program on the server can. Nor can it get past Caddy to another one, or take its place while that starts again: visitors come through a socket that systemd holds, and only Caddy can use it. The database gives it at most three quarters of the connections, and it closes them when nobody has visited for a minute. When a site moves away from a server that someone broke into, that one can run nothing at the new server, and nothing at the computer of whoever moves it. Only data, settings and a certificate go along, but those can have been changed |
| Leaked secrets | What people type as a password (`Secret`) and the keys of a server (`SecretKey`) cannot be logged, shown, stored or sent. The compiler knows private keys, and the keys of 17 well-known services, by their looks. It refuses them anywhere in the code, also in a comment, and in the files of `public`. The header of a service that is for a key has to take it from a `SecretKey`. The compiler does not repeat what it finds, and `oplang explain` lists which code uses which key. What is said about a wrong setting never has its value in it. A secret or a token cannot be in the path of a link, because paths are written to the log when a request fails |
| A program that looks different from what it does | Characters that nobody can see, or that show others in another order, are refused, also in texts and comments. Emoji and some languages are written with three kinds of them (U+200C, U+200D and those that pick how a character is drawn). Those pass only directly after a visible character that English is not written with, so never after a name like `admin`. What `oplang explain` shows of the code is on one line and without comments, so that nothing in it can pass for an answer |
| A folder that decides how it is built | Checking and building a program runs nothing that came with its folder. Cargo and the Rust compiler are started somewhere else, so a `.cargo/config.toml` or a `rust-toolchain.toml` there names no other programs to build with. Only the Rust that oplang wrote is built: whatever else is in `.oplang` is removed first, such as a `build.rs`. No `.opl` file is read or fixed through a link that leaves the folder, and nothing of the build is written through one. `.oplang` itself can only be a link into the folder that `CARGO_TARGET_DIR` names, which no program's folder can set, and there only to a folder that is empty or that oplang built in before. `./oplang` lets cargo keep its work outside of the folder, in a Docker volume, and removes a `target` that is in `.oplang`: a ready-made build could have come with the folder, and cargo takes that for its own work when the dates fit. Whoever runs the compiler without `./oplang` and without `CARGO_TARGET_DIR` builds in `.oplang/target`, and has to know where the folder came from |
| Links and requests that someone made up | A signature needs the key (HMAC-SHA256). What it is for is part of it, and so is where each value begins and ends, so none can be used for something else. It is made with a key that comes from the one in the settings, so it never is what a service with the same key would send. Comparing takes as long for a wrong one that is almost right |
| Poisoned packages | There are no packages yet. When there are: no install scripts, and no access unless granted |
| An AI agent overreaching | Effects are declared on every function and route, and `oplang explain` lists them. Blocking a change that adds one is not built yet |
| Memory bugs | No unsafe code in the language |

**Known gaps:** inside a network of your own, the connection to the database is not encrypted, unless its address asks for that. A request that saves in two databases can end with only one of them saved, when the server or the line breaks between the two. The visitor then hears that nobody knows, and the log says it, but nothing repairs it. The program speaks plain HTTP and needs a proxy for HTTPS, which `deploy` sets up. Elsewhere, `OP_PROXIES` has to say so, or the login limit sees every visitor as one address, and an attacker could briefly lock someone out. Passwords are not wiped from memory after use, and the keys of a server stay there. A signature has no end of its own, and only a new key takes it back, together with all others. Mail that waits for its mail server is in the database as it will be sent, with the tokens in it. When the line to the mail server breaks just after it took a message, it gets that one again. Files from visitors stay as they are: nothing looks for viruses, and a photo can still say where it was taken. The rules for time zones are as old as the build, so an app has to be built again when a country changes its clocks. `.date_in(zone)` in a query goes by the rules that Postgres has, which can be older or newer. In a table of another program, nothing checks that the row is there which a new one points to, or keeps out what does not fit. `.without(zone)` on a stored list does not find an older name for the same zone that another program wrote. The compiler follows an address that nobody has confirmed, and a value that is loaded, changed and saved, through names and functions, but a program can take detours that it does not see. It does not know whether a row that is locked before counting is one that all of them share. So those rules find mistakes, and do not stop someone who wants to get around them. Who may read a row is only known for tables that say so: comments on a private note have to be `owned by note`, or every route decides who sees them. Whoever can set a column of their own account that a line goes by, such as `role`, gives themselves what the line gives, and the compiler does not say so. A read that shares a connection with one that turns slow within the same 20 ms still waits for it. Caddy does not limit how many connections one visitor has, as the program itself does. Caddy compresses pages, so someone who watches the network could try to guess a secret on a page from its size (BREACH). For each guess the visitor would have to click on something, because other sites cannot open a page in their name in any other way. Whoever takes over the whole server can also remove its backups, unless the place where they are keeps for a while what is removed. The sites on one server share its disk, its processors and Postgres, so one that is taken over can still fill those up, and then the others are slow or stand still. Nobody outside the project has reviewed any of this.

**Not covered:** wrong business rules, stolen passwords, bugs in the operating system, Rust or Postgres, and mistakes in our own compiler. No language can promise "secure against everything."

## Left out of v0

Mobile and desktop apps, a program's own tables in another database than Postgres, a public package registry, and calling arbitrary Rust libraries.

## Build order

1. **Speed proof.** Done, see `bench/`.
2. **Compiler.** Done, see `compiler/`.
3. **Web layer.** Done, see `runtime/`.
4. **The test** below. Done with TypeScript, not yet with Rust.
5. **Files, mail and other services.** Done.
6. **Going online.** Done, see `deploy/`.
7. **Later.** Browser interactivity, packages.

## The test

AI builds the same app several times in OPlang, TypeScript and Rust: a multi-user notes app with login, search, sharing and file upload. Same models, same prompt, same hidden tests.

| Measure | Target | December 2026 |
| --- | --- | --- |
| Works | Hidden-test pass rate at least equal to TypeScript | Met: 6 of 6 programs passed everything, with TypeScript 3 of 6 |
| Security | Fewer holes than both, using the same attack suite | Not shown: no attack reached someone else's data in any program |
| Speed | Within 10% of the hand-written Rust version | Met, see the README |
| AI cost | Fewer total tokens than Rust | Not measured |

If it misses on security or speed, the design changes before we add features.

**What was done.** The app was a site where people keep contracts and receipts: accounts, a list with amounts and a search, files, sharing a paper with someone who may read or change it, and a public link that can be withdrawn. Claude wrote it twelve times: three times in each language with Sonnet 5.6, and three times with Haiku 5.5. For OPlang it got `GUIDE.md`, for TypeScript any packages that it wanted. Then came 77 hidden checks: 35 for what was asked, 33 attacks, and 9 for a second line of defense, such as the flags of a cookie. All of it is in [bench/ai/](bench/ai/README.md), to do it again. Except for the checks, the numbers below are averages.

| | OPlang | TypeScript |
| --- | --- | --- |
| Checks passed, Sonnet | 77, 77, 77 | 77, 77, 77 |
| Checks passed, Haiku | 77, 77, 77 | 74, 70, 76 |
| Lines of code, without empty ones | 445 | 946 |
| Minutes to write it, Sonnet and Haiku | 4.8 and 9.9 | 3.8 and 7.5 |
| Tokens written, Sonnet and Haiku | 21,000 and 74,000 | 33,000 and 83,000 |
| New tokens read, Sonnet and Haiku | 89,000 and 141,000 | 60,000 and 113,000 |
| Pages per second with 2 processors, a list and a paper (Sonnet) | 5,900 and 10,000 | 2,000 and 2,000 |
| Planted mistakes that went online | 10 of 34 | 34 of 34 |

What went wrong in the three TypeScript programs by Haiku: two answered odd text with status 500, one of those also spoiled file names with other letters and refused a file of exactly the largest size, and in all three a stranger could lock someone out by guessing passwords.

The planted mistakes were the same in both languages, one for each attack, put into one program one at a time. In OPlang, the compiler refused 11. Another 13 cannot be made, because the runtime does that part. The hidden checks noticed every one that went online.

**What it showed about OPlang.**

- Of the 10 that went online, 5 were about who may see or change a shared paper. The compiler checked the owner of a row, but sharing switched that off: 121 of the 221 queries said `any_owner`.
- A query could not look for any number of words. Sonnet wrote them out one by one. Haiku loaded all papers to look through them, which ended in an error from 64 MB on.

**The same again, after both were in the language.** Now lines in a table say who may do what, and `all(... for w in words)` looks for any number of words. Haiku wrote the site three more times and Sonnet once, with the same task and the same checks. TypeScript did not change, so it was not written again.

| OPlang | Before | After |
| --- | --- | --- |
| Checks passed | 77 of 77, six times | 77 of 77, four times |
| Queries that say `any_owner` | 121 of 221 | 21 of 150 |
| Lines of code, without empty ones | 445 | 394 |
| Minutes to write it, Sonnet and Haiku | 4.8 and 9.9 | 4.1 and 6.9 |
| Tokens written, Sonnet and Haiku | 21,000 and 74,000 | 18,000 and 73,000 |
| New tokens read, Sonnet and Haiku | 89,000 and 141,000 | 94,000 and 141,000 |
| Computing time for the list and for one paper, server and database together (Sonnet) | 0.83 and 0.48 ms | 0.59 and 0.62 ms |
| Planted mistakes that went online | 10 of 34 | 9 of 34, and 2 of those change nothing |

All four wrote the same lines about sharing into their tables. Of the 21 queries that still say `any_owner`, 14 look up an account, and the others are for the public link. Two of the mistakes about sharing went online. One takes the `where .can_edit` out of a line in a table, and then readers can change a paper. No compiler can know that this is wrong, but `oplang explain` lists the line. The other one shows papers that someone shared among one's own. The two that change nothing leave out checks that the table makes anyway. The other five went online before as well: saving over what someone else has just saved, three about the public link, and the limit of five files. The hidden checks noticed all 7 that do something.

The page with one paper became slower, for two reasons. The database now checks in four queries whether this person may see the paper, which takes 0.10 ms. The rest comes from the program: this time Sonnet gave the public link a table of its own, and that takes one more query.

Another AI, told to break the new rules, found eight ways around them and one correct query that did not compile. Among them were a list that anyone could join, an account that counted as part of a team, and a calculation that gave away an amount in a hidden row. All of that is fixed, and has a test.

**Read this with care.** The author of the language wrote the task and the checks. It is one app, of a kind that OPlang was made for, written a few times by each model, and both sides knew that it would be attacked. After the changes to the language, Sonnet wrote it only once.

## Open questions

- How browser interactivity works: generated JavaScript, WebAssembly or both.
- How long-lived connections fit the per-request memory model.
