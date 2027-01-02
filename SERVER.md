# A site on your own server

What `oplang deploy` and its relatives do, how to look after a site, and which settings a program takes. All of these change a real server or hold what people have saved. So when an AI works for you, it should only run them when you ask for it.

`deploy` and `move` need the app itself. They take the folder that you are in, or the one that you put at the end.

```sh
oplang deploy root@203.0.113.7 example.com
```

You need a server that you can reach with `ssh`, and a domain whose A record has the address of that server. The server can have Debian 12, Ubuntu 22.04, AlmaLinux 9, Rocky Linux 9 or CentOS Stream 9, or a newer one of these, or Fedora. This tests the app, builds it, and sets up the rest: [Caddy](https://caddyserver.com) for HTTPS, Postgres, and a service that starts again after a crash or a restart. The first time takes a few minutes. If `ssh` needs another port or key for that server, put those in your `~/.ssh/config`.

Where a line begins with `root@203.0.113.7:`, it is that server that says so, and not your own computer. Someone may have broken into it, so think before you do what it asks for.

Run it again to put a new version online. Nobody on the site notices, because the old version goes on until the front page of the new one works. If that never happens, visitors keep the old one, and the database stays as that one needs it, or `deploy` says what is in the way. Only the front page is tried, so write `test` blocks for the rest, which can open pages as different visitors. They run on your computer, with an empty database of their own. When one of them fails, nothing is sent to the server.

- **Settings** go in a file `.env.example.com` in the folder of the app. Keep it out of git. The server remembers them, so later the file only needs what changes. `HOST`, `PORT`, `OP_URL`, `OP_PROXIES` and `OP_JOBS_LATER` do not belong in it, because `deploy` knows them. With a `DATABASE_URL`, the app uses that database, and no Postgres is installed. Whoever runs that one then has to make its backups.
- **Scripts of others with an address of their own** (`own address` in the app): make a second name that leads to the same server, like `guests.example.com`, and put `OP_GUESTS=https://guests.example.com` in the settings. `deploy` sees to HTTPS for it. A whole other domain keeps them further away from the site than a name under the same one.
- **Several sites** can share a server. Each has users and a database of its own, and cannot get at those of another. Each counts on 60% of the memory, unless you give it less with `OP_MEMORY_MB`.
- **Another web server**, such as nginx or Apache, cannot be on the same server. A Caddy that is there already keeps its own sites. Only its settings must not be open to every program on the server, as they normally are. `deploy` notices that, and says what to change.
- **The processor** can be x86-64 or a 64-bit ARM, whatever your computer has.
- **Another system** will do if it has systemd, and glibc 2.34 or newer. `deploy` then says what to install yourself.
- **Cloudflare**, or another proxy in front of the server: put the site online without it first ("DNS only"). Then add `OP_BEHIND=cloudflare` to the settings, or the addresses of the other proxy, like `OP_BEHIND=203.0.113.0/24`, and run `deploy` again. After that, switch it on, with the encryption mode "Full (strict)". Without that setting, the sign-in limit counts many visitors as one.

## Updates of the system

What `deploy` installs on the server gets its updates from the system, like everything else there. `deploy` does not switch that on. But each time, it says when Caddy or Postgres is older than the last version that closed a security hole. It only knows those that were out when your `oplang` was made. After `apt upgrade` or `dnf upgrade` it says nothing more, unless the makers of the system have no newer one yet.

- **Debian and Ubuntu:** where `unattended-upgrades` is on, as on most rented servers, it updates Postgres, and Caddy too: `deploy` adds the source of Caddy to it.
- **AlmaLinux, Rocky Linux, CentOS Stream and Fedora:** normally, nothing updates itself there until you install `dnf-automatic`, set `apply_updates = yes` in `/etc/dnf/automatic.conf`, and switch on its timer: `systemctl enable --now dnf-automatic.timer`. Newer versions of Fedora have other names for these. Leave `upgrade_type` at `default`. With `security`, Caddy gets no updates on the first three, because its source does not say which ones are for security. `deploy` cannot change that, and does not change what you have chosen for the whole server.

## Backups

```sh
oplang backup root@203.0.113.7 example.com            # all that the site keeps, in a file on this computer
oplang restore root@203.0.113.7 example.com file      # puts that back
```

That is what the site has in the Postgres on its server. A database of another program is not in there, and neither is one that `DATABASE_URL` names.

The server also makes one by itself every day, if you say where to. Not on that same server, because then they are gone together with it. Put these in `.env.example.com`, and run `deploy`, which makes the first one right away and says so if that does not work:

| Setting | |
| --- | --- |
| `OP_BACKUP` | Where to: storage that speaks S3, which most hosting companies rent out, like `s3:https://s3.eu-central-1.amazonaws.com/my-backups`. Or another server, like `sftp:me@backup.example.net:/home/me/backups`. `deploy` then says which key that one has to let in |
| `OP_BACKUP_KEY` | They are locked with this before they leave the server: `openssl rand -hex 32` makes a good one. **Keep it somewhere else too.** Without it nobody can open them, also not you |
| `OP_BACKUP_USER`, `OP_BACKUP_PASSWORD` | The name and the password for that storage. S3 calls them access key and secret key |

It keeps the newest 7, and one for each of the last 7 days, 5 weeks and 12 months. Everything about the people who use the site is in there, so older ones go. `oplang restore root@203.0.113.7 example.com` shows them all, and with the name of one behind it, it puts that one back. It asks first, and what the site had up to then comes to your computer. When Postgres on the server has not been updated since August 2025, it only says how to do that, because a backup that someone has changed could do more there than fill a database. Everyone has to sign in again after that, because a session that someone ended since could be in there. Links that work once, such as for a new password, stop working too, because someone may have used them. Mail that had not gone out yet is left out, and so are jobs whose time has come since, or both would happen twice.

The app does not know where its backups are, so whoever breaks into it cannot get at them. [restic](https://restic.net) makes them, so they can be opened without OPlang too.

## Another server

```sh
oplang move root@203.0.113.7 root@198.51.100.9 example.com
```

This sets the site up on the new server with all it has, and tries it there. Then the old one shows a page for a moment that says so, while the last of the data goes over. After that it sends everyone on to the new one, so the site works before and after you change the domain. Up to then, only the old one runs its jobs. If anything goes wrong on the way, the site goes on where it was.

If someone broke into the old server, do not move the site, because its settings and its data come along, and both could have been changed. Put it on a new one with `deploy`, with new keys and passwords in `.env.example.com`, and then `restore` a backup from before that.

To take a site off a server, with its database: `oplang remove root@203.0.113.7 example.com`. It asks first, stops the site, and saves all that it has on your computer before anything goes. If it breaks off halfway, run it again. Caddy and Postgres stay.

## Looking after it

As root on the server:

| | |
| --- | --- |
| Read the log | `journalctl -u 'oplang-example.com@*'` |
| Find what made it crash | `journalctl -u 'oplang-example.com@*' -g panicked`. Each line says which line of the `.opl` file it was. In a statement over several lines, that is the one where it begins |
| Read what starts its programs says, if it has any | `journalctl -u 'oplang-work_example.com@*'` |
| Read what its backups say | `journalctl -u oplang-backup-example.com` |
| Look into the database | `cd / && runuser -u op_example_com -- psql` |
| Make someone the first admin, if the app has them and no `first_rows` that add one | `cd / && runuser -u op_example_com -- psql -c "update \"user\" set admin = true where email = 'ann@example.com'"` |
| Take the site offline, but keep its data. Another `deploy` brings it back | `systemctl disable --now oplang-example.com@{a,b}.{socket,service}`, then `rm /etc/caddy/oplang/example.com` and `systemctl reload caddy`. If it starts programs, also `systemctl disable --now oplang-work_example.com@{a,b}.service` |

## Pages that change by themselves

An app that has `live` in its pages needs nothing else on a server that `deploy` has set up. Elsewhere:

- **Each open page keeps a connection open**, as long as someone looks at it. All of them together get at most half of the connections that the program has room for. The rest is for everything else.
- **The proxy has to pass on what comes right away**, and not collect it first. Caddy does that by itself. nginx needs `proxy_buffering off`.
- **Several servers with one database** tell each other what changed, with `LISTEN` and `NOTIFY` of Postgres. That does not work through a connection pooler that gives each transaction another connection, such as PgBouncer with `pool_mode = transaction`. Then an open page only shows what was saved on its own server, until someone loads it again.

When the log says `[later] changes by other servers do not show up in open pages for now, and no answer is kept`, that connection broke. The program tries again every few seconds.

## Answers that are kept

What anyone may open and what is the same for everyone, like a blog post, is made once, and then given to all who ask, until something changes that it shows. A browser that has it already only hears that it is still the same. The app needs nothing for that, and `oplang explain` says for each page whether it is so. All of them together take at most a sixteenth of the memory. Several servers with one database tell each other, in the same way as above. Behind a connection pooler where that does not work, a change through another server can take up to 10 seconds to show up, or as long as `OP_KEEP_SECONDS` says.

## Settings of a server

Without `deploy`, the program that `build` makes is all a server needs, next to Postgres. Run it with `migrate`, which makes and updates its tables and puts the `first_rows` into a new database, and then with `serve`. For an update without a break, run the new program with `migrate add` first, which leaves what the old one needs in the database, and with `migrate` once the old one has stopped. `migrate tables` leaves out the `first_rows`, for a database that gets its rows from somewhere else. With `check` it only says whether its settings are right. It takes them from the environment:

| Setting | |
| --- | --- |
| `DATABASE_URL` | Such as `postgres://user:password@127.0.0.1/name`. Outside of your own network, the connection is encrypted unless the address itself says `sslmode=disable`, and the database has to show who it is: with a certificate that someone known has signed, or with one in `OP_CA`. Many who rent out databases sign their own. Then a password of at least 16 letters, made by chance, will do as well. Not with `sslmode=verify-full`, `sslmode=verify-ca` or `sslrootcert=` and a file: then only the certificate counts. Without encryption, the password itself is never sent, unless the address says `send_password=yes` |
| `APP_...` | What the app itself asks for in its `settings`, such as `APP_SHOP_NAME`. `oplang explain` lists them. When one is missing or wrong, the app says so and does not start. An empty one counts as not set. A secret key can also be in a file, with `APP_LINK_KEY_FILE=/run/secrets/link_key` |
| `OP_URL` | What people type to get there, such as `https://example.com`. Feeds, sitemaps and shared links need it, because they hold whole addresses |
| `HOST`, `PORT` | Where to listen. Normally `127.0.0.1` and `8080`. With `StandardInput=socket`, systemd can give it a socket that only the proxy may use, as `deploy` does |
| `OP_MAIL`, `OP_MAIL_FROM` | Only for an app that sends mail: the mail server, such as `smtps://name:password@smtp.example.com` (or `smtp://` for port 587), and whom mail is from, such as `Shop <hello@example.com>`. `OP_MAIL=log` writes mail to the log instead, to try things out. In a password, write `%40` for `@`, `%2F` for `/` and `%25` for `%` |
| `OP_CA` | Certificates to trust as well, for databases, and for services and mail servers inside a company: the name of a file, or the text itself. One that may sign others counts for everything that it has signed, and for every connection of the app. Any other counts for itself, for the names in it, and until it ends. For one database only, name the file in its address: `sslrootcert=` for Postgres, `ssl-ca=` for MySQL. There, the certificate of that database may have another name in it |
| `OP_GUESTS` | Only for an app with a `guest` that has an `own address`, and then required: where those scripts run, such as `https://guests.example.com`. That name leads to the same server, and must be another one than that of the site |
| `OP_PROXIES` | How many proxies visitors come through, usually `1` for the one that does HTTPS. Without it, the limits for signing in and for mail from a `public` route count everyone as one visitor. Only set it when nobody can reach the program any other way |
| `OP_THREADS`, `OP_READERS`, `OP_WRITERS` | Threads, and database connections for each. Normally chosen from the processors, the memory, and what the database allows. Each is at most 1024. After a minute without visitors, the connections are closed. An app with `live` pages, or with answers that it keeps, takes one more while people use it |
| `OP_EXTRA_READERS`, `OP_EXTRA_WRITERS` | Connections that all threads share: for reading while a query is slow, and for requests that wait in the middle of saving, for a service or for their turn to hash a password. The second one is about how many people can pay at the same moment |
| `OP_JOBS`, `OP_JOBS_LATER` | Only for an app with jobs: how many of them run at the same time, normally up to 4. Each needs a database connection. With `0`, this server leaves them all to others that have the same database. With `OP_JOBS_LATER=1`, it begins with them when it gets the signal `USR1`, as the new server does at the end of a `move` |
| `OP_PROGRAMS` | Only for `work`: how many programs it runs at the same time, normally 4 and at most 64 |
| `OP_KEEP_SECONDS` | How old an answer may get that the server keeps for everyone who asks the same, normally 10 and at most 60. What the app itself changes shows up at once. This is for what it does not hear of, like a change by hand in the database, or by another program. With `0`, nothing is kept |
| `OP_MEMORY_MB` | How much memory to count on, at least 128. Normally all there is, or the limit of the container |

An app that starts programs of the server (`program` in its code) needs a second process next to `serve`, with the same settings: `./app work`. `serve` never starts one itself. It runs on the computer that has those programs, and can run on more than one. Told to stop, it ends the programs that it runs and says of each that the server stopped, within about 30 seconds. With the signal `USR1` it starts nothing more, and ends when all that it runs has ended.

`oplang deploy` sets that up, with a user of its own for those programs, such as `opw_example_com`:

- **The programs themselves are up to you:** install them on the server, where everyone can run them, such as in `/usr/local/bin`. Not in `/home` or `/root`, which they do not see. `deploy` says which ones are not there.
- **They have one place that stays:** `/var/lib/oplang/example.com`. For one that keeps something there, such as its settings, write `"HOME": "/var/lib/oplang/example.com"` behind the program. To set one up by hand: `runuser -u opw_example_com -- env HOME=/var/lib/oplang/example.com /usr/local/bin/agent`. No backup has it, and `move` does not take it along. `remove` takes it away.
- **They get at neither the settings of the site nor its database.** They can use the network, and read what everyone on the server can read. All of them together get at most half of the memory.
- **An update does not end what runs.** The old version waits for it, and the new one starts what comes after that. The next update ends it, if it still runs by then. So do `restore`, `move` and a restart of the server, and then the run says that the server stopped.

Without `deploy`, make a second service of systemd with `ExecStart=/srv/app/app work`, `Restart=on-failure` and a user of its own that can do little, because a program can do all that its user can. With `Delegate=yes`, each program gets the `memory` and `processors` that the app says. Leave `KillMode` as it is, so that nothing stays when the service stops.

Told to stop, `serve` answers the requests that have arrived and finishes what it is doing, within 8 seconds. Only when someone has just paid it takes longer, at most 78 seconds. A job that needs more than that is undone, and runs again when a server is there. Docker ends it after 10 seconds, unless it was started with `--stop-timeout 80`.
