# Best practices

How to get a good and safe site out of an AI with OPlang. The first part is for whoever asks for the site. You do not have to read code for it. [The second part](#for-the-ai-and-for-whoever-reads-its-code) is for the AI, and for whoever reads what it wrote: what the compiler accepts, and can still be wrong.

The compiler finds a page that forgot to ask whose data it shows. It cannot know what you wanted. So these two things stay with you: saying it, and looking whether it came out.

## For whoever asks for the site

### Say who may do what

Most of what goes wrong is about that, and an AI fills in what you leave out.

| Instead of | Say |
| --- | --- |
| "A site to reserve tennis courts" | "Members sign in and reserve a court for an hour, at most two weeks ahead. Everyone who is signed in sees who has reserved what. Only the board can cancel what someone else has reserved" |
| "With an admin page" | "Ann is the first admin. An admin can make someone else an admin, and sees names, but not what people write to each other" |
| "People can share a list" | "Whoever made a list can let others read it, or also change it, and can take that back. They cannot pass it on" |

- **Say what must never happen:** a court that is reserved twice, an invoice that changes after it was paid. That can go into the tables, and then no page can break it.
- **Say how much there will be.** A page for 50 orders looks different from one for 50,000.
- **Ask for one thing at a time**, and commit in between, with git. Then you can always go back, and `oplang changes` has something to compare with.
- **Never give an AI a key, a password or real data of people.** It does not need them. It can say which setting needs a key, and `openssl rand -hex 32` makes one.

### Look at what `explain` says

`oplang explain <folder>` says what the app can do. The compiler makes that from the code itself, so it is true whatever the AI says about it. For each of the examples, that is about 100 lines:

| Part | Ask yourself |
| --- | --- |
| `DATA` | Does the site need all of this about people? What it does not keep cannot get out |
| `PAGES AND ACTIONS` | Does it say `who: anyone` where only some should get in? |
| `ANYONE CAN SEE` | Each column that pages show to people without an account. Is there one that is not for the whole internet? |
| `EVERY ACCOUNT CAN SEE` | The same for everyone who signs up |
| `HOW SOMEONE GETS A RIGHT` | Each place that can make someone an admin, or whatever else pages and tables ask for. Can only the right people get there? |
| `FIRST ROWS` | Should a new site have all of these, and only these? |
| `WHO ELSE MAY DO WHAT` | Did you ask for each of these lines? `everyone` is the whole internet |
| `CROSSES ACCOUNTS` | Each of these looks at the data of all people. Who gets to that page, and what does it show? |
| `WHAT CAN BECOME WHAT` | Can something that is paid become unpaid again? |
| `LETS WHOEVER GETS A MESSAGE INTO AN ACCOUNT` | Do these mails go to the address of that same account? |
| `STARTS PROGRAMS` | Each of these can do on your server what its user there can. Who can get it started, and would you give those people that? If a job with `every` does, look at who can add the rows that it goes through |
| `SENDS MAIL`, `OTHER SERVICES`, `SENDS PEOPLE TO OTHER SITES`, `COOKIES`, `JOBS` | Do you know what each of them is for? |
| `FILES THAT ANYONE CAN OPEN` | Is something in there that is not for everyone? |

### After every change, look at what is different

`oplang changes <folder>` compares with the last commit. Say you asked for a nicer list of notes, and this comes out:

```
WHO ELSE MAY DO WHAT (worth a human look)
  changed: Note
    new: everyone with an account may read it (data.opl:18)
```

The site works, the list is nicer, and everybody can read the notes of everybody else. It was one line in a table. This is the moment to ask why.

Ask that too when one of these is new: `any_owner`, `owned by nobody`, `in any order`, `read by everyone`, or a route that is `public`. Each of them is right sometimes. But they also make an error of the compiler go away, and then they are wrong.

### Try it as somebody else

- Sign in as two people, in two browsers, and be a third one who has no account. Copy the address of a page that only one of them may see, and open it as the others.
- Where a page changes by itself, leave it open in one browser and save something in the other. Look at what shows up, and for whom it does not.
- Do what you said must never happen. Reserve the same court twice. Order 0 pieces, and a million.
- Work out two or three results by hand, and ask for `test` blocks with those: three nights at 80, with 10% off, are 216.00. Then no later change can break that without anyone noticing.
- Look at it on a phone, and use it once with only the keyboard.

### When it has a map, an editor or a script of someone else

- Ask what each script gets. `explain` lists that under `SCRIPTS OF OTHERS`. Whatever is there, whoever wrote the script can have. So a map of customers gets a place and a number, and not their names.
- Ask for the ones that come with OPlang first. They reach no one, except for the pictures of a map.
- A film of YouTube, a map of Google or the pictures of OpenStreetMap tell those companies who looks at your page. In many countries you have to say so, or ask first.
- What such a script gives back can be anything. Look whether the route checks it.

### If you have the app already, in another language or framework

It has to be written again, whatever it was made with: OPlang runs no code of other languages on the server, and nothing of the app in the browser. The old one is a good description of what you want.

- **First look whether it fits.** Maps, charts and an editor for text come with OPlang, and a script that draws something can run in a cage. Components that make the pages, working on without a connection, messages that arrive when the page is closed, Google Analytics and ads are not possible. If the app is about one of those, leave it where it is.
- **Begin with who may do what.** In many apps, the rules are spread over the whole code, and some are only in the browser, where anyone can go around them: a button that is hidden, a page that the router keeps back. Have the AI make a list of all rules in the old app and where each is checked, and read that list yourself. Then each of them becomes a line in a table or an `access`, with a test that opens the page as someone who may not.
- **Go page by page.** For each one: what does it show, and what can people do there? Ask for that, and not for a translation of the old code.
- **Keep the old one running** until you have tried the same things in both. Try the new one with made-up data first.
- **What people have saved** can stay in its database, if that is Postgres, MySQL or MariaDB: OPlang can work with tables of other programs. Make a backup before the new app writes to it.

[MIGRATING.md](MIGRATING.md) has the order of work, how to compare the old app with the new one, and what takes the place of what in the languages and frameworks that someone has moved from so far. `GUIDE.md` has a table for the AI, for what runs in the browser.

### Before it goes online

- [ ] `check` and `test` have nothing to say, and you have read `explain`.
- [ ] As long as the README calls OPlang an early preview: only test data in there, and nothing that would hurt someone if it got lost or out.
- [ ] The settings are in `.env.example.com`, and git ignores that file. Every key was made with `openssl rand -hex 32`, and is used for one thing only.
- [ ] Backups go to another place, with `OP_BACKUP`, and you have the key for them somewhere else too.
- [ ] You have put a backup back once, while nothing was at stake.
- [ ] Mail arrives. Try "I forgot my password" with an address of your own.
- [ ] Someone who knows the law in your country has said what the site needs: often a privacy statement, and a way to see and delete what is kept about someone. OPlang does not know that, and neither does an AI.

### Once it is online

- **Small steps:** change one thing, read `changes`, try it, `deploy`. When something is wrong, go back to the commit before, and `deploy` that.
- **Update OPlang** now and then: `oplang update`, then `check`, `test` and `deploy` for each site. Its web server is a part of your program, so when a hole in it is fixed, your site only has that after a new `deploy`.
- **Update the server too**, such as with `apt update && apt upgrade`. `deploy` does not do that for you.
- **Read the log** once in a while. [SERVER.md](SERVER.md#looking-after-it) says how.
- **When someone got in, or sees what they should not:** take the site offline first, as it says there, and look for the reason after that. Then give it new keys and passwords. If it was the server itself that someone broke into, start with a new one.

## For the AI, and for whoever reads its code

[GUIDE.md](GUIDE.md) is the whole language. All of the following compiles, so nobody but you will notice it.

**Who may do what**

- Say it in the table, and not in each route. An `any_owner` needs a reason that a line in the table cannot give, such as an account that is looked up by its address, or a total for admins.
- Whoever may change a column that a line goes by can move the row to where they have more rights. The compiler refuses it when people can set `.role` in their own account to anything, also in a function or by a word like `form.kind == "boss"`, and not when they get there in two steps, or through another table. `explain` says `So they can change who may do what`, and `which anyone can get with POST /...`. Read each of those.
- A page that only shows fewer buttons protects nothing. The route that they lead to has to refuse.
- Give the same answer whether or not there is an account, a code or an invitation. Otherwise the answer tells who is a member.
- Load only what a page shows, with `into`, when a row has more in it than this person should know.

**Two people at the same moment**

- Let the database decide: `unique` in the table, or a condition in the `where` of the update, and look whether it changed 1 row. Only where that is not enough, use `lock`, on the row that everyone needs who looks at the same.
- A status is an `enum` with `then`, and not three columns with yes or no that can contradict each other.
- What may happen only once, such as paying out, has to be saved in the same request that finds out that it had not happened yet.
- In a form that someone can have open for an hour, send a `version` along.

**Other services and mail**

- Call a service last, and save what came out of it before anything else can go wrong. Give it an id of your own, so that it recognizes the same order when it gets that twice.
- What nobody waits for belongs in a job. A job can run a second time after a crash, so doing it twice must not do harm.
- Write `again 2 times` only for a program that knows what it has done already, like an agent with a saved session. And give a program a token that can do as little as possible: it can do with it all that the token can.
- Services send their messages again, and in another order. Look at what the message says, and not at how many there were.

**What people send, and what the site keeps**

- Give each number the limits that it has in real life, and not just some limits. `max 99` for how many tickets someone can order is an answer to a question.
- Nothing that others may not see belongs in a path, because paths end up in the log. Use `query` or `form`.
- The compiler compares the inputs of a form with the route that it goes to, but not those that a function makes. Compare them yourself.
- A photo from a phone can say where it was taken. Tell people, when others can open it.
- Money is a `Decimal`, a day is a `Date`, and whoever types a time also has a `Zone`.
- Decide how long things stay. A job with `every day` can delete what nobody needs any more. `cascade` decides what goes along when someone deletes their account. Let them do that.
- A link that was signed is good forever, unless its last day is part of what was signed.

**Pages that change by themselves**

- `live` goes on the part that changes, and not on the whole page. Every open page asks again when something changes in what it reads, so give it few queries, each with a `limit`.
- Whoever has such a page open can notice that something was saved in what it reads, also when they may not see that row. Where that already says too much, leave `live` out.
- A list that people sort sends all its ids. Look whose each of them is, as with any other form.

**Pages that many people open**

- `oplang explain` says after `kept:` whether the server makes a public page once for everyone, or each time anew, and why. The usual reason is `clock` for something small.
- What changes all the time, like a counter, goes into a table of its own. Otherwise each change also ends what is kept of the rest.

**So that it stays good**

- Write a test that opens pages for every rule about who may see or change what: `as ann post ...`, and then `as bob get ...`, who may not.
- What only a job or another service brings, a test adds itself with `db.insert(...)`. Never make a route for that: it would go online with the rest.
- Put what can be worked out into functions without effects, and test them where it gets difficult: with nothing, with 0, with the last day of February, with the night when the clocks change.
- One function for the layout of all pages, one `type` for fields that two routes share, and one name for the rows that a list, its count and its total have in common.
- Write a comment where someone would ask why, and not where the code says what.
- Before you say that it is done, run `explain`, and compare it with what the person asked for, line by line. Say what is not in there, too.
