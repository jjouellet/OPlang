"""Puts a site on a throwaway server with the real ./oplang deploy, and looks at
what became of it. Usage: deploy.py new|used, from tests/deploy.sh. The new server
has nothing on it. The used one has Postgres, Caddy, someone's site and a firewall."""
import glob, http.client, json, os, pty, re, select, signal, socket, ssl, subprocess, sys, threading, time, urllib.parse as U
from concurrent.futures import ThreadPoolExecutor
from client import check, finish, until

SERVER, BUILT, W = os.environ["SERVER"], os.environ["CARGO_TARGET_DIR"], "/tmp/deploy"
SHOP, OTHER = "shop.internal", "a-shop-with-quite-a-long-name.other.internal"
MOTTO, KEY = "It\"s \\ $HOME `id` #1 100% é", "a-key-that-signs-links"
def put(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: f.write(text)
    os.chmod(path, mode)
# This is in the container of the toolchain already, so `docker run` only has to
# run the compiler. What it builds stays for the next time, and for the other half.
put(f"{W}/bin/docker", f"""#!/bin/bash
case "$1 $*" in
  image*Architecture*) dpkg --print-architecture ;;
  run*) while [ "$1" != oplang ]; do case $1 in *:/out) ln -sfn "${{1%:/out}}" /out ;; esac; shift; done; exec flock {BUILT}/lock "$@" ;;
esac
""", 0o755)
# A computer whose clock is two days behind sends files with that date.
put(f"{W}/bin/tar", """#!/bin/bash
[ -z "${OLD_CLOCK:-}" ] || set -- --mtime='2 days ago' "$@"
exec /usr/bin/tar "$@"
""", 0o755)
put(f"{W}/key", open("/k/key").read(), 0o600)
put("/root/.ssh/config", f"Host *\n  IdentityFile {W}/key\n  StrictHostKeyChecking accept-new\n  LogLevel ERROR\n", 0o600)
put(f"{W}/site/site.opl", open("tests/server/site.opl", encoding="utf-8").read())
os.makedirs(f"{BUILT}/site", exist_ok=True); os.symlink(f"{BUILT}/site", f"{W}/site/.oplang")
# ssh passes the language of a computer on, and these two the server does not know. The second one is what a Mac says.
COMMAND, ENV = ["/w/oplang", "deploy"], {**os.environ, "PATH": f"{W}/bin:{os.environ['PATH']}", "CURL_CA_BUNDLE": f"{W}/root.crt", "LANG": "nl_NL.UTF-8", "LC_CTYPE": "UTF-8"}
LINE = ["-o", "ControlMaster=auto", "-o", f"ControlPath={W}/line-%r", "-o", "ControlPersist=60"]

def deploy(site=SHOP, settings=None, who="root", **more):
    """What it says, and how it ends."""
    if settings is not None: put(f"{W}/site/.env.{site}", settings)
    r = subprocess.run([*COMMAND, f"{who}@{SERVER}", site, "site"], cwd=W, capture_output=True, text=True, stdin=subprocess.DEVNULL, env={**ENV, **more})
    return r.stdout + r.stderr, r.returncode
def there(command, away=False, **k):
    """What a command says on the server. `away`: the server may be gone just now."""
    r = subprocess.run(["ssh", *LINE, f"root@{SERVER}", command], capture_output=True, text=True, **k); said = (r.stdout + r.stderr).strip()
    # 255 is ssh itself. What it says then is not what the command said, so nothing after this would mean anything.
    if r.returncode == 255 and not away: print("FAIL the server cannot be reached:", said[:300], flush=True); sys.exit(1)
    return said
def names(all):
    """From now on, these lead to the server."""
    with open("/etc/hosts", "a") as f: f.write(f"{SERVER} {all}\n")
    there(f"echo '127.0.0.1 {all}' >>/etc/hosts")
def trust(): put(f"{W}/root.crt", there("cat /var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt") + "\n")
def ask(path, method="GET", form=None, cookie="", site=SHOP, keep=None):
    """A visitor, who only trusts the certificate if it is right."""
    c = keep or line(site)
    c.request(method, path, form and U.urlencode(form), {"Cookie": cookie, "Accept-Encoding": "gzip", **({"Content-Type": "application/x-www-form-urlencoded"} if form else {})})
    r = c.getresponse(); body = r.read()
    if not keep: c.close()
    return r.status, body, r
def line(site=SHOP): return http.client.HTTPSConnection(site, timeout=30, context=ssl.create_default_context(cafile=f"{W}/root.crt"))
def motto(site=SHOP):
    try: return json.loads(ask("/motto", site=site)[1])["motto"]
    except (OSError, ValueError, http.client.HTTPException) as e: return repr(e)
def ann():
    """Signs her up, and gives her cookie."""
    return ask("/register", "POST", {"email": "ann@example.com", "password": "correct horse"})[2].getheader("set-cookie", "").split(";")[0]
def current(site=SHOP): return there(f"readlink /opt/oplang/{site}/current")
def readme(about):
    """Does what README.md says there, with the names of this site."""
    row = next(l for l in open("README.md", encoding="utf-8") if l.startswith(f"| {about}"))
    return "\n".join(there(c.replace("example.com", SHOP).replace("example_com", SHOP.replace(".", "_"))) for c in re.findall("`([^`]{9,})`", row.split(" | ")[1])).strip()
def closed(name): return there(f"for how in http://127.0.0.1:2019 '--unix-socket /var/lib/caddy/admin.sock http://localhost'; do runuser -u {name} -- curl -s -m 5 $how/config/; echo $?; done; runuser -u {name} -- flock -n /run/oplang-deploy.lock true 2>/dev/null; echo $?") == "7\n7\n66"
def connections(): return there("cd /; runuser -u postgres -- psql -tAc \"select current_setting('max_connections'), rolconnlimit from pg_roles where rolname = 'op_shop_internal'\"")
def answers(port):
    try: socket.create_connection((SERVER, port), 3).close(); return True
    except OSError: return False

def new():
    # ---- a server that will not do, and settings that are missing ----
    there("systemd-run -q --unit other perl -MIO::Socket::INET -e 'IO::Socket::INET->new(Listen => 5, LocalPort => 80) and sleep 1000'")
    said, code = deploy()
    check("another web server stays alone", code == 1 and "already answers on port 80" in said and "Checking" not in said, said)
    there("systemctl stop other")
    said, code = deploy()
    check("says what is missing, and where to put it", code == 1 and "APP_MOTTO is required" in said and "APP_LINK_KEY is required" in said and f"site/.env.{SHOP}" in said, said)
    check("and changes nothing until it is there", "none" in there("command -v caddy psql || echo none"))

    # ---- the first time ----
    there("mkdir /tmp/oplang.aaaaaaaaaa /tmp/oplang.bbbbbbbbbb && touch -d '2 days ago' /tmp/oplang.aaaaaaaaaa")
    said, code = deploy(settings=f"# mine\nAPP_MOTTO='{MOTTO}'\nAPP_LINK_KEY={KEY}\nPORT=1\nLD_PRELOAD=/x.so\n")
    check("what a broken line left behind goes, and what someone is just sending stays", there("ls -d /tmp/oplang.*; rmdir /tmp/oplang.bbbbbbbbbb") == "/tmp/oplang.bbbbbbbbbb")
    check("runs, and says what is left to do", code == 1 and "Could not resolve host" in said and f"an A record for {SHOP}" in said and SERVER in said, said)
    check("some things are not for the file", "PORT in .env.shop.internal is left out" in said and "line 5: this is left out" in said, said)
    # This time from a computer with the wrong date: what it sends looks older than a day at once.
    trust(); os.remove(f"{W}/site/.env.{SHOP}"); said, code = deploy(OLD_CLOCK="1")
    check("online, but not known everywhere yet", code == 0 and "is online. This computer does not know the address yet" in said and "Installing" not in said, said)
    check("also from a computer whose clock is behind", "No such file" not in said and there("ls -d /tmp/oplang.* 2>/dev/null | wc -l") == "0", said)
    names(f"{SHOP} www.{SHOP}")
    check("every character arrives, and stays without a file", motto() == MOTTO, motto())
    said, code = deploy(settings="APP_MOTTO=One\n")
    check("the next time it is an update", code == 0 and f"https://{SHOP} is online.\n" in said, said)
    check("what is not in the file stays", there(f"cat /opt/oplang/{SHOP}/current/settings") == f'APP_LINK_KEY="{KEY}"\nAPP_MOTTO="One"' and motto() == "One")

    # ---- what visitors get ----
    status, page, r = ask("/")
    check("a page, made smaller", status == 200 and r.getheader("content-encoding") == "gzip" and page[:2] == b"\x1f\x8b", r.getheaders())
    check("always with HTTPS", r.getheader("strict-transport-security") == "max-age=2592000", r.getheaders())
    c = http.client.HTTPConnection(SHOP, timeout=9); c.request("GET", "/a?b=1"); r = c.getresponse()
    check("also for who types http", (r.status, r.getheader("location")) == (308, f"https://{SHOP}/a?b=1"), (r.status, r.getheaders()))
    status, _, r = ask("/a?b=1", site=f"www.{SHOP}")
    check("and for who types www", (status, r.getheader("location")) == (301, f"https://{SHOP}/a?b=1"), (status, r.getheaders()))
    cookie = ann()
    check("people can sign up and save something", ask("/notes", "POST", {"body": "x"}, cookie)[:2] == (200, b"1") and ask("/notes", cookie=cookie)[1] == b"1")
    check("Caddy says who the visitors are", "OP_PROXIES" not in there(f"journalctl -u 'oplang-{SHOP}@*' -o cat"))

    # ---- how safe it is ----
    name, unit = "op_shop_internal", f"oplang-{SHOP}@{current()}"
    check("nobody else can read the settings", there(f"runuser -u {name} -- cat /opt/oplang/{SHOP}/current/settings /opt/oplang/{SHOP}/current/own").count("Permission denied") == 2)
    check("only the site itself can run its program, and it cannot change it", there(f"stat -L -c '%a %U %G' /opt/oplang/{SHOP}/current/app") == f"750 root {name}")
    check("nor can they be found elsewhere", there(f"grep -rl {KEY} /etc /var/log /run /tmp; journalctl -o cat | grep -c {KEY}; systemctl show 'oplang-{SHOP}@*' | grep -c {KEY}") == "0\n0")
    check("nothing is left of what was sent", there("ls -d /tmp/oplang.*").endswith("No such file or directory"))
    knock = lambda who: there(f"runuser -u {who} -- curl -s -m 5 --unix-socket /run/oplang/{name}.{current()} http://x/motto; echo ' '$?; runuser -u {who} -- rm -f /run/oplang/{name}.{current()} 2>&1 | grep -c denied")
    check("only Caddy gets to the program, and nobody can take its place", knock("caddy") == '{"motto":"One"} 0\n1' and knock(name) == knock("nobody") == "7\n1", (knock("caddy"), knock(name), knock("nobody")))
    ports = {int(l.split()[1].split(":")[1], 16) for l in there("cat /proc/net/tcp /proc/net/tcp6").splitlines() if l.split()[3] == "0A"} - {53}  # Ubuntu has a name server, just for itself.
    check("nothing else can be reached", ports == {22, 80, 443, 5432} and not answers(5432), ports)
    pid = there(f"systemctl show -p MainPID --value {unit}")
    check("it is a user of its own, without rights", there(f"stat -c %U /proc/{pid}; grep -E 'CapEff|NoNewPrivs|Seccomp:' /proc/{pid}/status | cut -f2 | tr '\\n' ' '") == f"{name}\n0000000000000000 1 2")
    score = there(f"systemd-analyze security {unit} --no-pager | tail -1")
    check("systemd finds little to complain about", float((re.search(r"([\d.]+) OK", score) or [0, "10"])[1]) < 2.5, score)
    check("nor does any program get at the settings of Caddy, or keep others from updating", closed(name))
    most = sorted((100, int(open("/proc/meminfo").read().split()[1]) // 20480, 1000))[1]
    check("Postgres takes as many connections as fit, and not all of them from one site", connections() == f"{most}|{most * 3 // 4}", connections())
    check("nobody else gets into its database", there("cd /; runuser -u postgres -- psql -tAc \"select has_database_privilege('public', 'op_shop_internal', 'connect')\"") == "f")

    # ---- a second site, with a database that was there already, by someone who is not root ----
    names(OTHER)
    there("cd /; runuser -u postgres -- psql -qc \"create role mine login password 'a b'\" -c 'create database mine owner mine'")
    there("useradd -m -s /bin/bash -G sudo ann && echo ann:hunter2 | chpasswd && cp -r /root/.ssh /home/ann/ && chown -R ann /home/ann/.ssh")
    said, code = deploy(OTHER, f"APP_MOTTO=Other\nAPP_LINK_KEY={KEY}\nDATABASE_URL=postgres://mine:a%20b@127.0.0.1/mine\n", "ann")
    check("sudo wants a password that nobody can type", code == 1 and "sudo wants your password" in said and "Checking" not in said, said)
    # In a terminal, on a computer that was never there and has no key for it.
    put("/root/.ssh/config", f"Match user ann\n  PubkeyAuthentication no\n  StrictHostKeyChecking ask\n  UserKnownHostsFile {W}/known\nMatch all\n" + open("/root/.ssh/config").read(), 0o600)
    pid, tty = pty.fork()
    if pid == 0: os.chdir(W); os.execvpe(COMMAND[0], [*COMMAND, f"ann@{SERVER}", OTHER, "site"], ENV)
    said, last, asked = "", "", []
    while select.select([tty], [], [], 60)[0]:
        try: part = os.read(tty, 9999).decode(errors="replace")
        except OSError: break
        said += part; last += part
        for question, answer in ((r"\(yes/no.*\? $", "yes"), ("password.*: $", "hunter2")):
            if re.search(question, last, re.I): os.write(tty, f"{answer}\n".encode()); last = ""; asked.append(answer)
    os.close(tty); code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
    check("in a terminal someone can, once to get in and once for sudo", code == 0 and asked == ["yes", "hunter2", "hunter2"] and f"https://{OTHER} is online." in said, said)
    check("two sites side by side", (motto(), motto(OTHER)) == ("One", "Other"))
    users = there("getent passwd | grep -o '^op_[^:]*'").split()
    check("each with a user of its own", len(users) == 2 and max(map(len, users)) <= 32 and there(f"id -nu $(stat -c %u /proc/$(systemctl show -p MainPID --value oplang-{OTHER}@a))") in users, users)
    check("and its own database", there("cd /; runuser -u postgres -- psql -tAc \"select string_agg(datname, ' ' order by datname) from pg_database where datname ~ '^(op_|mine)'\"; runuser -u postgres -- psql -d mine -tAc 'select count(*) from note'") == "mine op_shop_internal\n0")

    # ---- looking after it, as README.md says ----
    check("the log", f"Listening on /run/oplang/{name}." in readme("Read the log"))
    said = readme("Make a backup") + there(f"cd /; runuser -u {name} -- psql -qc 'delete from note' -c 'alter table note drop body'")
    broken = ask("/notes", "POST", {"body": "y"}, cookie)[0]; said += readme("Put it back")
    check("a backup brings everything back", broken == 500 and said == "" and until(lambda: motto() == "One") and ask("/notes", "POST", {"body": "y"}, cookie)[:2] == (200, b"2"), (broken, said, ask("/notes", cookie=cookie)))

    # A backup from before an update, when the program had another rule for a column.
    there("sed -i -E 's/op_ck_[0-9a-f]{16}_note_body/op_ck_0123456789abcdef_note_body/' /root/backup.sql"); said = readme("Put it back")
    stuck = until(lambda: "is missing" in there(f"journalctl -u 'oplang-{SHOP}@*' -o cat -n 9"), 20); again = deploy(); saved = ask("/notes", "POST", {"body": "y"}, cookie)[:2]
    rules = there(f"cd /; runuser -u {name} -- psql -tAc \"select count(*), count(*) filter (where conname ~ '_0123456789abcdef_') from pg_constraint where conname ~ '^op_ck_.*_note_body'\"")
    check("an older backup needs `deploy` again, as README.md says", "failed" in said and stuck and again[1] == 0 and rules == "1|0" and motto() == "One" and saved == (200, b"2")
          and "the program does not start: run `deploy` again" in next(l for l in open("README.md", encoding="utf-8") if l.startswith("| Put it back")), (said, stuck, again, rules, saved))

    # ---- the server starts again ----
    born = there("cut -d' ' -f22 /proc/1/stat"); there("systemctl reboot", away=True); LINE.clear()
    until(lambda: (now := there("cut -d' ' -f22 /proc/1/stat", away=True)).isdigit() and now != born, 30)
    check("a restart of the server brings everything back", until(lambda: (motto(), motto(OTHER)) == ("One", "Other"), 40) and ask("/notes", cookie=cookie)[1] == b"2", (motto(), motto(OTHER)))
    check("only one of each", sorted(re.findall(r"oplang-\S+@[ab]\.(\w+)", there("systemctl list-units --no-legend 'oplang-*@*'"))) == ["service"] * 2 + ["socket"] * 2, there("systemctl list-units --no-legend 'oplang-*'"))
    said = readme("Take the site off")
    check("one site can go, and the other stays", "SSL" in motto() and motto(OTHER) == "Other", (said, motto(), motto(OTHER)))
    said, code = deploy()
    check("and comes back with all it had", code == 0 and motto() == "One" and ask("/notes", cookie=cookie)[1] == b"2", said)
    there("echo nonsense >/etc/caddy/oplang/other"); said, code = deploy(f"www.{SHOP}", f"APP_MOTTO=Three\nAPP_LINK_KEY={KEY}\n")
    there("rm /etc/caddy/oplang/other; systemctl reload caddy")
    check("www. still leads to the site when Caddy refuses", code == 1 and "does not take the new site" in said and ask("/a", site=f"www.{SHOP}")[0] == 301, said)
    said, code = deploy(f"www.{SHOP}")
    check("www. can become a site of its own", code == 0 and (motto(), motto(f"www.{SHOP}")) == ("One", "Three"), said)

def used():
    # ---- what is there already stays ----
    # A firewall that speaks Dutch to who does, as with the language packs of Ubuntu.
    there("ufw allow 22/tcp; ufw --force enable; mkdir -p /usr/share/locale/nl/LC_MESSAGES; ln -s /usr/share/ufw/messages/nl.mo /usr/share/locale/nl/LC_MESSAGES/ufw.mo")
    mine = '# mine\nnear.internal, http://near {\n\trespond "near"\n}\n'; there("cat >/etc/caddy/Caddyfile; systemctl reload caddy", input=mine)
    said, code = deploy(settings=f"APP_MOTTO=One\nAPP_LINK_KEY={KEY}\n")
    check("not while every program can change what Caddy does", code == 1 and "every program on this server" in said and "Checking" not in said, said)
    there("cat >/etc/caddy/Caddyfile; systemctl restart caddy", input=(re.search(r"^\{\n.*\n\}\n", said, re.M) or [""])[0] + mine)
    # Whom the server asks for addresses, and who does not hear the first question.
    there("cat >/root/names; systemd-run -q --unit names perl /root/names; echo 'nameserver 127.0.0.1' >/etc/resolv.conf", input="""
use IO::Socket::INET; my $s = IO::Socket::INET->new(Proto => "udp", LocalAddr => "127.0.0.1", LocalPort => 53) or die; my $heard = 0;
while (my $from = $s->recv(my $q, 999)) {
  next if !$heard++; my $a = unpack("n", substr $q, -4) == 1;
  $s->send(pack("a2 n5", $q, 0x8580, 1, $a, 0, 0) . substr($q, 12) . ($a ? pack("n3 N n C4", 0xc00c, 1, 1, 0, 4, 127, 0, 0, 1) : ""), 0, $from);
}
""")
    names(f"{SHOP} www.{SHOP}"); until(lambda: trust() or "BEGIN" in open(f"{W}/root.crt").read()); outside = answers(443)
    said, code = deploy()
    check("a server with Postgres, Caddy and a firewall", code == 0 and closed("op_shop_internal") and connections() == "100|75" and motto() == "One" and "Installing" not in said and "Status: active" in there("ufw status"), said)
    c = http.client.HTTPConnection(SERVER, timeout=9); c.request("GET", "/", headers={"Host": "near"})
    check("which only opens now", not outside and answers(443) and not answers(5432))
    check("and a site of someone else", c.getresponse().read() == b"near" and mine in there("cat /etc/caddy/Caddyfile"))

    # ---- an update while people use the site ----
    busy, results, saved, cookie = [True], [], [], ann()
    def visitor(does):
        keep = line() if does == "keep" else None
        while busy:
            try:
                r = ask("/notes", "POST", {"body": "y"}, cookie) if does == "save" else ask("/", keep=keep)
                results.append(r[0]); does == "save" and r[0] == 200 and saved.append(1)
            except (OSError, http.client.HTTPException) as e: results.append(does + repr(e)); keep and keep.close()
            time.sleep(0.01)
    crowd = [threading.Thread(target=visitor, args=(d,)) for d in ("new", "new", "new", "keep", "keep", "save", "save")]
    for t in crowd: t.start()
    time.sleep(0.5); before, (said, code) = current(), deploy(settings="APP_MOTTO=Two\n"); time.sleep(2); busy.clear()
    for t in crowd: t.join()
    check("an update takes nothing away from anyone", code == 0 and len(results) > 200 and set(results) == {200}, (len(results), {r: results.count(r) for r in set(results)}, said))
    check("and loses nothing", ask("/notes", cookie=cookie)[1] == str(len(saved)).encode() and len(saved) > 20, len(saved))
    check("the new version took over", motto() == "Two" and current() != before and until(lambda: there(f"systemctl is-active oplang-{SHOP}@{before}") == "inactive"))

    # ---- versions that do not work, while a call to another service takes its time ----
    began, now, spare = time.time(), current(), before
    near = ThreadPoolExecutor().submit(lambda: (ask("/near")[:2], time.time() - began))
    def broken(app):
        """The server's half, with a program that is not one of ours."""
        d = there("mktemp -d /tmp/oplang.XXXXXXXXXX")
        subprocess.run(["scp", "-q", "deploy/server.sh", "deploy/caddy.sources", f"root@{SERVER}:{d}"], check=True)
        there(f"cat >{d}/app", input=app); there(f"touch {d}/settings {d}/stores")
        said = there(f"bash {d}/server.sh put {SHOP} 1 2>&1; echo code $?")
        return said, current() == now and motto() == "Two" and "The old version goes on." in said and said.endswith("code 1") and there(f"systemctl is-active oplang-{SHOP}@{spare}") != "active"
    said, kept = broken("#!/bin/sh\n[ $1 != migrate ] || { echo no such luck >&2; exit 1; }\n")
    check("the database refuses", kept and "no such luck" in said and "could not be updated" in said, said)
    said, kept = broken("#!/bin/sh\n[ $1 != serve ] || { echo out of order >&2; exit 1; }\n")
    check("it stops right away", kept and "out of order" in said and "does not start" in said, said)
    page = lambda does: broken("""#!/usr/bin/perl
use Socket; exit if $ARGV[0] ne "serve"; $| = 1; print "falling over\\n"; open my $s, "+<&=0" or die;
socket my $n, PF_UNIX, SOCK_DGRAM, 0; send $n, "READY=1", 0, sockaddr_un($ENV{NOTIFY_SOCKET}) or die;
while (accept my $c, $s) { while (<$c>) { last if /^\\r?$/ } DOES; close $c }
""".replace("DOES", does))
    said, kept = page('print $c "HTTP/1.1 500 x\\r\\nContent-Length: 0\\r\\nConnection: close\\r\\n\\r\\n"')
    check("its front page is broken", kept and "falling over" in said and "its front page fails with 500" in said, said)
    said, kept = page("exit"); check("its front page ends the program", kept and "falling over" in said and "its front page does not answer" in said, said)
    # Caddy only looks at the settings again when a site has changed, such as here, where www. leads elsewhere.
    there("printf 'nonsense {\\n' >/etc/caddy/oplang/other; sed 's/ www/\\n127.0.0.9 www/' /etc/hosts >/root/hosts; cat /root/hosts >/etc/hosts"); said, code = deploy(settings="APP_MOTTO=Three\n")
    check("Caddy refuses", code == 1 and "unrecognized directive" in said and "Caddy does not take the new site. The old version goes on." in said and motto() == "Two" and current() == now, said)
    there("mv /etc/caddy/oplang/other /root/")
    answer, took = near.result()
    check("a call finds its way, also when a question gets lost", answer == (200, b'"near"') and took > 4, (answer, took))

    # ---- crashes and lost connections ----
    there(f"systemctl kill -s KILL oplang-{SHOP}@{now}")
    check("after a crash visitors only wait", (motto(), there(f"systemctl show -p NRestarts --value oplang-{SHOP}@{now}")) == ("Two", "1"))
    sql = lambda q: there(f"cd /; runuser -u postgres -- psql -d op_shop_internal -tAc \"{q}\"")
    had = ask("/notes", cookie=cookie)[1]; other = ThreadPoolExecutor().submit(sql, "begin; lock table note; select pg_sleep(3)")
    until(lambda: sql("select count(*) from pg_locks where mode = 'AccessExclusiveLock' and granted") == "1")
    saving = ThreadPoolExecutor().submit(ask, "/notes", "POST", {"body": "z"}, cookie); until(lambda: sql("select count(*) from pg_locks where not granted") == "1")
    there(f"systemctl kill -s KILL oplang-{SHOP}@{now}"); other.result()
    check("what a crash interrupts is not done a second time", (saving.result()[0], ask("/notes", cookie=cookie)[1]) == (502, had), (saving.result(), had))
    there("systemctl kill -s KILL caddy")
    check("Caddy comes back too", until(lambda: motto() == "Two") and there("systemctl reload caddy && systemctl show -p NRestarts --value caddy") == "1", there("systemctl status caddy | head -n 5"))

    # ---- an update that needs other rules in the database, and does not work at first ----
    # Version 2 takes longer notes, and has a column that every row must have.
    put(f"{W}/site2/site.opl", open("tests/server/site.opl", encoding="utf-8").read().replace("cascade body: Text max 200 }", 'cascade body: Text max 300 kind: Text max 9 = "plain" }').replace("form { body: Text max 200 }", "form { body: Text max 300 }"))
    os.makedirs(f"{BUILT}/site2", exist_ok=True); os.symlink(f"{BUILT}/site2", f"{W}/site2/.oplang")
    # Built the quick way: it only has to run here.
    r = subprocess.run(["flock", f"{BUILT}/lock", "oplang", "build", f"{W}/site2", "-o", f"{W}/v2"], capture_output=True, text=True, env={**os.environ, "CARGO_PROFILE_RELEASE_LTO": "off", "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"})
    check("version 2 builds", r.returncode == 0, r.stdout + r.stderr)
    subprocess.run(["scp", "-q", f"{W}/v2", f"root@{SERVER}:/opt/v2"], check=True)
    def update(first=""):
        """The server's half with version 2, or with something that does `first` and then is version 2."""
        d = there("mktemp -d /tmp/oplang.XXXXXXXXXX")
        subprocess.run(["scp", "-q", "deploy/server.sh", "deploy/caddy.sources", f"root@{SERVER}:{d}"], check=True)
        there(f"cat >{d}/app; touch {d}/settings {d}/stores", input=f"#!/bin/sh\n{first}\nexec /opt/v2 \"$@\"\n")
        return there(f"bash {d}/server.sh put {SHOP} 2 2>&1; echo code $?")
    rules = lambda: sql("select string_agg(conname, ' ' order by conname) from pg_constraint where conname ~ '^op_ck_.*_note_'")
    long = lambda: ask("/notes", "POST", {"body": "y" * 250}, cookie)[0]
    # While someone keeps the table busy, the old version's `migrate` cannot take the new rules out again. Here the version that fails does that itself.
    busy = "select count(*) from pg_locks where relation = 'note'::regclass and mode = 'AccessShareLock'"
    reads = 'psql "$DATABASE_URL" -qc "begin; select from note; select pg_sleep(40)" >/dev/null 2>&1 & until [ "$(psql "$DATABASE_URL" -qtAXc "' + busy + '")" != 0 ]; do sleep 0.1; done'
    def free(): sql("select pg_terminate_backend(pid) from pg_stat_activity where query like '%pg_sleep(40)%' and pid <> pg_backend_pid()"); return until(lambda: sql(busy) == "0")
    old, said = rules(), update('[ "$1" != serve ] || { ' + reads + '; echo out of order >&2; exit 1; }'); freed = free()
    check("when the database cannot be put back for the old version, it says so", "kept a table busy" in said and "could not be put back for it" in said and "goes on" not in said and said.endswith("code 1") and current() == now and motto() == "Two" and freed, said)
    said = update('[ "$1" != serve ] || { echo out of order >&2; exit 1; }')
    check("a version that changed the database and then does not start", "out of order" in said and "does not start. The old version goes on." in said and said.endswith("code 1") and current() == now, said)
    there(f"systemctl restart oplang-{SHOP}@{now}")
    check("leaves the database as the old one needs it, which can start again and save", rules() == old and len(old.split()) == 1 and until(lambda: motto() == "Two") and (ask("/notes", "POST", {"body": "y"}, cookie)[0], long()) == (200, 400)
          and there(f"systemctl is-active oplang-{SHOP}@{now}") == "active", (old, rules(), there(f"journalctl -u 'oplang-{SHOP}@*' -o cat -n 5")))
    # The same at the end: version 2 gets the visitors, but what only version 1 needed cannot go yet.
    said, left = update('[ "$1" != serve ] || { ' + reads + '; }'), rules(); freed = free()
    check("when the old rules cannot go yet, it says so, and the new version is online", "kept a table busy" in said and "the new version is online, but the database still has rules that only the old one needed" in said and said.endswith("code 1")
          and current() != now and motto() == "Two" and old in left and len(left.split()) == 3 and freed, (said, left))
    now = current(); said = update()
    check("when it works, the rules of the old version go", said.endswith("code 0") and current() != now and motto() == "Two" and len(rules().split()) == 2 and old not in rules() and long() == 200, (said, old, rules()))
    # Version 1 comes back below, and has no room for a note like that.
    sql("delete from note where length(body) > 200"); now = current()
    hold = subprocess.Popen(["ssh", f"root@{SERVER}", "flock /run/oplang-deploy.lock sleep 4"])
    until(lambda: there("flock -n /run/oplang-deploy.lock true || echo held") == "held")
    p = subprocess.Popen([*COMMAND, f"root@{SERVER}", SHOP, "site"], cwd=W, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, stdin=subprocess.DEVNULL, env=ENV)
    while "Waiting for that" not in (told := p.stdout.readline()) and told: pass
    check("one at a time", "Waiting for that" in told)
    for f in glob.glob("/proc/[0-9]*/comm"):
        if open(f).read() == "ssh\n" and int(f.split("/")[2]) != hold.pid: os.kill(int(f.split("/")[2]), signal.SIGKILL)
    p.kill(); p.wait()
    check("when the line breaks, it goes on to its end", until(lambda: motto() == "Three" and current() != now, 20), (motto(), current()))

    # ---- Postgres as it comes when the language of the server is set wrong: with no place for databases ----
    there("pg_dropcluster --stop $(pg_lsclusters -h | awk '{ print $1, $2 }')"); said, code = deploy()
    check("Postgres gets a place for databases", code == 0 and "Installing postgresql on" in said and ask("/notes", cookie=ann())[1] == b"0", said)

{"new": new, "used": used}[sys.argv[1]]()
finish(f"checks of a {sys.argv[1]} server")
