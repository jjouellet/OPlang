"""Attacks the running example apps. Usage: live.py notes_port features_port tracker_port blog_port"""
import base64, concurrent.futures, glob, hashlib, hmac, html, http.client, itertools, json, os, random, re, socket, sys, time, urllib.parse as U
from xml.etree import ElementTree
from client import ask, check, finish, psql, token
from client import Holding, Line, until

NOTES, FEATURES, TRACKER, BLOG = map(int, sys.argv[1:5])
def notes(*a, **k): return ask(NOTES, *a, **k)
def feat(*a, **k): return ask(FEATURES, *a, **k)
hearing = None
def sql(q, port=NOTES):
    """What the database says to this. After a change by hand, this tells the server, as another server would, and waits until it has heard. Otherwise it could go on showing what it has kept."""
    global hearing
    said = psql(f"t{port}", q)
    if port == FEATURES and not q.lstrip().lower().startswith("select"):
        if hearing is None: hearing = Line(FEATURES, "/wall"); hearing.until(b"data: "); hearing.got = b""
        psql(f"t{port}", "select pg_notify('op_live', E'by hand\\n*')")
        if not hearing.news(): raise RuntimeError(f"The server did not hear of this: {q}")
    return said
def takes(q, port):
    """Whether the database takes a change of a row that is there. When it does not, that has to be because of a rule that the program made."""
    try: changed = sql(q + " returning id", port)
    except RuntimeError as e:
        # A rule that looks for something in a list cannot do that in a list of lists, and Postgres stops there.
        if "violates check constraint \"op_ck_" in str(e) or "searching for elements in multidimensional arrays" in str(e): return False
        raise
    if not changed: raise RuntimeError(f"There is no such row: {q}")
    return True

def join(name, email):
    s, t, r = notes("POST", "/register", {"name": name, "email": email, "password": "correct horse"})
    assert s == 303, (s, t)
    return token(r), r

# ---- accounts ----
xss = "<script>alert(1)</script>\"'"
ann, r = join("Ann " + xss, "Ann@Example.com")
flags = r.getheader("set-cookie")
check("cookie flags", all(f in flags for f in ["__Host-", "Secure", "HttpOnly", "SameSite=Lax", "Path=/"]), flags)
bob, _ = join("Bob", "bob@example.com")
# In one browser, someone else signs in: nobody could sign the first one out any more.
first = notes("POST", "/login", {"email": "ann@example.com", "password": "correct horse"})[2]; first = token(first)
both = [notes("GET", "/", cookie=first)[0], notes("POST", "/login", {"email": "bob@example.com", "password": "wrong horse"}, first)[0], notes("GET", "/", cookie=first)[0]]
second = token(notes("POST", "/login", {"email": "bob@example.com", "password": "correct horse"}, first)[2])
both += [notes("GET", "/", cookie=first)[0], notes("GET", "/", cookie=second)[0], notes("GET", "/", cookie=ann)[0]]
check("signing in ends the session that this browser had, and no other one", both == [200, 400, 200, 303, 200, 200], both)
s, t, _ = notes("POST", "/register", {"name": "x", "email": "ann@example.com", "password": "correct horse"})
check("duplicate email refused, ignoring case", s == 400, (s, t))
s, t, _ = notes("POST", "/register", {"name": "x", "email": "c@example.com", "password": "short"})
check("short password refused", s == 400 and "at least 10" in t, (s, t))
check("bad email refused", notes("POST", "/register", {"name": "x", "email": "nope", "password": "correct horse"})[0] == 400)
capitals = {"name": "x", "email": " ANN@Example.COM ", "password": "correct horse"}
check("an address in capitals is the same account", (notes("POST", "/register", capitals)[0], notes("POST", "/login", capitals)[0]) == (400, 303))
check("password stored as argon2", sql("select count(*) from \"user\" where password like '$argon2id$%'") == "2")
check("raw session token not stored", sql(f"select count(*) from op_session where token = '{ann}'::bytea") == "0")
s, _, r = notes("GET", "/")
check("signed out goes to login", s == 303 and r.getheader("location") == "/login", s)
check("made-up session refused", notes("GET", "/", cookie="a" * 64)[0] == 303)
check("odd session refused", notes("GET", "/", cookie="' OR 1=1 --")[0] == 303)
check("admin page refused", notes("GET", "/admin", cookie=ann)[0] == 403)

def cookies(*lines):
    with socket.create_connection(("127.0.0.1", NOTES), 5) as c:
        c.sendall(b"GET /api/notes HTTP/1.1\r\nHost: x\r\nConnection: close\r\n" + b"".join(b"Cookie: " + l + b"\r\n" for l in lines) + b"\r\n")
        return c.recv(12)[9:]
mine = b"__Host-session=" + ann.encode()
seen = [cookies(mine), cookies(b"a=1", mine), cookies("a=caf\u00e9; ".encode() + mine), cookies("a=caf\u00e9".encode("latin-1"), b"b=2; " + mine + b" "), cookies(b"a=1"), cookies(b"x" + mine), cookies("__Host-session=\u00e9".encode() * 64)]
check("cookies of others do not hide ours", seen == [b"200"] * 4 + [b"401"] * 3, seen)

# ---- XSS ----
def new(cookie, title, body="text"):
    s, t, r = notes("POST", "/notes", {"title": title, "body": body, "color": "Yellow"}, cookie)
    assert s == 303, (s, t)
    return r.getheader("location")
own = new(ann, "Mine " + xss, xss)
for path in ["/", own, "/?" + U.urlencode({"q": "\"><script>alert(1)</script>"})]:
    s, t, r = notes("GET", path, cookie=ann)
    check(f"no script on {path[:12]}", s == 200 and "<script" not in t, t)
check("content shown escaped", "&lt;script&gt;" in notes("GET", own, cookie=ann)[1])
csp = r.getheader("content-security-policy") or ""
check("security headers", "default-src 'none'" in csp and "frame-ancestors 'none'" in csp and r.getheader("x-content-type-options") == "nosniff")
check("private pages not cached", "no-store" in (r.getheader("cache-control") or ""))
hsts = lambda host: notes("GET", "/login", headers={"Host": host})[2].getheader("strict-transport-security")
check("browsers stay on HTTPS, except on localhost", hsts("notes.example") == "max-age=2592000" and hsts(f"localhost:{NOTES}") is None, hsts("notes.example"))
seen = {h: hsts(h) is None for h in ["localhost", "LocalHost:80", "app.localhost", "127.0.0.1:8080", "[::1]", "[::1]:8080", "localhost.example.org", "localhost.example.org:443", "notlocalhost", "localhost:x", "127.0.0.10"]}
check("only the whole name counts as localhost", list(seen.values()) == [True] * 6 + [False] * 5, seen)
early = {"Host": "notes.example", "Content-Type": "application/x-www-form-urlencoded"}
seen = [r.getheader("strict-transport-security") for r in (notes("GET", "/_op/style.css", headers=early)[2], notes("POST", "/login", {}, headers={**early, "Sec-Fetch-Site": "cross-site"})[2], notes("POST", "/login", raw="x" * (2 << 20), headers=early)[2])]
check("a file and an early refusal say it too", seen == ["max-age=2592000"] * 3, seen)

# ---- SQL injection ----
for q in ["' OR 1=1 --", "'; DROP TABLE note; --", "%", "_", "\\", "$1"]:
    s, t, _ = notes("GET", "/?" + U.urlencode({"q": q}), cookie=bob)
    check(f"search {q!r} finds nothing", s == 200 and "Mine" not in t and "Nothing here" in t, (s, t))
s, t, _ = notes("GET", "/?q=MINE", cookie=ann)
check("search works", "Mine" in t)

# ---- other people's data ----
check("cannot read another's note", notes("GET", own, cookie=bob)[0] == 404)
check("cannot delete another's note", notes("POST", own + "/delete", {}, bob)[0] == 404)
check("cannot share another's note", notes("POST", own + "/share", {"email": "bob@example.com"}, bob)[0] == 404)
check("note still there", notes("GET", own, cookie=ann)[0] == 200)
check("api lists only own", json.loads(notes("GET", "/api/notes", cookie=bob)[1]) == [])
check("share", notes("POST", own + "/share", {"email": "BOB@example.com"}, ann)[0] == 303)
s, t, _ = notes("GET", own, cookie=bob)
check("shared note readable", s == 200)
check("shared note has no delete button", "/delete" not in t)
check("shared note still not deletable", notes("POST", own + "/delete", {}, bob)[0] == 404)
check("shared list", "Shared with you" in notes("GET", "/", cookie=bob)[1])

# ---- cross-site requests ----
n = sql("select count(*) from note")
f = {"title": "forged", "body": "x", "color": "Plain"}
for h in [{"Sec-Fetch-Site": "cross-site"}, {"Sec-Fetch-Site": "same-site"}, {"Origin": "https://evil.example"}, {"Origin": "null"}]:
    check(f"cross-site refused {h}", notes("POST", "/notes", f, ann, h)[0] == 403)
check("nothing forged", sql("select count(*) from note") == n)
check("same-origin allowed", notes("POST", "/notes", f, ann, {"Origin": f"https://127.0.0.1:{NOTES}"})[0] == 303)
# The servers here are told that people reach them over HTTPS (OP_URL). A page that came without it has our name, but is not ours.
check("our name without HTTPS is another site", [notes("POST", "/notes", f, ann, {"Origin": o})[0] for o in (f"http://127.0.0.1:{NOTES}", f"127.0.0.1:{NOTES}")] == [403, 403])
check("GET cannot delete", notes("GET", own + "/delete", cookie=ann)[0] == 404)

# ---- bad input ----
for name, form in {
    "title too long": {**f, "title": "x" * 201}, "title empty": {**f, "title": ""}, "missing title": {"body": "x", "color": "Plain"},
    "unknown choice": {**f, "color": "Red"}, "NUL byte": {**f, "title": "a\0b"}}.items():
    check(name + " refused", notes("POST", "/notes", form, ann)[0] == 400)
# An address is one that mail can go to: letters that every mail server takes, and an apostrophe is one of them.
signs_up = lambda email: notes("POST", "/register", {"name": "x", "email": email, "password": "correct horse"})[0]
check("an address with an apostrophe", signs_up("O'Brien@example.com") == 303)
check("not one with letters that cannot be seen, or that look like others", [signs_up(e) for e in ("j\u00f6rg@example.com", "admin\u200d@example.com", "\u0430dmin@example.com", "a@exam\u200dple.com")] == [400] * 4)
hdr = {"Content-Type": "application/x-www-form-urlencoded"}
check("invalid UTF-8 refused", notes("POST", "/notes", raw="title=%ff%fe&body=x&color=Plain", cookie=ann, headers=hdr)[0] == 400)
check("huge body refused", notes("POST", "/notes", raw="title=" + "x" * (2 << 20), cookie=ann, headers=hdr)[0] == 413)
for p in ["/notes/abc", "/notes/-1", "/notes/99999999999999999999", "/notes/1%00", "/notes/", "/..%2f..%2fetc/passwd", "/_op/x", "/%ff"]:
    check(f"{p} is a clean 404", notes("GET", p, cookie=ann)[0] == 404)
check("form type required", notes("POST", "/notes", raw="title=a&body=b&color=Plain", cookie=ann, headers={"Content-Type": "text/plain"})[0] == 400)
s, t, _ = notes("POST", "/api/notes", js={"title": "</script><b>", "body": "é\n\"q\""}, cookie=ann)
check("json api", s == 200 and json.loads(t)["title"] == "</script><b>" and "<" not in t, (s, t))
for js in [[], {"title": ["a"], "body": "b"}, {"title": None, "body": "b"}]:
    check(f"bad json {js} refused", notes("POST", "/api/notes", js=js, cookie=ann)[0] == 400)
check("css served", "font:" in notes("GET", "/_op/style.css")[1])
check("HEAD has no body", notes("HEAD", "/login")[1] == "")

def wire(data):
    with socket.create_connection(("127.0.0.1", NOTES), 5) as c:
        c.sendall(data); c.shutdown(socket.SHUT_WR)
        out = b""
        while (b := c.recv(65536)): out += b
        return out
def answers(data):
    """The status of each answer to what comes in one go, and whether the server hangs up after that."""
    with socket.create_connection(("127.0.0.1", NOTES), 5) as c:
        c.sendall(data); c.settimeout(2); out, ended = b"", False
        try:
            while b := c.recv(65536): out += b
            ended = True
        except TimeoutError: pass
        except ConnectionResetError: ended = True
    return re.findall(rb"HTTP/1\.1 (\d+)", out), ended
# With one of the two lengths, there is a second request in the first one. A proxy in front can go by the other one than we do.
hidden = b"0\r\n\r\nGET /hidden HTTP/1.1\r\nHost: x\r\n\r\n"
length, short, chunked = b"Content-Length: %d\r\n" % len(hidden), b"Content-Length: 5\r\n", b"Transfer-Encoding: chunked\r\n"
seen = {how: answers(b"POST /login HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\n" + how + b"\r\n" + hidden) for how in (length + chunked, chunked + length, short + length, chunked)}
check("mixed body lengths do not smuggle", list(seen.values()) == [([b"400"], True)] * 3 + [([b"400", b"404"], False)], seen)
check("garbage refused", b" 200 " not in wire(b"\x16\x03\x01 nonsense\r\n\r\n"))

# ---- guessing passwords ----
def login(email, pw): return notes("POST", "/login", {"email": email, "password": pw})[:2]
# What all threads of the server computed, in seconds. Other work on this machine changes the time on a clock.
# This is the number that Linux gives to that clock of a process. The times in /proc only go in steps of 10 ms, and a password takes one or two of those.
def spent(): return time.clock_gettime(~int(open(f"/tmp/t{NOTES}.pid").read()) << 3 | 2)
def work(email): a = spent(); login(email, "wrong"); return spent() - a
known, missing = map(sum, zip(*[(work("bob@example.com"), work("nobody@example.com")) for _ in range(5)]))
check("login time does not reveal accounts", missing > .01 and 0.7 < known / missing < 1.4, (known, missing))
for _ in range(5): login("bob@example.com", "wrong")
s, t = login("bob@example.com", "correct horse")
check("guessing is limited", s == 429 and "Too many" in t, (s, t))
check("and says for how long", notes("POST", "/login", {"email": "bob@example.com", "password": "x"})[2].getheader("retry-after") == "300")
with concurrent.futures.ThreadPoolExecutor(60) as ex:
    tries = [ex.submit(login, "ann@example.com", f"guess{i}") for i in range(120)]
    open_tx = 0
    while not all(t.done() for t in tries):
        open_tx = max(open_tx, int(sql("select count(*) from pg_stat_activity where state = 'idle in transaction' and datname = current_database()")))
guessed = sum("wrong" in t.result()[1] for t in tries)
check("parallel guessing is limited too", guessed == 10, guessed)
check("guessing holds no transactions", open_tx == 0, open_tx)
def memory():
    pid = next(p for p in glob.glob("/proc/[0-9]*") if open(p + "/cmdline").read().startswith(f"/tmp/t{NOTES}\0serve"))
    return int(next(l for l in open(pid + "/status") if l.startswith("VmHWM")).split()[1]) // 1024
for i in range(300):
    b = f"name=a&email=gone{i}@example.com&password=correcthorse"
    with socket.create_connection(("127.0.0.1", NOTES)) as c:
        c.sendall(f"POST /register HTTP/1.1\r\nHost: x\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {len(b)}\r\n\r\n{b}".encode())
        time.sleep(0.001)
print("peak memory after 300 abandoned sign-ups:", memory(), "MB")
check("hanging up does not pile up memory", memory() < 400, f"{memory()} MB")
# A password that another program stored can ask for more memory or work than ours: PHP for 64 MB and 3 rounds.
def server(file, how="r"): return open(f"/proc/{open(f'/tmp/t{NOTES}.pid').read().strip()}/{file}", how)
def most():
    """The most memory that it had since the last time, in MB. It gives back what a password took as soon as that is done."""
    had = int(next(l for l in server("status") if l.startswith("VmHWM")).split()[1]) // 1024
    with server("clear_refs", "w") as f: f.write("5")
    return had
def asks(memory, rounds): return f"$argon2id$v=19$m={memory},t={rounds},p=1$c29tZXNhbHRzb21lc2FsdA${'A' * 43}"
others = {"php": "$argon2id$v=19$m=65536,t=3,p=4$MDEyMzQ1Njc4OWFiY2RlZg$L1b1NjppUoj/KIEORq1pof4waLxklM0mqKZzt9nCsKI", "greedy": asks(262144, 1), "slow": asks(19456, 200)}
for who, stored in others.items():
    join(who, f"{who}@example.com"); sql(f"update \"user\" set password = '{stored}' where email = '{who}@example.com'")
check("a password that another program stored", login("php@example.com", "correct horse")[0] == 303 and "wrong" in login("php@example.com", "incorrect horse")[1])
most(); before, start = most(), spent(); said = [login(f"{who}@example.com", "correct horse") for who in ("greedy", "slow")]
check("but not one that asks for all the memory, or for hours", all("wrong" in t for _, t in said) and (after := most()) - before < 100 and spent() - start < 100, (said, before, after, spent() - start))
sql("insert into op_session select sha256(i::text::bytea), 1, now() - interval '1 day' from generate_series(1, 5) i")
join("Cleo", "cleo@example.com")
check("expired sessions are removed", sql("select count(*) from op_session where expires < now()") == "0")
sql("insert into op_session select sha256(('s' || i)::bytea), id, now() + i * interval '1 minute' from \"user\", generate_series(1, 150) i where email = 'cleo@example.com'")
notes("POST", "/login", {"email": "cleo@example.com", "password": "correct horse"})
kept = sql("select count(*) || ' ' || count(*) filter (where s.expires > now() + interval '15 hours') || ' ' || round(extract(epoch from min(s.expires) - now()) / 60) from op_session s join \"user\" u on u.id = s.user_id where email = 'cleo@example.com'")
check("the oldest sessions of an account make room", kept == "100 2 53", kept)
# Those that are remembered for a month do not push out the short ones, or the other way around.
dana, _ = join("Dana", "dana@example.com")
sql("insert into op_session select sha256(('d' || i)::bytea), id, now() + interval '29 days' + i * interval '1 minute' from \"user\", generate_series(1, 120) i where email = 'dana@example.com'")
for more in ({}, {"remember": "on"}, {}): notes("POST", "/login", {"email": "dana@example.com", "password": "correct horse", **more})
kept = sql("select count(*) filter (where s.expires < now() + interval '17 hours') || ' ' || count(*) filter (where s.expires > now() + interval '17 hours') from op_session s join \"user\" u on u.id = s.user_id where email = 'dana@example.com'")
check("sessions for a day are counted apart from those for a month", notes("GET", "/", cookie=dana)[0] == 200 and kept == "3 100", kept)
check("signing out ends the session", notes("POST", "/logout", {}, bob)[0] == 303 and notes("GET", "/", cookie=bob)[0] == 303)

# ---- runtime ----
s, t, _ = feat("POST", "/items", js={"name": "one", "price": 1.5}); one = json.loads(t)
check("insert and defaults", s == 200 and one["kind"] == "Small" and one["tag"] is None and one["price"] == 1.5 and one["size"] == 0, t)
check("unique handled", feat("POST", "/items", js={"name": "one"})[:2][0] == 400)
check("column limit handled", feat("POST", "/items", js={"name": "x" * 30})[0] == 400)
feat("POST", "/items", js={"name": "two", "tag": "x", "kind": "Big"}); feat("POST", "/items", js={"name": "three", "tag": "ax"})
check("empty values in conditions", json.loads(feat("GET", "/untagged")[1]) == [2, 1, 1, 2], feat("GET", "/untagged")[1])
check("comparing with a value", json.loads(feat("GET", "/untagged?t=x")[1])[2:] == [1, 2])
check("lists of choices", json.loads(feat("GET", "/kinds?k=Big")[1]) == [3, 0, 1], feat("GET", "/kinds?k=Big")[1])
check("empty optional choice", json.loads(feat("GET", "/kinds?k=")[1]) == [3, 0, -1])
check("unknown choice refused", feat("GET", "/kinds?k=big")[0] == 400)
check("visitor without a session", feat("GET", "/who")[1] == '"nobody"')
check("visitor with a made-up session", feat("GET", "/who", cookie="b" * 64)[1] == '"nobody"')
check("list queries", json.loads(feat("GET", "/lists")[1]) == [1, 1, 0, 2], feat("GET", "/lists")[1])
check("unique whatever the names", [feat("POST", "/pair", {})[0] for _ in range(2)] == [200, 400])
def vote(item, voter, tag=""): return feat("POST", "/vote", {"item": item, "voter": voter, "tag": tag})[0]
check("unique together", [vote("a", 1), vote("a", 2), vote("b", 1), vote("a", 1)] == [200, 200, 200, 400])
check("a second unique line, where none is never taken", [vote("c", 1, "x"), vote("d", 1, "x"), vote("d", 2, "x"), vote("d", 1)] == [200, 400, 200, 200])
move = lambda a, b: feat("POST", "/vote/move", {"from": a, "to": b, "voter": 1})[:2]
check("moving onto a taken combination", [move("a", "b")[0], move("a", "z")] == [409, (200, "1")], move("a", "z"))
with concurrent.futures.ThreadPoolExecutor(16) as ex:
    votes = list(ex.map(lambda _: vote("race", 7), range(64)))
check("one vote in a race", votes.count(200) == 1 and votes.count(400) == 63, votes)
check("NUL in a path is a clean 404", feat("GET", "/echo/%00")[0] == 404)
me = {"email": "me@example.com", "password": "first one"}
mine, other = token(feat("POST", "/register", me)[2]), None
check("signed in", feat("GET", "/who", cookie=mine)[1] == '"me@example.com"')
check("password changed", feat("POST", "/password", {"password": "second"}, mine)[1] == "1")
check("a new password ends old sessions", feat("GET", "/who", cookie=mine)[1] == '"nobody"')
# Clients that ask for 4 MB and never read it, while a table is locked.
def connections(): return sum(l.split()[1].endswith(f":{FEATURES:04X}") and l.split()[3] == "01" for l in open("/proc/net/tcp").readlines()[1:])
idle, lazy = connections(), []
for _ in range(20):
    c = socket.socket(); c.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); c.connect(("127.0.0.1", FEATURES))
    c.sendall(b"GET /big?n=100000 HTTP/1.1\r\nHost: x\r\n\r\n"); lazy.append(c)
lazy_since = time.time()
check("lazy clients connected", until(lambda: connections() >= idle + 20), connections())
def quick():
    """Whether others get their answers at once, each of them."""
    try: return all(feat("GET", "/who", cookie="b" * 64, timeout=1.5)[0] == 200 for _ in range(10))
    except TimeoutError: return False
lock = Holding(f"t{FEATURES}", "lock table item")
with concurrent.futures.ThreadPoolExecutor(12) as ex:
    slow = [ex.submit(feat, "GET", "/items/all") for _ in range(8)]
    for _ in range(4):  # these ask and hang up
        with socket.create_connection(("127.0.0.1", FEATURES)) as c: c.sendall(b"GET /items/all HTTP/1.1\r\nHost: x\r\n\r\n"); time.sleep(0.02)
    reached = until(lock.waiting)  # a slow read has reached the locked table
    # For the first 20 ms, nobody can know that these are slow, and others may join them.
    time.sleep(0.1); a = time.time()
    check("slow reads do not hold up others", reached and quick() and not any(f.done() for f in slow), (reached, time.time() - a)); lock.done()
    check("slow reads still finish", all(f.result()[0] == 200 for f in slow))
while connections() > idle and time.time() - lazy_since < 12: time.sleep(0.2)
check("lazy clients are dropped", connections() <= idle, connections())
check("fixed path beats parameter", "one" in feat("GET", "/items/all")[1])
check("error answer rolls back", feat("POST", "/undo", {})[0] == 400)
check("crash answers 500", feat("POST", "/crash", {"by": 2})[0] == 500)
until(lambda: sql(f"select count(*) from pg_stat_activity where datname = 't{FEATURES}' and xact_start is not null and pid <> pg_backend_pid()") == "0")  # its change has ended, one way or the other
check("nothing left behind", "undone" not in feat("GET", "/items/all")[1] and "crashed" not in feat("GET", "/items/all")[1])
check("same route works after", feat("POST", "/crash", {"by": 0})[1] == "0")
check("overflow is an error", feat("GET", "/overflow?n=9999999999")[0] == 500)
crashes = open(f"/tmp/t{FEATURES}.log").read()
where = lambda what: re.findall(rf"\[error\] {what}.*: the handler panicked: (\w+\.opl):(\d+): ", crashes)
def line(file, n): return open(f"tests/features/{file}").read().split("\n")[int(n) - 1]
check("the log says which line of the program crashed", where("GET /overflow") and all("query.n" in line(*w) for w in where("GET /overflow")) and where("POST /crash"), where("(GET|POST)"))
check("also where the compiler could have known", [feat("GET", f"/never?n={n}")[0] for n in (0, 1)] == [500, 500])
answers = [feat("GET", f"/overflow/{n}?n=9999999999")[0] for n in range(8)]
crashes = open(f"/tmp/t{FEATURES}.log").read()
found = {n: [f"CRASH {n}" in line(*w) for w in where(f"GET /overflow/{n}")] for n in range(1, 7)}
check("also in an `else if` and in an attribute", answers == [200, *[500] * 6, 200] and all(f == [True] for f in found.values()), (answers, found, where("GET /overflow/")))
# These databases sort text like people do, as most do outside of Docker.
sql("insert into word (text, low) values ('b', 'x'), ('B', null), ('a', 'X'), ('Zoe', '-x'), ('_', 'x'), ('-a', null), ('été', 'y'), ('A b', 'Y')", FEATURES)
check("this database has another order of its own", sql("select string_agg(t, ' ' order by t) from unnest('{b,B,a,_}'::text[]) t", FEATURES) == "_ a b B")
words = [json.loads(feat("GET", "/words?" + U.urlencode({"from": w}))[1]) for w in ("a", "Z", "é", "x")]
check("text has one order everywhere", words == [{"order": ["-a", "A b", "B", "Zoe", "_", "a", "b", "été"], "wrong": []}] * 4, words)
plan = [sql(f"set enable_seqscan = off; set enable_bitmapscan = off; set enable_sort = off; explain select from word {q}", FEATURES) for q in ("where text = 'a'", "where text < 'a'", "order by text", "where low = 'x' order by text", "order by low, text")]
check("and an index that has it too", all("Index" in p and "Sort" not in p for p in plan), plan)
sql("update word set tags = '{A b,x}' where text in ('A b', '_'); update word set low = text where text = '-a'", FEATURES)
pairs = [feat("GET", "/words/pairs")[1] for _ in range(4)]
# As if another program made these two columns, for people in Sweden.
sql("alter table word alter low type text collate \"sv-SE-x-icu\", alter tags type text[] collate \"sv-SE-x-icu\"", FEATURES)
# Every connection that had asked this before fails once. How many of those come first depends on who is busy.
later = []
while later[-4:] != ["6"] * 4 and len(later) < 60: later.append(feat("GET", "/words/pairs")[1])
check("columns with different orders, and changed while the server runs", pairs + later[-4:] == ["6"] * 8, pairs + later)
check("runaway loop stopped", feat("GET", "/spin?n=1000000")[0] == 500)
check("memory limit", feat("GET", "/memory?n=100000000")[0] == 500)
check("normal loop fine", feat("GET", "/spin?n=100")[0] == 200)
check("a part of a path is never empty", feat("GET", "/echo/")[0] == 404)
check("path decoding", json.loads(feat("GET", "/echo/a%2Fb%20%C3%A9")[1]) == "a/b é")

# ---- dates and totals ----
def seller(e): return token(feat("POST", "/register", {"email": e, "password": "correct horse"})[2])
sue, tom = seller("sue@example.com"), seller("tom@example.com")
def sell(who, item, day, cents, **more): return feat("POST", "/sales", {"item": item, "day": day, "cents": cents, **more}, who)
s, t, _ = sell(sue, "pen", "2026-01-31", 150, rate="0.5", back="")
check("date stored and sent back", s == 200 and json.loads(t)["day"] == "2026-01-31", (s, t))
sell(sue, "ink", "2026-01-31", 50, rate="1.5"); sell(sue, "cap", "2026-02-28", 700); sell(sue, "pen", "2026-03-01", 5); sell(sue, "skip", "2026-01-31", 9000)
sell(tom, "secret", "2026-01-31", 1_000_000)
check("bad dates refused", [sell(sue, "x", d, 1)[0] for d in ("2026-02-30", "31/01/2026", "", "tomorrow", "2026-01-01T00:00", "infinity")] == [400] * 6)
s, t, _ = feat("GET", "/sales?from=2026-01-31", cookie=sue)
check("dates in conditions, links and inputs", t.count("<a ") == 4 and 'href="/echo/2026-02-28">cap 2026-02-28' in t and 'value="2026-01-31"' in t, t)
check("the end of a date range", feat("GET", "/sales?from=2026-01-01&to=2026-01-31", cookie=sue)[1].count("<a ") == 3)
check("grouped totals", json.loads(feat("GET", "/sales/days", cookie=sue)[1]) == [
    {"day": "2026-02-28", "n": 1, "cents": 700, "best": 700, "rate": None, "note": None},
    {"day": "2026-01-31", "n": 2, "cents": 200, "best": 150, "rate": 1, "note": None}], feat("GET", "/sales/days", cookie=sue)[1])
check("totals of everything", json.loads(feat("GET", "/sales/all", cookie=sue)[1]) == [{"n": 5, "cents": 19810, "first": "2026-01-31", "item": "skip"}], feat("GET", "/sales/all", cookie=sue)[1])
check("totals of nothing", json.loads(feat("GET", "/sales/all", cookie=seller("new@example.com"))[1]) == [{"n": 0, "cents": 0, "first": None, "item": None}])
check("grouping by the day of a time", json.loads(feat("GET", "/sales/when", cookie=sue)[1]) == [5], feat("GET", "/sales/when", cookie=sue)[1])
check("today as a default", feat("POST", "/sales/today", {}, tom)[1] == "0")
check("grouping by a choice and an optional", [(x["kind"], x["tag"], x["n"]) for x in json.loads(feat("GET", "/kinds/count")[1])] == [("Big", "x", 1), ("Small", "ax", 1), ("Small", None, 1)], feat("GET", "/kinds/count")[1])
total = lambda q: json.loads(feat("GET", "/sales/totals?item=" + q, cookie=sue)[1])
check("single totals", total("pen") == {"sum": 155, "rates": 0.5, "avg": 77.5, "min": "2026-01-31", "max": "pen", "last": None, "in_days": 4}, total("pen"))
rich = seller("rich@example.com")
for item in ("a", "b"): sell(rich, item, "2026-01-31", 9_000_000_000_000_000_000)
s, t, _ = feat("GET", "/sales/all", cookie=rich)
check("a total that is too large is not the visitor's mistake", s == 500 and "GET /sales/all: database: 22003" in open(f"/tmp/t{FEATURES}.log").read(), (s, t))
check("single totals of nothing", total("secret") == {"sum": 0, "rates": 0, "avg": None, "min": None, "max": None, "last": None, "in_days": 4}, total("secret"))
# ---- who may do what ----
own, edi, rea, out = (seller(f"{n}@papers.example") for n in ("own", "edi", "rea", "out"))
def paper(*path, who=None, **form):
    s, t, _ = feat("POST", "/papers" + "".join(f"/{p}" for p in path), form, who)
    return json.loads(t) if s == 200 else s
def papers(who=None): return {k: " ".join(v) for k, v in json.loads(feat("GET", "/papers", cookie=who)[1]).items()}
secret, shown = paper(who=own, title="secret"), paper(who=own, title="shown", public="on")
check("only the owner shares", [paper(secret, "share", who=w, **{"with": "out@papers.example"}) for w in (out, rea, None)] == [404, 404, 401])
check("sharing", [paper(secret, "share", who=own, **{"with": "edi@papers.example", "can_edit": "on"}), paper(secret, "share", who=own, **{"with": "rea@papers.example"}),
    paper(secret, "share", who=own, **{"with": "rea@papers.example", "can_edit": "on"})] == [True, False, 400])
check("a page for each of them", [feat("GET", f"/papers/{secret}", cookie=w)[0] for w in (own, edi, rea, out, None)] == [200, 200, 200, 404, 404])
check("a page for everyone", [feat("GET", f"/papers/{shown}", cookie=w)[0] for w in (own, edi, out, None)] == [200] * 4)
lists = [papers(w) for w in (own, edi, rea, out, None)]
check("lists", [l["seen"] for l in lists] == ["secret shown"] * 3 + ["shown"] * 2, lists)
check("lists to change", [l["change"] for l in lists] == ["secret shown", "secret", "", "", ""], lists)
check("lists to delete", [l["delete"] for l in lists] == ["secret shown", "", "", "", ""], lists)
check("lists for everyone", [l["everyone"] for l in lists] == ["shown"] * 5, lists)
check("lists of what belongs to them", [l["sheets"] for l in lists] == ["first first"] * 3 + ["first"] * 2, lists)
check("totals of what they may see", [(l["sizes"], l["kinds"]) for l in lists] == [("2 2 first", "hidden 1 public 1")] * 3 + [("1 1 first", "public 1")] * 2, lists)
check("changing", [paper(secret, who=w, title="t") for w in (out, rea, edi, None)] == [0, 0, 1, 401] and paper(shown, who=edi, title="t") == 0)
check("changing what was looked at", [paper(secret, "longer", who=w) for w in (own, edi, rea, out)] == ["t", "t!", 404, 404] and feat("GET", f"/papers/{secret}", cookie=rea)[1] == '"t!!"')
with concurrent.futures.ThreadPoolExecutor(8) as pool: list(pool.map(lambda i: paper(secret, "longer", who=(own, edi)[i % 2]), range(16)))
check("many at once who look and change", json.loads(feat("GET", f"/papers/{secret}", cookie=own)[1]) == "t" + "!" * 18)
for _ in range(2): paper(secret, who=own, title="t")
edits = [[feat("GET", f"/edited?times={n}", cookie=w)[:2] for n in (1, 9 * 10 ** 18)] for w in (own, out, None)]
check("a number that gets too large says nothing about what they may not see", [s for s, _ in edits[0]] == [200, 500] and edits[1:] == [[(200, "0")] * 2] * 2, edits)
check("deleting", [paper(secret, "delete", who=w) for w in (out, rea, edi)] == [0, 0, 0])
check("adding to it", [type(paper(secret, "sheets", who=w, name="more")) is int and paper(secret, "sheets", who=w, name="more") != 404 for w in (own, edi, rea, out)] == [True, True, False, False])
check("adding to what is not there", paper(999_999, "sheets", who=own, name="x") == 404)
theirs, other = paper(who=out, title="theirs"), paper(who=out, title="other")
sheet = paper(theirs, "sheets", who=out, name="moved")
paper(secret, "share", who=own, **{"with": "out@papers.example", "can_edit": "on"})
move = lambda who, to: json.loads(feat("POST", f"/sheets/{sheet}/move", {"paper": to}, who)[1])
check("moving is for who owns both", [move(edi, secret), move(own, secret), move(out, secret), move(out, shown), move(out, 999_999), move(out, other)] == [0, 0, 0, 0, 0, 1])
check("who leaves sees nothing any more", (paper(secret, "leave", who=out), paper(secret, "leave", who=out), feat("GET", f"/papers/{secret}", cookie=out)[0]) == (1, 0, 404))
def club(id, who, **form): s, t, _ = feat("POST", f"/clubs/{id}", form, who); return json.loads(t) if s == 200 else s
c = json.loads(feat("POST", "/clubs", {"name": "readers"}, own)[1])
check("a group", [club(c, edi, person="edi@papers.example"), club(c, own, person="edi@papers.example"), club(c, own, person="edi@papers.example"), club(c, edi, person="rea@papers.example")] == [404, True, False, 404])
check("a name that only admins change", [club(c, w, person="x@x.example", name="new") for w in (own, edi, out)] == [1, 0, 0])
check("who is in a group", [[len(l) for l in json.loads(feat("GET", f"/clubs/{c}", cookie=w)[1])] for w in (own, edi, rea, None)] == [[2, 0], [2, 0], [0, 0], [0, 0]])
check("deleting what is theirs", paper(secret, "delete", who=own) == 1 and papers(edi)["seen"] == "shown")

# ---- what a query takes from other tables, kinds of accounts, and links with a code ----
def post(path, who=None, **form): s, t, _ = feat("POST", path, form, who); return json.loads(t) if s == 200 else s
def get(path, who=None): s, t, _ = feat("GET", path, cookie=who); return json.loads(t) if s == 200 else s
bea, stan, otto = (seller(f"{n}@desks.example") for n in ("bea", "stan", "otto"))
number = {n: int(sql(f"select id from \"user\" where email = '{n}@desks.example'", FEATURES)) for n in ("bea", "stan", "otto")}
for who, name in ((bea, "Bea"), (stan, "Stan")): post("/people/me", who, name=name)
sql(f"update \"user\" set staff = true where id = {number['stan']}", FEATURES)
red, blue = post("/teams", name="red", city="Rome", tag=["a", "b"]), post("/teams", name="blue")
front = post("/desks", bea, name="front", team=red, open="on", pay=5)
back = post("/desks", bea, name="back", team=blue, next=front, pay=7)
side = post("/desks", otto, name="side", next=front, open="on", pay=1)
desks = lambda who=None: {d["name"]: d for d in get("/desks", who)}
check("columns of other tables", desks()["front"] == {"id": front, "name": "front", "team": "red", "city": "Rome", "since": "2026-01-31", "fee": "1.25", "tags": ["a", "b"], "boss": None, "next": None, "its_team": None}, desks())
check("nothing where a link leads to nothing", desks()["side"] == {"id": side, "name": "side", **dict.fromkeys(["team", "city", "since", "fee", "tags", "boss"]), "next": "front", "its_team": "red"}, desks())
seen = [[(n, d["boss"], d["next"]) for n, d in desks(w).items()] for w in (None, bea, otto, stan)]
check("only what whoever asks may see", seen == [
    [("side", None, "front"), ("front", None, None)], [("side", None, "front"), ("front", "Bea", None), ("back", "Bea", "front")],
    [("side", "", "front"), ("front", None, None)], [("side", "", "front"), ("front", "Bea", None), ("back", "Bea", "front")]], seen)
found = [get(f"/desks/of/{t}", w) for t, w in (("red", None), ("red", stan), ("blue", None), ("blue", bea), ("x", bea))]
check("found by a column of another table", found == [[["front"], []], [["front"], ["front"]], [[], []], [["back"], ["back"]], [[], []]], found)
found = [get("/desks/either", w) for w in (None, bea, otto, stan)]
check("each side of an `or` for whoever may see it", found == [["side"], ["front", "back", "side"], ["side"], ["front", "back", "side"]], found)
teams = [[(p["team"], p["n"], p["pay"], p["fee"]) for p in get("/desks/per-team", w)] for w in (None, bea, otto, stan)]
check("grouped by it, with what they may add up", teams == [[], [("blue", 1, 7, "1.25"), ("red", 1, 5, "1.25")], [(None, 1, 1, None)], [("blue", 1, 7, "1.25"), ("red", 1, 5, "1.25"), (None, 1, 1, None)]], teams)
check("compared with it", [get("/desks/beside", w) for w in (None, bea)] == [[1, 0, 1], [2, 0, 1]], [get("/desks/beside", w) for w in (None, bea)])
# An id that a visitor makes up is no way to find out what is there.
away = [post("/desks", otto, name="x", pay=1, next=n) for n in (back, 999_999)] + [post(f"/desks/{side}/next", otto, next=n) for n in (back, 999_999)]
check("nobody points to what they may not see", away == [404, 404, 0, 0] and [post(f"/desks/{side}/next", otto, **f) for f in ({"next": front}, {}, {"next": side})] == [1, 1, 1], away)
check("a kind of account may do more", [post(f"/desks/{back}", w, open="on") for w in (None, otto, bea, stan)] == [401, 0, 1, 1])
check("and only what a line says", [post(f"/desks/{side}/next", w, next=front) for w in (stan, bea, otto)] == [0, 0, 1])
check("nobody makes themselves such an account", [post(f"/people/{number['otto']}/staff", w, staff="on") for w in (otto, bea)] == [0, 0] and len(get("/desks/per-team", otto)) == 1)
check("others do, and that counts from then on", post(f"/people/{number['otto']}/staff", stan, staff="on") == 1 and len(get("/desks/per-team", otto)) == 3
    and post(f"/people/{number['otto']}/staff", stan) == 1 and len(get("/desks/per-team", otto)) == 1)
people = [get("/people", w) for w in (None, otto, stan)]
check("only the names of others", people == [{"names": [], "mails": m} if not n else {"names": ["Bea", "Stan"], "mails": m} for n, m in ((0, []), (1, []), (1, ["bea@desks.example", "stan@desks.example"]))], people)
post(f"/desks/{front}", bea)
check("saved from another table, as far as they may see it", [post(f"/desks/{d}/same", w) for d, w in ((back, bea), (side, otto), (back, otto))] == [1, 1, 0] and [*desks(bea)] == ["nothing", "front"], desks(bea))
see, edit = post("/docs", bea, title="Plan")
plan = get("/docs/mine", bea)[0]
found = [get(f"/docs?code={c}") for c in (see, edit, see[:-1], "", see + edit)]
check("whoever has the link", found == [["Plan", ""]] * 2 + [404, 404, 400], found)
check("changes it only with the one for that", [post("/docs/text", code=c, text="new") for c in (see, "", edit)] == [0, 0, 1] and get(f"/docs?code={see}") == ["Plan", "new"])
check("with a link or as the owner", [get(f"/docs/{plan}" + f"?code={c}" * bool(c), w) for c, w in ((see, None), (edit, None), ("", None), ("wrong", None), ("", bea), ("", otto), (see, otto))] == ["Plan", "Plan", 404, 404, "Plan", 404, "Plan"])
# One from before the program made them. Somebody can guess that.
sql(f"update doc set see = 'fifteen_letters' where id = {plan}", FEATURES)
check("but no code that is too short", [get("/docs?code=fifteen_letters"), get(f"/docs/{plan}?code=fifteen_letters"), post(f"/docs/{plan}/parts", code="fifteen_letters", text="x")] == [404] * 3)
sql(f"update doc set see = '{see}' where id = {plan}", FEATURES)
check("what belongs to it", [post(f"/docs/{plan}/parts", w, text=t, **c) for t, c, w in (("a", {}, None), ("b", {"code": see}, None), ("c", {"code": edit}, None), ("d", {}, bea), ("e", {}, otto))] == [404, 404, "added", "added", 404]
    and get(f"/docs?code={see}") == ["Plan", "new", "c", "d"])

# ---- some and all, and rows with a name ----
pick = random.Random(7)
SOME = ["red", "Red", "blue", "re", "e", "a_b", "50%", "%", "_", "\\d", "it's", "Über", "über", "7", 'x"y', "{b}"]
quoted = lambda v: "NULL" if v is None else "'" + v.replace("'", "''") + "'"
words = lambda least, most: pick.sample(SOME, pick.randint(least, most))
crates = [f"({quoted(pick.choice([w := ' '.join(words(1, 3)), w, pick.choice(SOME)])[:40])}, {quoted(' '.join(words(0, 4)))}, {quoted(pick.choice([None] + SOME[:5]))}, '{pick.choice(['Attic', 'Cellar'])}', ARRAY[{', '.join(map(quoted, words(0, 4)))}]::text[], ARRAY[{', '.join(map(str, pick.sample([0, 3, 7, 12, 60], pick.randint(0, 4))))}]::bigint[], {pick.randint(0, 9)})" for _ in range(80)]
sql("insert into crate (code, about, nick, floor, marks, sizes, price) values " + ", ".join(crates + ["('red', '', NULL, 'Attic', '{}', '{}', 0)"]), FEATURES)
asked = [{"q": " ".join(words(0, 3) + ["", "nowhere"][:pick.choice([0, 0, 0, 1, 2])]), "n": pick.sample([0, 3, 7, 12, 60, 80], pick.randint(0, 3))} for _ in range(60)]
with concurrent.futures.ThreadPoolExecutor(8) as pool: answers = list(pool.map(lambda q: json.loads(feat("GET", "/crates/both?" + U.urlencode(q, doseq=True))[1]), asked))
wrong = [(q, i, found, there) for q, a in zip(asked, answers) for i, (found, there) in enumerate(a) if found != there]
check("some and all, the same in the database as in memory", not wrong and len(answers[0]) == 15, wrong[:2])
check("and not each time the same", all(len({str(a[i][0]) for a in answers}) > 2 for i in range(15)), [len({str(a[i][0]) for a in answers}) for i in range(15)])
several = lambda q, **k: json.loads(feat("GET", "/crates?" + U.urlencode({"q": q, **k}))[1])
count = lambda more, *q: int(sql("select count(*) from crate where " + " and ".join([more] + [f"(position(lower({quoted(w)}) in lower(code)) > 0 or position(lower({quoted(w)}) in lower(about)) > 0)" for w in q]), FEATURES))
check("a page, how many there are, and part of those", [several(" ".join(q), page=p, floor="Attic") for q in ([], ["re"], ["re", "e"], ["ÜBER", "7"], ["nowhere"]) for p in (1, 2)]
      == [[n := count("floor = 'Attic'", *q), max(0, min(2, n - 2 * p)), count("floor = 'Attic' and price > 5", *q)] for q in ([], ["re"], ["re", "e"], ["über", "7"], ["nowhere"]) for p in (0, 1)])
before = count("true"), count("position('red' in lower(code)) > 0"), count("position('red' in lower(code)) > 0 and marks @> array['new']"), count("code = 'red'")
marking = [json.loads(feat("POST", "/crates/mark", {"q": "red", "mark": "new"})[1]) for _ in range(2)]
check("changing and deleting them by that name", before[2] == 0 < before[1] < before[0] and marking == [[before[1], before[1], before[3]], [0, before[1] - before[3], 0]] and count("true") == before[0] - before[3], (before, marking))

# ---- lookup tables, nested JSON, lists, exact numbers, time zones ----
s, t, _ = feat("GET", "/tables")
check("lookup tables as JSON", json.loads(t) == {"ages": {"ann": 30, "bob": 25, "cy": 41, "di": 19}, "one": {"\"<b>": 1}, "none": {}} and "<" not in t, t)
check("a loop over a lookup table keeps its order", "<li>ann is 30</li><li>bob is 25</li><li>cy is 41</li>" in feat("GET", "/tables/page")[1])
line = {"sku": "a", "amount": 2, "price": "19.99", "note": None, "gift": True, "colors": ["Red", "Blue"]}
other = {**line, "price": 0.01, "note": "hi \"<é>\"", "gift": False, "colors": []}
order = {"code": "A1", "lines": [line, other], "tags": ["new", "x y"], "colors": ["Green"], "rate": 0.2125, "address": {
    "street": "Main 1", "since": "2020-02-29", "open": "08:30", "zone": "US/Eastern", "at": 1.0, "weight": 1.5e-3, "email": "A@B.co"}}
# As if these tables were made by a program with other defaults.
sql("alter table \"order\" alter sizes set default '{9}', alter prices drop default, alter days set default '{2000-01-01}', alter open drop default, alter zone set default 'UTC', alter due set default '2000-01-01'", FEATURES)
s, t, _ = feat("POST", "/orders", js=order); saved = json.loads(t) if s == 200 else {}
check("nested JSON is stored and sent back", saved.get("lines") == [line, {**other, "price": "0.01"}] and "<" not in t, (s, t))
check("in the one way that we write it", saved["address"] == {"street": "Main 1", "zip": None, "since": "2020-02-29", "open": "08:30", "zone": "America/New_York", "at": 1, "weight": 0.0015, "email": "a@b.co"}, t)
check("defaults of every kind", [saved[k] for k in ("sizes", "prices", "days", "open", "zone", "due")] == [[], [], [], "09:00", "Europe/Paris", "2026-12-31"], t)
check("money in JSON is text", (saved["total"], saved["rate"]) == ("40.00", "0.2125"), t)
at = f"/orders/{saved['id']}"
def stored(): return json.loads(feat("GET", at)[1])
check("the same from the database", stored() == saved, stored())
# A row that another program wrote can be very large. The connection that read it is closed afterwards, because it keeps the room for its largest row.
from client import until
def room(): return int(next(l for l in open(f"/proc/{open(f'/tmp/t{FEATURES}.pid').read().strip()}/status") if l.startswith("VmRSS")).split()[1]) // 1024
def street(text): sql(f"update \"order\" set address = address || jsonb_build_object('street', {text}) where id = {saved['id']}", FEATURES)
rule = sql("select conname from pg_constraint where conname like 'op_ck%order_address'", FEATURES); says = sql(f"select pg_get_constraintdef(oid) from pg_constraint where conname = '{rule}'", FEATURES)
sql(f'alter table "order" drop constraint {rule}', FEATURES)
small = room(); street("repeat('x', 40000000)"); big = feat("GET", at)[0]; street("'Main 1'")
sql(f'alter table "order" add constraint {rule} {says}', FEATURES)
check("the room for a very large row is given back", big != 200 and until(lambda: stored() == saved and room() - small < 30), (big, small, room()))
def order_with(**k): return feat("POST", "/orders", js={n: v for n, v in {**order, "code": "B", **k}.items() if v != "GONE"})
def line_with(**k): return order_with(lines=[line, {n: v for n, v in {**line, **k}.items() if v != "GONE"}])
def raw_order(b): return feat("POST", "/orders", raw=b, headers={"Content-Type": "application/json"})
for why, (s, t, _) in {
    "taken": feat("POST", "/orders", js=order),
    "lines needs at least 1 value.": order_with(lines=[]), "lines can have at most 50 values.": order_with(lines=[line] * 51),
    "lines is required.": order_with(lines="GONE"), "lines must be a list.": order_with(lines="x"), "tags is required.": order_with(tags="GONE"),
    "lines[1].amount must be at least 1.": line_with(amount=0), "lines[1].amount must be a whole number.": line_with(amount=1.5),
    "lines[1].amount must be a number.": line_with(amount="2"), "lines[1].price can have at most 2 decimals.": line_with(price="1.005"),
    "lines[1].price must be at least 0": line_with(price=-1), "lines[1].price must be a number": line_with(price="abc"), "lines[1].price is too large.": line_with(price="9" * 40),
    "lines[1].sku is required.": line_with(sku="GONE"), "lines[1].sku must be at most 20 characters.": line_with(sku="x" * 21),
    "lines[1].gift is required.": line_with(gift="GONE"), "lines[1].gift must be true or false.": line_with(gift=1),
    "lines[1].colors[1] is not one of the choices.": line_with(colors=["Red", "Pink"]), "lines[1].colors can have at most 3 values.": line_with(colors=["Red"] * 4),
    "tags can have at most 6 values.": order_with(tags=["x"] * 7), "tags[0] must be at most 12 characters.": order_with(tags=["x" * 13]),
    "tags[1] must be at most 10 characters.": order_with(tags=["x", "x" * 11]), "tags[0] must be at least 1 character.": order_with(tags=[""]),
    "tags can have at most 5 values.": order_with(tags=["x"] * 6), "tags[0] contains an invalid character.": order_with(tags=["a\0b"]),
    "address must be an object.": order_with(address=[]), "address.street is required.": order_with(address={}),
    "address.since must be a date": order_with(address={"street": "x", "since": "2021-02-29"}), "address.zone must be a time zone": order_with(address={"street": "x", "zone": "Mars"}),
    "address.email must be a valid email address.": order_with(address={"street": "x", "email": "no"}),
    "code is given twice.": raw_order('{"code":"D","code":"E"}'), "This is not valid JSON, from character 13.": raw_order('{"code":"D",'),
    "This JSON is nested too deeply.": raw_order('{"x":' + "[" * 100_000), "The input must be an object.": raw_order("[]"), "The input is not valid text.": raw_order(b'{"code":"\xff"}'),
    "Expected application/json.": feat("POST", "/orders", {"code": "x"})}.items():
    check(f"refused: {why}", s == 400 and why in t, (s, t))
check("fields that nobody asked for are skipped", order_with(code="C", extra={"a": [1, {"b": None}]}, address=None)[0] == 200)
# Others write to the database too. What they write has to be readable.
def meddle(change): return takes(f"update \"order\" set {change} where code = 'A1'", FEATURES)
broken = ["lines = '[]'", "lines = '{}'", "lines = '[{\"sku\": \"a\"}]'", "lines = jsonb_set(lines, '{0,price}', '1.005')", "lines = jsonb_set(lines, '{0,colors}', '[\"Pink\"]')",
    "lines = jsonb_set(lines, '{0,amount}', '1.5')", "address = 'null'", "address = jsonb_set(address, '{zone}', '\"Mars/Base\"')", "address = jsonb_set(address, '{since}', '\"2026-02-30\"')",
    "address = jsonb_set(address, '{open}', '\"24:00\"')", "address = jsonb_set(address, '{at}', '1e15')", "tags = '{a,NULL}'", "tags = '{{a,b}}'", "tags = '{a,b,c,d,e,f}'", "colors = '{Pink}'",
    "sizes = '{10}'", "prices = '{NaN}'", "days = '{infinity}'", "rate = 'NaN'", "total = -1", "open = '24:00'", "zone = 'Mars/Base'", "due = 'infinity'", "at = '-infinity'"]
check("the database refuses what cannot be read", [b for b in broken if meddle(b)] == [] and stored() == saved, [b for b in broken if meddle(b)])
names = ["address = jsonb_set(address, '{zone}', '5')", "address = jsonb_set(address, '{zone}', '[\"UTC\"]')", "address = jsonb_set(address, '{zone}', '\"\"')", "zone = ''", "zone = 'utc'"]
sql("insert into reader (lang, more) values ('nl', '{}')", FEATURES)
check("names of zones that are not on the list", [b for b in names if meddle(b)] == [] and [takes(f"update reader set {c}", FEATURES) for c in ("more = '{nl,NULL}'", "more = '{{nl,nl}}'", "maybe = ''", "maybe = 'nl'")] == [False] * 3 + [True], [b for b in names if meddle(b)])
sql("delete from reader", FEATURES)
check("and takes what can", meddle("lines = jsonb_set(lines, '{0,price}', '19.9'), address = address - 'zip' || '{\"more\": 1}'") and stored()["lines"][0]["price"] == "19.90" and stored()["address"] == saved["address"], stored())
found = [json.loads(feat("GET", "/orders?" + q)[1]) for q in ("tag=new&tag=x+y&above=39.99", "tag=nope", "color=Green&tag=", "above=40.0001")]
check("several values in an address", found == [["A1", "C"], [], ["A1", "C"], []], found)
tagged = lambda t: json.loads(feat("GET", "/orders/tagged/" + t)[1])
check("searching in lists", [tagged("new"), tagged("%27%3B--")] == [[2, 0, 0, 0], [0, 2, 0, 0]], tagged("new"))
plan = [sql(f"set enable_seqscan = off; explain select from \"order\" where tags {how} array['new']", FEATURES) for how in ("@>", "&&")]
check("with an index", all("Index Scan on op_ix" in p for p in plan), plan)
check("all lines of all orders", feat("GET", "/orders/skus")[1] == '{"a":4}', feat("GET", "/orders/skus"))
odd = ["a,b", "{c}", "\"d\"", "NULL"]
s, t, _ = feat("POST", at, {"sizes": [5, 9, ""], "prices": ["1.5", "2.25"], "days": ["2026-01-31"], "tags": odd})
check("lists from a form", t == "1" and [stored()[k] for k in ("sizes", "prices", "days", "tags")] == [[5, 9], ["1.50", "2.25"], ["2026-01-31"], odd], stored())
check("values of several types in lists", tagged("NULL") == [1, 1, 0, 1], tagged("NULL"))
some = [json.loads(feat("GET", "/orders/with" + q)[1]) for q in ("?any=Red&any=Green&all=Green&tags=new", "", "?any=Red&all=Green&all=Red&tags=new&tags=NULL")]
check("some of several values, and all of them", some == [[2, 2, 1, 1, 2], [0, 2, 2, 1, 2], [0, 0, 0, 1, 2]], some)
for form, why in [({"sizes": [5, 10]}, "sizes[1] must be at most 9."), ({"sizes": range(1, 12)}, "sizes can have at most 9 values."), ({"sizes": [5, "x"]}, "sizes[1] must be a whole number."),
                  ({"sizes": [1, 2, 3, 4, 5]}, "sizes can have at most 4 values."), ({"up": "9" * 37}, "up is too large."), ({"up": "1.001"}, "up can have at most 2 decimals."), ({"up": "99999"}, "not allowed")]:
    s, t, _ = feat("POST", at, form)
    check(f"refused: {why}", s == 400 and why in t, (s, t))
check("exact math in the database", feat("POST", at, {"up": "0.01"})[1] == "1" and [stored()[k] for k in ("total", "address", "rate")] == ["42.21", None, None], stored())
sql("update \"order\" set at = '2026-03-08T04:30:00Z'", FEATURES)
days = lambda z: [d["day"] for d in json.loads(feat("GET", "/orders/days?zone=" + z)[1])]
check("the day depends on the zone", [days(z) for z in ("UTC", "America/New_York", "Asia/Tokyo", "US/Pacific")] == [["2026-03-08"], ["2026-03-07"], ["2026-03-08"], ["2026-03-07"]], days("UTC"))
check("exact totals", json.loads(feat("GET", "/orders/days?zone=UTC")[1]) == [{"day": "2026-03-08", "orders": 2, "total": "82.21", "best": "42.21", "each": 41.105}], feat("GET", "/orders/days?zone=UTC")[1])
s, t, _ = feat("GET", "/orders/sums?zone=Asia/Tokyo&day=2026-03-08")
check("single exact totals", json.loads(t) == {"sum": "82.21", "with_rate": "3381.684100", "min": "40.00", "open": "09:00", "avg": 41.105, "late": 2}, t)
kept = [json.loads(feat("POST", "/guests", {})[1]) for _ in range(3)]
check("fractions of a second come back from JSON", kept == [[True] * 4] * 3, kept)
sql("update guest set at = '2026-01-01T00:00:00Z'::timestamptz + id * interval '0.4 s', clock = '14:30'::time + id * interval '0.4 s', visits = '[{\"at\": -1.5, \"clock\": \"14:30:00.000001\"}]'", FEATURES)
seen = [feat("GET", p)[1] for p in ("/guests", "/guests/clock")]
check("others see whole seconds, but every key is there", seen == [
    '{"1767225600.400000":[-2],"1767225600.800000":[-2],"1767225601.200000":[-2]}',
    '{"14:30:00.400000":1767225600,"14:30:00.800000":1767225600,"14:30:01.200000":1767225601}'], seen)
finer = [f"update guest set visits = '[{{\"at\": {at}, \"clock\": \"{clock}\"}}]'" for at, clock in [("1.0000005", "14:30"), ("1", "14:30:00.0000005"), ("1", "14:30:00."), ("1", "14:30.5"), ("253402300800", "14:30")]]
check("nothing finer than the program can hold", (taken := [q for q in finer if takes(q, FEATURES)]) == [], taken)
s, t, _ = feat("GET", "/prefs?colors=Red&colors=Blue")
check("a page with choices", all(x in t for x in ['value="Red" checked>', 'value="Green">', 'value="Blue" checked>', "<option selected>UTC</option>", "<option>Asia/Tokyo</option>", 'value="2026-01-31"', 'value="14:30"', 'value="9.90"',
    'href="/prefs?colors=Red&amp;colors=Blue&amp;page=1"']) and t.count("<option") > 400, t)
to = [feat("GET", "/prefs/again" + q)[2].getheader("location") for q in ("?colors=Red&colors=Blue", "")]
check("a list in a redirect", to[0] == "/prefs?colors=Red&colors=Blue" and " checked" not in feat("GET", to[1])[1], to)
prefs = {"tags": ["a", "b"], "day": "2026-07-01", "time": "14:30", "zone": "Europe/Paris", "amount": "0.50"}
def save(**k): return feat("POST", "/prefs", {**prefs, **k})
s, t, _ = save(colors=["Red", "Blue"], sizes=["1", "9"], ids=[1, 2], days=["2026-01-01"], kind="Big", all="on")
check("every kind of form field", s == 200 and json.loads(t) == {"colors": ["Red", "Blue"], "tags": ["a", "b"], "sizes": [1, 9], "ids": [1, 2], "days": ["2026-01-01"], "at": 1782909000,
    "time": "14:30", "zone": "Europe/Paris", "amount": "0.50", "all": True, "kind": "Big"}, (s, t))
s, t, _ = save(day="2026-03-08", time="02:30", zone="US/Eastern")
check("an hour that clocks skip, in a zone with an old name", json.loads(t)["at"] == 1772955000 and json.loads(t)["zone"] == "America/New_York" and json.loads(t)["colors"] == [], t)
for field, value, why in [("tags", [], "tags needs at least 1 value."), ("tags", ["", " "], "tags needs at least 1 value."), ("tags", ["a"] * 4, "tags can have at most 3 values."), ("colors", ["Red", "red"], "colors[1] is not one of the choices."),
        ("sizes", [0], "sizes[0] must be at least 1."), ("ids", [-1], "ids[0] must be an id."), ("days", ["x"], "days[0] must be a date"), ("time", "24:00", "time must be a time"), ("zone", "", "zone must be a time zone"),
        ("amount", "0.49", "amount must be at least 0.50."), ("amount", "100.01", "amount must be at most 100"), ("amount", "1e1", "amount must be a number"), ("kind", "x", "kind is not one of the choices.")]:
    s, t, _ = save(**{field: value})
    check(f"refused: {field} {value}", s == 400 and why in t, (s, t))
for field, value in [("amount", ["1", "2"]), ("kind", ["Big", "Big"]), ("all", ["on", "on"])]:
    s, t, _ = save(**{field: value})
    check(f"refused: {field} twice", s == 400 and f"{field} is given twice." in t, (s, t))

# ---- which choice may follow which ----
def claim(name="a"): return json.loads(feat("POST", "/claims", {"name": name})[1])
def does(id, what="", **f): s, t, _ = feat("POST", f"/claims/{id}{what}", f); return json.loads(t) if s == 200 else s
def has(id, *names): c = json.loads(feat("GET", f"/claims/{id}")[1]); return [c[n] for n in names]
c = claim()
check("only a step that the enum names", [does(c, "/pay"), does(c, "/judge", ok="on"), does(c, name="b", stage="Lost")] == [409] * 3)
check("and nothing else of that request stays", has(c, "stage", "paid", "name", "notes", "next") == ["Draft", "0", "a", "0", "1"], has(c, "stage", "paid", "name", "notes", "next"))
check("whoever saves the same again changes nothing about it", [does(c, name="b", stage="Draft"), does(c, name="c", stage="Sent"), does(c, name="d", stage="Sent"), does(c, name="e", stage="Draft")] == [1, 1, 1, 409] and has(c, "stage", "name") == ["Sent", "d"], has(c, "stage", "name"))
with concurrent.futures.ThreadPoolExecutor(12) as pool: many = list(pool.map(lambda _: does(c, "/pay"), range(12)))
check("paid once, also when many do it at once", sorted(many) == [1] + [409] * 11 and has(c, "stage", "paid", "notes", "next") == ["it's paid", "1", "1", "0"], (many, has(c, "stage", "paid", "notes")))
check("what is the end stays that", [does(c, "/pay"), does(c, "/judge"), does(c, name="x", stage="Sent"), does(c, name="x", stage="it's paid")] == [409, 409, 409, 1])
check("a row that is not there is no conflict", does(999999, "/pay") == 404 and does(999999, "/judge") == 0)
c = claim()
check("none is before the start", [does(c, "/second", stage="Sent"), does(c, "/second", stage=""), does(c, "/second/begin"), does(c, "/second", stage="Sent"), does(c, "/second", stage=""), does(c, "/second", stage="Lost"), does(c, "/second/begin")] == [409, 1, 1, 1, 409, 1, 1] and has(c, "second") == ["Sent"], has(c, "second"))
row = [claim("row") for _ in range(3)]; does(row[1], name="row", stage="Sent"); does(row[1], "/judge", ok="on")
check("one that cannot follow stops all of them", does("row", "/send") == 409 and [has(r, "stage")[0] for r in row] == ["Draft", "it's paid", "Draft"], [has(r, "stage") for r in row])
check("a condition leaves them out", does("row", "/send/drafts") == 2 and [has(r, "stage")[0] for r in row] == ["Sent", "it's paid", "Sent"])
# What it was before is only a note, so that follows no steps. Going back to that is a change like all others.
c = row[0]; does(c, "/judge"); was = has(c, "stage", "before"); does("row", "/send/drafts")
check("a note of what it was", was == ["Lost", "Draft"] and has(c, "stage", "before") == ["Sent", "Lost"], (was, has(c, "stage", "before")))
check("going back has to be a step too", [does(c, "/undo"), does(row[1], "/undo"), does(row[2], "/undo")] == [1, 1, 409] and [has(r, "stage")[0] for r in row] == ["Lost", "it's paid", "Sent"], [has(r, "stage", "before") for r in row])
d = claim("asked"); asks = [does(d, "/want", stage="it's paid"), does(d, "/want/yes"), *has(d, "stage"), does(d, "/want", stage="Sent"), does(d, "/want/yes"), *has(d, "stage")]
check("what someone asked for has to be a step too", asks == [1, 409, "Draft", 1, 1, "Sent"], asks)

# ---- jobs ----
def job(path, who=None, **f): return feat("POST", f"/jobs/{path}", f, who)[0]
def ran(name): t = sql(f"select what from ran where name = '{name}'", FEATURES); return t if t or sql(f"select count(*) from ran where name = '{name}'", FEATURES) == "1" else None
def waits(like): return sql(f"select tries || ' ' || case when due = 'infinity' then 'never' else round(extract(epoch from due - now()) / 60)::text end from op_job where input->>'name' = '{like}'", FEATURES)
def about(what): return [l.strip() for l in open(f"/tmp/t{FEATURES}.log") if "[job]" in l and what in l]
def due(where):
    """Has some run now. The server looks for work whenever someone starts a job."""
    sql(f"update op_job set due = now() - interval '1 second' where {where}", FEATURES)
    global woken; woken += 1; job("later", name=f"wake {woken}", days=0); return until(lambda: ran(f"wake {woken}") is not None)
woken, odd = 0, "q\"uo\\te\n<é> '; --"
job("everything", item=7, text=odd, day="2026-02-28", mail="Ann@Example.com")
want = f"7|-9223372036854775807|0.1|12345678901.25|yes|{odd}|ann@example.com|2026-02-28|2026-03-01 08:59:59|08:05|Asia/Tokyo|pt|a 'small' one|2026-02-28 \"{odd}\" 1+-2 a 'small' one+Large|7+7|2|-1|-|yes|a+{odd}|yes|no"
check("a job gets what it was given", until(lambda: ran("everything")) == want, (ran("everything"), about("everything")))
job("tries", name="t done", how="done")
check("a job runs, and what it started too", until(lambda: ran("t done went on") is not None) and ran("t done") == "done" and waits("t done") == waits("t done went on") == "", waits("t done"))
sql("insert into ran (name) values ('taken')", FEATURES)
for how, why in {"later": re.escape(r'not \"ready\"\nyet'), "crash": r"the handler panicked: jobs\.opl:\d+: attempt to add with overflow", "taken": "this conflicts with a change that already happened"}.items():
    job("tries", name=f"t {how}", how=how)
    check(f"undone and tried again: {how}", until(lambda: waits(f"t {how}") == "1 1") and ran(f"t {how}") is None and ran(f"t {how} went on") is None and waits(f"t {how} went on") == "", waits(f"t {how}"))
    check(f"and the log says why: {how}", until(lambda: any(re.fullmatch(rf"\[job\] tries .*did not work, and will run again in 1 minute: {why}", l) for l in about("tries"))), about("tries"))
job("tries", name="t nothing", how="nothing")
check("something that is not there ends it", until(lambda: about("is over, because something is not there")) and ran("t nothing") is None and waits("t nothing") == "", waits("t nothing"))
sql("update op_job set tries = 3 where input->>'name' = 't later'; update op_job set tries = 9 where input->>'name' = 't taken'", FEATURES)
due("tries in (3, 9)")
check("the waits get longer", until(lambda: waits("t later") == "4 64"), waits("t later"))
check("and at some point nobody tries again", until(lambda: waits("t taken") == "10 never"), waits("t taken"))
how = until(lambda: re.findall(r"this was the last try\. It stays in the table op_job for 30 days\. To run it again: (UPDATE op_job SET .* WHERE id = \d+): ", "\n".join(about("tries"))))
sql(f"delete from ran where name = 'taken'; {(how or [''])[0]}", FEATURES); due("false")
check("the log says how to run it again", until(lambda: ran("taken") == "taken") and waits("t taken") == "", (how, waits("t taken")))
got = [job("undone", name=f"u {how}", how=how) for how in ("refused", "crash", "missing", "fine")]
check("a request that is undone starts nothing", got == [400, 500, 404, 200] and until(lambda: ran("u fine") is not None) and [ran(f"u {how}") for how in ("refused", "crash", "missing")] == [None] * 3 and sql("select count(*) from op_job where input->>'name' like 'u %'", FEATURES) == "0", got)
job("later", name="l before", days=-3); job("later", name="l after", days=3)
check("a moment that is over means now", until(lambda: ran("l before") is not None) and ran("l after") is None and waits("l after") == "0 4320", waits("l after"))
due("input->>'name' = 'l after'")
check("and one later on waits for it", until(lambda: ran("l after") is not None))
job("many", name="m", n=100)
check("each of many runs once", until(lambda: sql("select count(*) || ' ' || count(distinct name) from ran where name like 'm %'", FEATURES) == "200 200", 20) and sql("select count(*) from op_job where name = 'count_down'", FEATURES) == "0", sql("select count(*) from ran where name like 'm %'", FEATURES))
gail, gone = (token(feat("POST", "/register", {"email": f"{n}@example.com", "password": "correct horse"})[2]) for n in ("gail", "gone"))
ids = {n: sql(f"select id from \"user\" where email = '{n}@example.com'", FEATURES) for n in ("gail", "gone")}
job("greet", gail, word="hello", days=0); job("greet", gone, word="hello", days=5); job("later", name="l visitor", days=5)
check("a job acts for whoever started it", until(lambda: ran(f"greet {ids['gail']}")) == "hello gail@example.com 1", ran(f"greet {ids['gail']}"))
who = sql("select string_agg(starter, ',' order by id) from op_job where due > now() + interval '4 days'", FEATURES)
check("whom it counts for, and nothing about where a visitor is", re.fullmatch(rf"person {ids['gone']},visitor [0-9a-f]{{16}}", who), who)
over = len(about("is over")); sql(f"delete from \"user\" where id = {ids['gone']}", FEATURES); due("name = 'greet'")
check("but not for someone who is gone", until(lambda: len(about("is over")) == over + 1) and ran(f"greet {ids['gone']}") is None and sql("select count(*) from op_job where name = 'greet'", FEATURES) == "0", about("greet"))
check("nobody starts one without being asked", [job("greet", word="x", days=0), feat("GET", "/jobs/report")[0]] == [401, 404])

# Those that run by themselves have a row with the next time.
def plan(what): return sql(f"select {what} from op_job where schedule is not null order by schedule", FEATURES).split("\n")
def times(name): return sql(f"select times from ran where name = '{name}'", FEATURES)
check("what runs by itself", plan("name") == ["each_day every 1440 minutes", "nightly every day at 03:30:00 in America/New_York", "report every month on day 28 at 06:15:30 in Asia/Tokyo"], plan("name"))
check("and when", plan("case schedule when 'each_day' then extract(epoch from due)::bigint % 86400 || ' ' || (due <= now() + interval '24 hours')::text when 'nightly' then to_char(due at time zone 'America/New_York', 'HH24:MI:SS') || ' ' || (due <= now() + interval '25 hours')::text "
    "else to_char(due at time zone 'Asia/Tokyo', 'DD HH24:MI:SS') || ' ' || (due <= now() + interval '32 days')::text end") == ["0 true", "03:30:00 true", "28 06:15:30 true"], plan("due"))
before = plan("due")
due("schedule = 'nightly'")
check("one that did not work is tried again", until(lambda: plan("tries")[1] == "1") and plan("round(extract(epoch from due - now()) / 60)")[1] == "1", plan("tries"))
sql("insert into ran (name) values ('nightly'), ('each day')", FEATURES); due("schedule is not null and schedule <> 'report'")
check("and then goes on as planned", until(lambda: (times("nightly"), times("each day")) == ("1", "1")) and until(lambda: plan("tries") == ["0"] * 3) and plan("due")[1:] == before[1:] and plan("(due > now())::text") == ["true"] * 3, (times("nightly"), times("each day"), plan("due"), before))
job("report")
check("someone can start one of those too", until(lambda: ran("report") is not None) and plan("due")[2] == before[2])
check("the queue itself had no trouble", "[later]" not in open(f"/tmp/t{FEATURES}.log").read(), [l for l in open(f"/tmp/t{FEATURES}.log") if "[later]" in l])

# ---- fixed files ----
PUBLIC = "tests/features/public"
def body(path): return open(PUBLIC + path, "rb").read().decode("latin-1")
def fetch(path, method="GET", **h):
    """Without decoding, and as a program: not every file is text."""
    c = http.client.HTTPConnection("127.0.0.1", FEATURES, timeout=9)
    c.request(method, path, headers={k.replace("_", "-"): v for k, v in h.items()}); r = c.getresponse(); b = r.read().decode("latin-1"); c.close()
    return r.status, b, r
for path, kind in {"/img/logo.png": "image/png", "/clip.mp4": "video/mp4", "/favicon.svg": "image/svg+xml", "/about.html": "text/html; charset=utf-8", "/own.woff2": "font/woff2", "/.well-known/security.txt": "text/plain; charset=utf-8"}.items():
    s, b, r = fetch(path); tag = r.getheader("etag")
    check(f"file {path}", (s, b, r.getheader("content-type"), r.getheader("x-content-type-options"), r.getheader("cache-control")) == (200, body(path), kind, "nosniff", "public, no-cache") and tag, (s, b[:50], r.getheaders()))
    check(f"{path} is not sent twice", fetch(path, If_None_Match=tag)[:2] == (304, "") and fetch(path, If_None_Match='"0"')[0] == 200)
    check(f"HEAD {path}", (lambda s, b, r: (s, b, r.getheader("content-length")))(*fetch(path, "HEAD")) == (200, "", str(len(body(path)))))
s, page, r = feat("GET", "/site")
versions = dict(re.findall(r'(?<=[" ])(/[\w./-]+)\?v=([0-9a-f]+)', page))
check("pages name the version of a file", set(versions) == {"/img/logo.png", "/img/logo-2x.png", "/clip.mp4", "/favicon.svg", "/_op/style.css"}, versions)
forever = [fetch(f"{p}?v={v}")[2].getheader("cache-control") for p, v in versions.items()] + [fetch(f"{p}?v=0")[2].getheader("cache-control") for p in ("/clip.mp4", "/_op/style.css")]
check("which browsers may keep", forever == ["public, max-age=31536000, immutable"] * 5 + ["public, no-cache"] * 2, forever)
css = fetch("/_op/style.css")[1]
check("so do styles", re.search(r"src: url\(/own\.woff2\?v=[0-9a-f]+\)", css) and f'url("/img/logo.png?v={versions["/img/logo.png"]}")' in css, css)
clip = body("/clip.mp4")
def piece(asked, **h): s, b, r = fetch("/clip.mp4", Range=asked, **h); return s, b, r.getheader("content-range")
check("parts of a video", [piece("bytes=0-4"), piece("bytes=9995-"), piece("bytes=-3"), piece("bytes=5-99999")] ==
    [(206, "01234", "bytes 0-4/10000"), (206, "56789", "bytes 9995-9999/10000"), (206, "789", "bytes 9997-9999/10000"), (206, clip[5:], "bytes 5-9999/10000")], piece("bytes=9995-"))
check("parts that are not there", piece("bytes=10000-") == (416, "", "bytes */10000") and [piece(r) for r in ("bytes=9-5", "bytes=0-1,5-6", "x")] == [(200, clip, None)] * 3, piece("bytes=10000-"))
check("nobody keeps that answer", fetch(f"/clip.mp4?v={versions['/clip.mp4']}", Range="bytes=10000-")[2].getheader("cache-control") == "private, no-store")
check("no old and new parts together", piece("bytes=0-4", If_Range='"0"')[0] == 200 and piece("bytes=0-4", If_Range=f'"{versions["/clip.mp4"]}"')[0] == 206)
odd = {p: feat("GET", p)[0] for p in ["/.hidden", "/public/clip.mp4", "/img/../clip.mp4", "/img/%2e%2e/clip.mp4", "/../Cargo.toml", "/img/", "/img", "/CLIP.mp4", "/clip.mp4/", "//clip.mp4", "/%2ehidden", "/clip.mp4%00", "/..%2f..%2fsrc/main.rs"]}
check("nothing else is a file", set(odd.values()) == {404}, odd)
check("a file wins over a route with a parameter", feat("GET", "/img/other.png")[1] == '"no file other.png"')
check("files are only read", [feat(m, "/clip.mp4", {})[0] for m in ("POST", "PUT", "DELETE")] == [404] * 3)
policy = lambda p: fetch(p)[2].getheader("content-security-policy")
check("no scripts in files", "default-src 'none'" in policy("/about.html") and "script" not in policy("/about.html") and "sandbox" in policy("/favicon.svg"), policy("/favicon.svg"))

# ---- what search engines and shared links show ----
want = ['<html lang="ar" dir="rtl">', "<title>Site &amp; &lt;more&gt;</title>", '<meta name="description" content="All &quot;kinds&quot; of &lt;things&gt;">', '<link rel="canonical" href="https://shop.example/site">',
    f'<meta property="og:image" content="https://shop.example/img/logo.png?v={versions["/img/logo.png"]}">', '<meta name="robots" content="noindex">', '<link rel="alternate" type="application/rss+xml" href="/feed.xml?text=a&amp;more=b">',
    '<link rel="icon" href="/favicon.svg?v=', '<a href="/img/logo.png">', '<a href="/files/a%20b/c%2Fd/%C3%A9?v=1">', "<video controls src=", '<track src="/plain" kind="captions" srclang="en"></video>']
check("page information", [w for w in want if w not in page] == [], [w for w in want if w not in page])
check("only where it is asked for", '<html lang="en">' in feat("GET", "/prefs")[1] and not re.search("og:|canonical|robots|alternate", feat("GET", "/prefs")[1]))
csp = r.getheader("content-security-policy")
check("forms may lead to the sites that the program names", "form-action 'self' http: https: https://example.com https://pay.example.com;" in csp and "media-src 'self' https:" in csp, csp)
check("and to no others", "form-action 'self';" in notes("GET", "/login")[2].getheader("content-security-policy"))

# ---- settings, and keys that nobody sees ----
check("settings from the server, and defaults for the rest", json.loads(feat("GET", "/settings")[1]) == {"motto": "As it <comes>", "owner": "rich@example.com", "helper": "help@example.com", "banner": None, "rows": 3, "rate": -0.5,
    "fee": "1.50", "open": True, "since": "2026-01-31", "noon": "12:00", "home": "Europe/Paris", "speaks": "nl", "mood": "Loud"}, feat("GET", "/settings")[1])
check("a setting is escaped like all text", '<main title="As it &lt;comes&gt;">As it &lt;comes&gt;!</main>' in feat("GET", "/motto")[1])
check("a setting in a query", feat("GET", "/first")[1] == sql("select least(count(*), 3) from item where size < 3", FEATURES), feat("GET", "/first"))
# Anyone can sign up with this address, so that alone is not enough.
stranger = feat("GET", "/owner", cookie=rich)[0]; sql("update \"user\" set confirmed = true where email in ('rich@example.com', 'tom@example.com')", FEATURES)
check("a setting in an access rule", [stranger] + [feat("GET", "/owner", cookie=c)[0] for c in (rich, tom)] == [403, 200, 403])
check("an address that is a default is in small letters, like all others", sql("insert into contact default values returning mail", FEATURES) == "help@example.com", sql("select mail from contact", FEATURES))
LINKS, JOBS = os.environ["APP_LINK_KEY"], os.environ["APP_JOB_KEY"]
def mac(key, text): return hmac.new(key, text, hashlib.sha256).digest()
def signed(key, *pieces):  # fixed words and values, in turn
    return mac(key, b"".join(bytes([i % 2]) + len(p.encode()).to_bytes(8, "big") + p.encode() for i, p in enumerate(pieces))).hex()
def our(key): return mac(key.encode(), b"OPlang sign")
def enter(name, day, sig, door="enter"): return feat("GET", f"/{door}/{U.quote(name, safe='')}/{day}?" + U.urlencode({"sig": sig}))[:2]
def ticket(name, day): return feat("GET", f"/tickets/{U.quote(name, safe='')}/{day}")[1]
sig = ticket("Zo\u00eb & co", "2026-05-01")
check("a signature is what others calculate too", sig == signed(our(LINKS), "ticket for ", "Zo\u00eb & co", " on ", "2026-05-01"), sig)
check("a signed link opens", enter("Zo\u00eb & co", "2026-05-01", sig) == (200, "Welcome, Zo\u00eb & co"))
wrong = [enter("Zoe & co", "2026-05-01", sig), enter("Zo\u00eb & co", "2026-05-02", sig), enter("x", "2026-05-01", ticket("y", "2026-05-01"))] + [enter("Zo\u00eb & co", "2026-05-01", s) for s in (sig[:-1], sig + "0", sig.upper(), "", " " + sig, "0" * 64, signed(our(JOBS), "ticket for ", "Zo\u00eb & co", " on ", "2026-05-01"),
    # What another service would make with the same key.
    signed(LINKS.encode(), "ticket for ", "Zo\u00eb & co", " on ", "2026-05-01"))]
check("and nothing else does", {s for s, _ in wrong} == {403}, wrong)
# The words around a value cannot be part of it, or the other way around.
sig = ticket("x on 2026-05-01", "2026-05-02")
check("a value does not pass for words", enter("x", "2026-05-01", sig)[0] == enter("x on 2026-05-01 on 2026-05-02", "2026-05-02", sig)[0] == 403)
check("a signature is only good for one thing", enter("a", "2026-05-01", ticket("a", "2026-05-01"), "leave") == (200, "false") and enter("a", "2026-05-01", signed(our(LINKS), "way out for ", "a", " on ", "2026-05-01"), "leave") == (200, "true"))
check("a key that another program sends", [feat("POST", "/jobs", {"key": k})[0] for k in (JOBS, JOBS[:-1], JOBS + "x", LINKS, "", JOBS.upper(), JOBS + "\0")] == [200, 403, 403, 403, 403, 403, 400])
check("also in JSON", [feat("POST", "/jobs.json", js={"key": k})[1] for k in (JOBS, LINKS)] == ["true", "false"])
said = open(f"/tmp/t{FEATURES}.log").read()
check("the log has the settings that a program writes there, and no key", "the job of rich@example.com ran" in said and LINKS not in said and JOBS not in said, said[-300:])

# ---- errors, for people and for programs ----
s, t, r = feat("GET", "/nowhere")
check("a page of its own for errors", s == 404 and '<main class="sorry"><h1>404</h1><p>Not found.</p></main>' in t and "/_op/style.css" in t and "no-store" in r.getheader("cache-control"), (s, t))
def plain(*a, headers={}, **k): return feat(*a, headers={"Accept": "*/*", **headers}, **k)
s, t, r = plain("GET", "/nowhere")
check("JSON for programs", (s, json.loads(t), r.getheader("content-type")) == (404, {"error": "Not found.", "status": 404}, "application/json"), (s, t))
wrong = lambda ask, **f: ask("POST", "/wrong", f)[:2]
check("with the text of the program", wrong(plain, why='no "<b>"') == (410, r'{"error":"no \"\u003cb\u003e\"","status":410}') and "<p>no &quot;&lt;b&gt;&quot;</p>" in wrong(feat, why='no "<b>"')[1], wrong(plain, why='no "<b>"'))
check("an answer with the status of an error", wrong(feat, why="x", own="on") == (418, '"x"'))
s, t = wrong(feat, why="break the page")
check("a broken page for errors is replaced", s == 410 and t.endswith("<title>Error</title><p>break the page"), (s, t))
check("errors undo the work", "wrong" not in json.loads(feat("GET", "/items/all")[1]))
early = {"another site": plain("POST", "/wrong", {"why": "x"}, headers={"Origin": "https://evil.example"}), "too large": plain("POST", "/wrong", raw="why=" + "x" * (2 << 20)), "crash": plain("GET", "/never?n=0"), "input": plain("POST", "/wrong", {}), "signed out": plain("GET", "/sales?from=2026-01-01")}
check("also early and late ones", {k: (s, json.loads(t)["status"]) for k, (s, t, _) in early.items()} == {"another site": (403, 403), "too large": (413, 413), "crash": (500, 500), "input": (400, 400), "signed out": (401, 401)}, {k: v[:2] for k, v in early.items()})
s, t, r = ask(NOTES, "GET", "/", headers={"Accept": "application/json"})
check("programs are not sent to the sign-in page", s == 401 and json.loads(t)["error"] == "You need to sign in." and notes("GET", "/")[0] == 303, (s, t))
check("without a page of its own, a short one", notes("GET", "/nowhere", cookie=ann)[1].endswith("<p>Not found."))

# ---- answers of every kind ----
def leads(*a, **k): s, t, r = feat(*a, **k); return s, r.getheader("location")
s, t, r = feat("GET", "/plain")
check("plain text", (s, t, r.getheader("content-type")) == (200, 'a & <b> "c" é', "text/plain; charset=utf-8"), (s, t))
text = "a & <b> \"c\" 'd' ]]> é\x01\x0b\t😀"
s, t, r = feat("GET", "/feed.xml?" + U.urlencode({"text": text}))
clean, x = text.replace("\x01", "").replace("\x0b", ""), ElementTree.fromstring(t.encode())
channel, inside = x[0], "{http://purl.org/rss/1.0/modules/content/}encoded"
check("XML that others can read", r.getheader("content-type") == "application/xml; charset=utf-8" and t.startswith('<?xml version="1.0" encoding="UTF-8"?>\n<rss ') and channel.get("title") == clean.replace("\t", " ") + "!" and
    [(i.get("n"), i[0].text) for i in channel.findall("item")] == [("1", clean), ("2", clean)] and channel[-1].tag == "last", t)
check("with a page inside, as text", (lambda h: h.startswith("<p title=\"a &amp; &lt;b&gt; &quot;c&quot;") and h.endswith("<br></p>"))(channel.find(inside).text), channel.find(inside).text)
check("full addresses and times for feeds", channel.find("link").text == "https://shop.example/files/" + U.quote(text, safe="") + "/x" and channel.find("when").text == "Sat, 05 Dec 2026 13:03:07 +0000", t)
s, t, _ = feat("POST", "/made", {"name": "made"}); made = json.loads(t)
s2, t2, r2 = feat("DELETE", f"/made/{made}")
check("other good statuses", s == 201 and (s2, t2, r2.getheader("content-type")) == (204, "", None) and "made" not in json.loads(feat("GET", "/items/all")[1]), (s, t, s2, t2))
with socket.create_connection(("127.0.0.1", FEATURES), 5) as c:
    c.sendall(f"DELETE /made/{made} HTTP/1.1\r\nHost: x\r\n\r\nHEAD /clip.mp4 HTTP/1.1\r\nHost: x\r\n\r\nGET /clip.mp4 HTTP/1.1\r\nHost: x\r\nIf-None-Match: {fetch('/clip.mp4')[2].getheader('etag')}\r\n\r\nGET /plain HTTP/1.1\r\nHost: x\r\n\r\n".encode())
    several = b""
    while b'"c"' not in several and (b := c.recv(65536)): several += b
check("answers without content do not mix with the next one", [(a[:3], a.partition(b"\r\n\r\n")[2]) for a in several.split(b"HTTP/1.1 ")][:4] == [(b"", b""), (b"204", b""), (b"200", b""), (b"304", b"")] and several.count(b"HTTP/1.1 200") == 2, several)
check("addresses that changed for good", [leads("GET", "/moved/a/b%20c"), leads("HEAD", "/moved/x"), leads("GET", "/moved/away"), leads("POST", "/moved", {})] == [(301, "/files/a/b%20c?v=2"), (301, "/files/x?v=2"), (301, "https://example.com/new?a=1&b=2"), (303, "/site")], leads("GET", "/moved/a/b%20c"))
check("other sites", [leads("GET", "/away?to=" + U.quote(u, safe="")) for u in ("https://example.com/a?b=é#c", "http://a.b")] == [(303, "https://example.com/a?b=%C3%A9#c"), (303, "http://a.b")] and
    leads("POST", "/away", {"id": "../x?y=1#z @é"}) == (303, "https://pay.example.com/start/..%2Fx%3Fy%3D1%23z%20%40%C3%A9?id=..%2Fx%3Fy%3D1%23z%20%40%C3%A9"), leads("POST", "/away", {"id": "../x?y=1#z @é"}))
check("only real addresses", [leads("GET", "/away?to=" + U.quote(u, safe="")) for u in ("javascript:alert(1)", "//evil.example", "https://a.b/\r\nSet-Cookie: x=1", "data:text/html,x")] == [(404, None)] * 4)

def astray(**q): return leads("GET", "/astray?" + U.urlencode(q, doseq=True))
odd = [astray(a="", b="evil.example"), astray(a="..", b="x"), astray(a=".", b="%2e%2e"), astray(a="a/b", b="\\c"), astray(a="x", b="...", all=["a", "..", "b"]), astray(a="x", b="y", all=["."]), astray(a="x", b="...")]
check("no value leads to another site or page", odd == [(303, "/%00/evil.example/both"), (303, "/%00/x/both"), (303, "/%00/%252e%252e/both"), (303, "/a%2Fb/%5Cc/both"), (301, "/files/a/%00/b?v=1"), (301, "/files/%00?v=1"), (303, "/x/.../both")], odd)
check("there is nothing where it leads", [feat("GET", p)[0] for p in ("/%00/evil.example/both", "/files/a/%00/b", "/files/%00", "/x/.../both")] == [404] * 3 + [200])
def links(a, b): return re.findall(r'(?:href|action)="([^"]*)"|<button>([^<]*)', re.search("<main>.*</main>", feat("GET", "/links?" + U.urlencode({"a": a, "b": b}))[1], re.S).group())
odd = [[x or y for x, y in links(a, b)] for a, b in ((".", ".."), ("", ""))]
check("nor one in a page", odd == [["/%00/%00/both#.", "/img/%00#..", "https://example.com/%00/%00?..", "/shops/%00", "https://shop.example/%00/%00/both"], ["/%00/%00/both#", "/img/%00#..", "https://example.com//?", "/shops/%00", "https://shop.example/%00/%00/both"]], odd)

# ---- paths ----
paths = {p: feat("GET", p)[:2] for p in ["/files/a", "/files/a/b%2Fc/%C3%A9?v=7", "/files/a/edit", "/files/a/b/edit", "/files/new/edit", "/files/new/a/b", "/files/new"]}
several = lambda *p, v="0": (200, json.dumps({"path": p, "v": [v]}, ensure_ascii=False, separators=(",", ":")))
check("all the rest of a path", list(paths.values()) == [several("a"), several("a", "b/c", "é", v="7"), (200, '"edit a"'), several("a", "b", "edit"), (200, "1"), (200, "2"), several("new")], paths)
check("which cannot have empty parts", [feat("GET", p)[0] for p in ("/files", "/files/", "/files//a", "/files/a/", "/files/a//b", "/files/%00", "/files/%ff")] == [404] * 7)
check("a very long path", feat("GET", "/files" + "/a" * 5000)[0] == 200)

# ---- fields for several routes ----
part = {"name": "ab", "size": 5, "tags": ["x", "y"], "note": None}
ways = [feat("GET", "/parts?" + U.urlencode({"name": "ab", "size": 5, "tags": ["x", "y"]}, doseq=True)), feat("POST", "/parts", part | {"note": ""}), feat("POST", "/parts/7", part | {"note": ""}), feat("PUT", "/parts", js=part)]
check("one set of fields, for forms, addresses and JSON", [(s, json.loads(t)) for s, t, _ in ways] == [(200, part)] * 4, [w[:2] for w in ways])
limits = [feat("POST", "/parts", part | {"note": "", **c})[:2] for c in ({"name": "a"}, {"size": 0}, {"size": 101}, {"tags": ["x"] * 3})]
check("with the same limits", [s for s, _ in limits] == [400] * 4 and all(w in t for w, (_, t) in zip(["name must be at least 2", "size must be at least 1", "ab is too big", "tags can have at most 2"], limits)), limits)
check("in JSON too", plain("PUT", "/parts", js=part | {"note": "x" * 10})[1] == '{"error":"note must be at most 9 characters.","status":400}', plain("PUT", "/parts", js=part | {"note": "x" * 10})[1])

# ---- changes inside stored values ----
spot = {"city": "Ghent", "n": 0, "note": None, "inner": {"x": "1.00", "more": [1, 2]}}
shelf = json.loads(feat("POST", "/shelves", js={"base": spot, "spot": spot})[1])["id"]
def change(what, on=None, **f): return feat("POST", f"/shelves/{on or shelf}/{what}", f)[:2]
def now(on=None): return json.loads(feat("GET", f"/shelves/{on or shelf}")[1])
with concurrent.futures.ThreadPoolExecutor(24) as ex:
    adds = list(ex.map(lambda n: change("add", tag=f"t{n}"), range(48)))
    after = now()
    check("nothing gets lost when many add to a list", adds == [(200, "1")] * 48 and sorted(after["tags"]) == sorted(m["city"] for m in after["marks"]) == sorted(f"t{n}" for n in range(48)) and after["kinds"] == ["Big"] * 48, after["tags"])
    drops = list(ex.map(lambda n: change("drop", tag=f"t{n}"), range(47)))
    after = now()
    check("or take from it", (after["tags"], after["marks"]) == (["t47"], [{"city": "t47", "n": 3, "note": None, "inner": {"x": "1.50", "more": [1]}}]), after)
    sql(f"""update shelf set marks = marks || '[{{"city": "old", "n": 3, "inner": {{"x": 1.5, "more": [1], "why": 1}}, "color": "red"}}]' where id = {shelf}""", FEATURES)
    check("also what an older version or another program stored", len(now()["marks"]) == 2 and change("drop", tag="old") == (200, "1") and [m["city"] for m in now()["marks"]] == ["t47"], now()["marks"])
    both = []
    for n in range(12):
        list(ex.map(lambda f: f(), [lambda: change("city", city=f"c{n}"), lambda: change("n", n=n, x=n), lambda: change("note", note=f"n{n}")]))
        both.append(now()["base"])
    check("or change two values of one column", both == [{"city": f"c{n}", "n": n, "note": f"n{n}", "inner": {"x": f"{n}.00", "more": [1, 2]}} for n in range(12)], both)
    check("the rest of it stays", now()["spot"] == {"city": "c11", "n": 0, "note": None, "inner": {"x": "11.00", "more": [11]}}, now()["spot"])
    counts = list(ex.map(lambda _: change("count"), range(40)))
    check("rows that are locked wait their turn", counts == [(200, "1")] * 40 and now()["base"]["n"] == 51, now()["base"])
check("an empty value stays in its place", change("note", note="") == (200, "1") and now()["base"]["note"] is None and now()["base"]["city"] == "c11", now()["base"])
none = json.loads(feat("POST", "/shelves", js={"base": spot | {"inner": None}})[1])["id"]
check("nothing appears where there was nothing", [change("city", none, city="x"), change("n", none, n=5, x=5)] == [(200, "1")] * 2 and now(none)["spot"] is None and now(none)["base"] == {"city": "x", "n": 5, "note": None, "inner": None}, now(none))
kept = now()
for what, f, why in [("add", {"tag": "toolong"}, "tags[0] must be at most 6 characters."), ("city", {"city": "0123456789"}, "base.city must be at most 9 characters."), ("n", {"n": -1, "x": 0}, "base.n must be at least 0."), ("note", {"note": "123456"}, "base.note must be at most 5 characters.")]:
    s, t = change(what, **f)
    check(f"refused: {why}", s == 400 and why in t, (s, t))
full = [change("add", tag=f"f{n}")[0] for n in range(14)]
check("the message says which column is full", "The value for kinds is too large or not allowed." in change("add", tag="more")[1], change("add", tag="more"))
check("one list that is full keeps the others as they are", full == [200] * 12 + [400] * 2 and [len(now()[k]) for k in ("kinds", "tags", "marks")] == [60, 13, 13], full)
check("and nothing else changed", now()["base"] == kept["base"])

check("no record is not an empty record", feat("POST", "/drawers")[1] == "1" and [json.loads(feat("GET", "/drawers")[1])[-1][k] for k in ("gaps", "blanks")] == [[{"wide": {"cm": None}}, {"wide": {"cm": 1}}], []], feat("GET", "/drawers")[1])

# ---- languages ----
check("a few languages", feat("POST", "/speaks", {"langs": ["nl", "pt-BR-x-y"]})[:2] == (200, '["Nederlands","Português"]'), feat("POST", "/speaks", {"langs": ["nl", "pt-BR-x-y"]})[:2])
start = time.time(); s, t, _ = feat("POST", "/speaks", {"langs": ["nl" + "-a" * 19] * 22_000}); took = time.time() - start
check("thousands of languages cost no time", s == 400 and "langs can have at most 3 values" in t and took < 2, (s, t, took))
s, t, _ = feat("POST", "/speaks", {"langs": ["nl"] * 3 + ["xx"]})
check("because reading stops at the first one too many", s == 400 and "langs can have at most 3 values" in t, (s, t))
s, t, _ = feat("POST", "/readers", js={"lang": "NL-nl", "more": ["pt-BR", "zh-Hant-TW"], "maybe": "en-us"})
check("languages in JSON and in columns", (s, {k: v for k, v in json.loads(t).items() if k != "id"}) == (200, {"lang": "nl", "more": ["pt", "zh-TW"], "maybe": "en"}), t)
check("in addresses, queries and keys", [json.loads(feat("GET", "/readers?l=" + l)[1]) for l in ("nl", "pt", "pt-PT")] == [{"of": {k: 1}, "all": ["Nederlands", "Português europeu"]} for k in ("nl", "pt", "pt-PT")], feat("GET", "/readers?l=nl")[1])
check("unknown ones refused", "l must be a language, like en" in feat("GET", "/readers?l=xx")[1] and feat("POST", "/readers", js={"lang": "", "more": []})[0] == 400 and not takes("update reader set lang = 'xx'", FEATURES) and not takes("update reader set more = '{nl,xx}'", FEATURES))
def written(l): return re.search(r"<p.*</p>", feat("GET", f"/written?day=2026-12-05&amount=-1234567.5&l={l}")[1]).group()
space = "\u00a0"
check("dates and amounts for readers", [written(l) for l in ("nl", "en-GB", "ja", "fr")] == [
    f'<p lang="nl" title="nl">5 december 2026 | €{space}-1.234.567,50 | Nederlands</p>', '<p lang="en-GB" title="en-GB">5 December 2026 | -€1,234,567.50 | British English</p>',
    '<p lang="ja" title="ja">2026年12月5日 | -€1,234,567.50 | 日本語</p>', f'<p lang="fr" title="fr">5 décembre 2026 | -1\u202f234\u202f567,50{space}€ | Français</p>'], [written(l) for l in ("nl", "en-GB", "ja", "fr")])
check("right to left", '<html lang="he" dir="rtl">' in feat("GET", "/written?day=2026-12-05&amount=1&l=he")[1])

# ---- odd values, and many visitors at once ----
bill = json.loads(feat("POST", "/bills")[1])
with concurrent.futures.ThreadPoolExecutor(24) as ex:
    done = list(ex.map(lambda n: feat("POST", f"/bills/{bill}", {"cents": n})[:2], range(1, 97)))
check("locking a row after adding one that refers to it", done == [(200, "1")] * 96 and json.loads(feat("GET", f"/bills/{bill}")[1]) == [96 * 97 // 2] * 2, ([d for d in done if d[0] != 200][:3], feat("GET", f"/bills/{bill}")[1]))
show = json.loads(feat("POST", "/shows", {"places": 7})[1])
with concurrent.futures.ThreadPoolExecutor(24) as ex:
    got, took = [list(ex.map(lambda _: feat("POST", f"/shows/{show}{way}")[1], range(60))) for way in ("", "/take")]
check("nobody gets a place that is gone", (sorted(got), sorted(took), json.loads(feat("GET", f"/shows/{show}")[1])) == (["false"] * 53 + ["true"] * 7, ["0"] * 53 + ["1"] * 7, [1, 2, 3, 4, 5, 6, 7]), (got, took, feat("GET", f"/shows/{show}")[1]))
ways = {p: json.loads(feat("GET", p)[1]) for p in ("/either/12", "/either/-3", "/either/abc", "/either/99999999999999999999", "/either/1.5", "/either/12/13", "/pick/12/next", "/pick/abc/next", "/either/9000", "/either/9001", "/pick/-1/next")}
check("a number goes to the route for numbers, the rest to the next one", list(ways.values()) == ["number 12", "number -3", "path 1", "path 1", "path 1", "path 2", "after 12", "pick abc", "number 9000", "path 1", "pick -1"], ways)
check("without a next one, there is nothing", [feat("POST", f"/parts/{n}", part | {"note": ""})[0] for n in (99, 100, -1)] == [200, 404, 404])
yes = [feat("POST", "/yes", {"ok": v})[:2] for v in ("on", "yes", "TRUE", "1", "off", "no", "false", "0", "", "maybe")] + [feat("POST", "/yes", {"other": "1"})[:2]]
check("yes and no in a form", yes[:4] == [(200, "true")] * 4 and yes[4:9] == [(200, "false")] * 5 and yes[9][0] == 400 and "ok must be true or false" in yes[9][1] and yes[10] == (200, "false"), yes)
ways = [re.search("<main>.*</main>", feat("GET", "/yes?ok=" + v)[1], re.S).group() for v in ("true", "false")]
check("yes and no in a page", all(f'aria-hidden="{v}" data-ok="{v}"' in w and f'name="ok" value="{v}"' in w and (" hidden>" in w) == (v == "true") for w, v in zip(ways, ("true", "false"))), ways)
s, t, _ = feat("POST", "/odd")
check("comparing empty values, in the database and in the program", (s, json.loads(t)) == (200, {"wrong": [], "set": ["9", "9"]}), t)
odd = [feat("POST", "/long", {"text": x})[:2] for x in ("".join(chr(97 + (i * i * 7 + i // 3) % 26) for i in range(2600)), "".join(chr(0x4e00 + (i * i * 31 + i * 7) % 20000) for i in range(2600)), "short")]
check("a text that does not fit in an index", odd[0] == (200, "2600") and odd[1][0] == 400 and "A value is too long." in odd[1][1] and odd[2] == (200, "5"), odd)
shares = [feat("GET", f"/share?a={a}&b={b}")[:2] for a, b in ((7, 2), (1, 0), (0, 0), (1, "-0"))]
check("dividing by zero gives nothing", shares == [(200, "[3.5,1]")] + [(200, "[null,null]")] * 3, shares)
s, t, _ = feat("POST", "/divided")
check("and the same in the database as in the program", (s, t) == (200, "[]"), (s, t))
limits = [feat("GET", p) for p in ("/share?a=101&b=1", "/share?a=1&b=-100.5", "/later?day=2026-01-01&days=9223372036854775808&months=0", "/prefs?page=0", "/prefs?page=10")]
check("numbers outside of their limits do not come in", [s for s, _, _ in limits] == [400] * 5 and all(w in t for w, (_, t, _) in zip(["a must be at most 100", "b must be at least -100", "days must be a whole number", "page must be at least 1", "page must be at most 9"], limits)), [x[:2] for x in limits])
floats = ["1.005", "0.285", "2.675", "-1.005", "0.30000000000000004", "0.28499999999999992", "1.0049999999999999", "123456789.125", "1e-20", "0.005", "0.045", "99.995", "1234567.895", "-0.5", "1e15", "8.345", "-0"]
mine, theirs = [feat("GET", f"/cents?a={x}")[1].strip('"') for x in floats], [sql(f"select ('{x}'::float8)::numeric(38,2)", FEATURES) for x in floats]
check("a Float becomes a Decimal like in the database", mine == theirs and mine[:2] == ["1.01", "0.29"], list(zip(floats, mine, theirs)))
later = lambda days, months: feat("GET", f"/later?day=2026-01-01&days={days}&months={months}")[:2]
far, near = 2932896 - 20454, -719162 - 20454
check("dates up to the year 9999 and back to the year 1", [later(1, 1), later(far, 95687), later(near, -24300)] == [(200, '["2026-01-02","2026-02-01"]'), (200, '["9999-12-31","9999-12-01"]'), (200, '["0001-01-01","0001-01-01"]')], [later(1, 1), later(far, 95687), later(near, -24300)])
check("and no further", [later(d, m)[0] for d, m in ((far + 1, 0), (0, 95688), (near - 1, 0), (0, -24301), (9223372036854775807, 0), (0, -9223372036854775807))] == [500] * 6)
def large(*all):
    ids = sql("with n as (insert into large (how, a, b) values " + ", ".join(f"('{how}', {a}, {(b or [1])[0]})" for how, a, *b in all) + " returning id) select string_agg(id::text, ' ' order by id) from n", FEATURES).split()
    return [feat("GET", f"/large/{n}")[:2] for n in ids]
fits = large(("times", "1e308", 1.5), ("sum", 1.5, 2), ("round", 2.5), ("round", "-9.2e18"), ("over", 1, 4), ("over", 1, 0), ("rest", "1e308", 0), ("over", "1e-320", "1e300"))
check("a Float that fits", fits == [(200, "15" + "0" * 307), (200, "3.5"), (200, "3"), (200, "-9200000000000000000"), (200, "0.25"), (200, "null"), (200, "null"), (200, "0")], fits)
check("a Float that got too large ends the request", [s for s, _ in large(("times", "1e308", 10), ("plus", "1e308", "1e308"), ("minus", "-1e308", "1e308"), ("over", "1e308", "1e-10"), ("sum", "1e308", "1e308"), ("round", "9.3e18"), ("round", "-9.3e18"))] == [500] * 7)
check("and none comes in", [feat("GET", f"/cents?a={x}")[0] for x in ("nan", "NaN", "inf", "-Infinity", "1e999", "1.1e15")] == [400] * 6)
got = [takes(f"insert into item (name, price) values ('no number', '{what}')", FEATURES) for what in ("NaN", "Infinity", "-Infinity")]
check("the database keeps out what is no number", got == [False] * 3 and sql("insert into item (name, price) values ('no number 3', 1e308) returning price", FEATURES) == "1e+308" and sql("select count(*) from item where name like 'no number%'", FEATURES) == "1", got)
sql("delete from item where name like 'no number%'", FEATURES)
check("a time of day in a list of records", json.loads(feat("POST", "/weeks")[1]) == [{"from": "14:30:15", "zone": None}], feat("POST", "/weeks")[1])
got = [takes(f"""insert into week (slots) values ('[{{"from": "10:00", "later": {"[" * n + "]" * n}}}]')""", FEATURES) for n in (64, 65)]
check("a field that the program does not know is saved as deep as it can be read", got == [True, False] and (sql("select count(*) from week where slots::text like '%later%'", FEATURES), feat("GET", "/weeks")[0]) == ("1", 200), (got, feat("GET", "/weeks")[:2]))
sql("delete from week where slots::text like '%later%'", FEATURES)

# ---- patterns ----
def search(text): a = time.time(); s, t, _ = feat("POST", "/find", {"text": text}); return s, t, time.time() - a
s, t, took = search("Mail ann@example.com, bob@b.org! or @x. " * 5000)
check("patterns in a long text", (s, json.loads(t)) == (200, {"all": 10000, "end": 0}) and took < 2, (s, t, took))
s, t, took = search("a" * 400_000)
check("a text that others would choke on", (s, json.loads(t)) == (200, {"all": 0, "end": 0}) and took < 2, (s, t, took))

with concurrent.futures.ThreadPoolExecutor(32) as ex:
    done = list(ex.map(lambda _: feat("POST", f"/bump/{one['id']}", {})[0], range(400)))
size = json.loads(feat("GET", f"/items/{one['id']}")[1])["size"]
check("no lost updates", done.count(200) == size == 400, (done.count(200), size))
OURS = "from pg_stat_activity where datname like 't19___' and pid <> pg_backend_pid()"  # limits.py runs at the same time
cut = sql("select clock_timestamp()")
sql(f"select pg_terminate_backend(pid) {OURS}")
until(lambda: sql(f"select count(*) {OURS} and backend_start < '{cut}'") == "0")  # they are gone, not only told to go
check("recovers from lost connections", [feat("GET", "/items/all")[0] for _ in range(20)][-1] == 200)
check("writes recover too", [feat("POST", f"/bump/{one['id']}", {})[0] for _ in range(20)][-1] == 200)
check("no transactions left open", sql(f"select count(*) {OURS} and state like 'idle in transaction%'") == "0")

# ---- the tracker, written by another AI from GUIDE.md ----
def track(*a, **k): return ask(TRACKER, *a, **k)
def member(name):
    r = track("POST", "/register", {"name": name, "email": name + "@example.com", "password": "correct horse"})[2]
    return token(r)
olga, sam = member("olga"), member("sam")
project = lambda slug, **k: track("POST", "/mine", {"name": "P " + xss, "slug": slug, "description": xss, **k}, olga)
s, _, r = project("open", is_public="on"); open_at = r.getheader("location")
s, _, r = project("hidden"); hidden_at = r.getheader("location")
check("slug rules", project("Bad Slug")[0] == 400 and project("open")[0] == 400)
s, t, _ = track("GET", "/")
check("public list", s == 200 and "/p/open" in t and "/p/hidden" not in t and "<script" not in t, t)
check("private project hidden", track("GET", "/p/hidden")[0] == 404 and track("GET", "/api/p/hidden/issues")[0] == 404)
check("private project takes no issues", track("POST", "/p/hidden/issues", {"title": "x", "body": ""}, sam)[0] == 404)
check("must sign in to open an issue", track("POST", "/p/open/issues", {"title": "x", "body": ""})[0] == 401)
at = track("POST", "/p/open/issues", {"title": "Broken " + xss, "body": "b"}, sam)[2].getheader("location")
track("POST", "/p/open/issues", {"title": "Other", "body": "b"}, sam)
check("comment", track("POST", at + "/comments", {"body": "hi " + xss}, olga)[0] == 303)
s, t, _ = track("GET", at)
check("issue page", s == 200 and "olga" in t and "<script" not in t, t)
check("only the owner sets status", track("POST", at + "/status", {"status": "Closed"}, sam)[0] == 404)
sql(f"insert into issue (project, author, title, body) select id, 1, 'Quiet', 'b' from project where slug = 'hidden'", TRACKER)
quiet = "/issues/" + sql("select id from issue where title = 'Quiet'", TRACKER)
check("an issue of a private project", [track("GET", quiet)[0], track("GET", quiet, cookie=sam)[0], track("POST", quiet + "/comments", {"body": "x"}, sam)[0], track("GET", "/mine" + quiet, cookie=sam)[0], track("GET", "/mine" + quiet, cookie=olga)[0]] == [404, 404, 404, 404, 200])
check("no comment was counted there", sql(f"select sum(comment_count) || '/' || (select count(*) from comment) from issue", TRACKER) == "1/1")
check("owner sets status", track("POST", at + "/status", {"status": "Closed"}, olga)[0] == 303)
found = lambda q: [w in track("GET", "/p/open?" + q)[1] for w in ("Broken", "Other")]
check("filter and search", [found("status=Closed"), found("status=Open"), found("q=oTHer"), found("status=&q=")] == [[True, False], [False, True], [False, True], [True, True]])
api = json.loads(track("GET", "/api/p/open/issues")[1])
check("tracker api", [(i["status"], i["comment_count"]) for i in api] == [("Open", 0), ("Closed", 1)], api)
check("cannot manage another's project", track("GET", open_at, cookie=sam)[0] == 404 and track("POST", open_at, {"description": "mine now"}, sam)[0] == 404)
check("owner sees private project", track("GET", hidden_at, cookie=olga)[0] == 200)
track("POST", open_at, {"description": "closed"}, olga)
check("going private hides issues", track("GET", at)[0] == 404 and track("GET", "/p/open")[0] == 404)

# ---- the blog, also written by an AI from GUIDE.md ----
def blog(*a, **k): return ask(BLOG, *a, **k)
def writer(name): return token(blog("POST", "/register", {"name": name, "email": name + "@example.com", "password": "correct horse"})[2])
wendy, carl = writer("wendy"), writer("carl")
posts = [blog("POST", "/my/posts", {"title": "red fox & co", "slug": f"p{i}", "body": xss}, wendy)[2].getheader("location").split("/")[3] for i in range(12)]
check("drafts hidden", blog("GET", "/posts/p0")[0] == blog("GET", "/posts/p0", cookie=wendy)[0] == 404 and blog("GET", "/api/posts")[1] == "[]")
tries = [("publish", {}), ("edit", {"title": "x", "slug": "zz", "body": ""}), ("delete", {})]
check("cannot touch another's post", [blog("POST", f"/my/posts/{posts[0]}/{x}", f, carl)[0] for x, f in tries] == [404] * 3)
for i in posts: blog("POST", f"/my/posts/{i}/publish", {}, wendy)
s, t, _ = blog("GET", "/posts/p0")
t0 = t
check("public post", s == 200 and "wendy" in t and "wendy@" not in t and "<script" not in t, t)
check("menu follows sign-in", "Sign out" in blog("GET", "/", cookie=wendy)[1] and "Sign out" not in blog("GET", "/")[1])
links = lambda t: t.count('href="/posts/')
s, t, _ = blog("GET", "/?" + U.urlencode({"q": "red fox & co"}))
more = re.findall(r'href="([^"]*)">Next', t)
check("first page of a search", links(t) == 10 and len(more) == 1, t)
check("next page of a search", more and links(blog("GET", more[0].replace("&amp;", "&"))[1]) == 2, more)
check("blog api", len(json.loads(blog("GET", "/api/posts")[1])) == 12)
check("pages that are far away", [blog("GET", f"/?page={n}")[0] for n in (1, 2, 1_000, 1_001, 0, 10**18)] == [200] * 3 + [400] * 3)
feed, site_map = (ElementTree.fromstring(blog("GET", p)[1]) for p in ("/feed.xml", "/sitemap.xml"))
check("blog feed", [i.findtext("link") for i in feed.iter("item")] == [f"https://shop.example/posts/p{i}" for i in reversed(range(12))] and feed.find(".//item/description").text == f'<div class="body">{html.escape(xss).replace("&#x27;", "&#39;")}</div>', blog("GET", "/feed.xml")[1])
check("blog site map", len(site_map) == 13 and "Sitemap: https://shop.example/sitemap.xml" in blog("GET", "/robots.txt")[1])
check("blog post for search engines", '<link rel="canonical" href="https://shop.example/posts/p0">' in t0 and '<meta name="description" content="' in t0 and "/feed.xml" in t0, t0)
check("blog errors", [(s, "Back to the posts" in t) for s, t, _ in (blog("GET", "/posts/nothing"), blog("POST", "/my/posts", {"title": "x", "slug": "No Way", "body": ""}, wendy))] == [(404, True), (400, True)])

# ---- how long someone stays signed in ----
for app, who in (notes, "cleo"), (track, "olga"), (blog, "wendy"):
    page = app("GET", "/login")[1]
    given = [app("POST", "/login", {"email": f"{who}@example.com", "password": "correct horse", **box})[2].getheader("set-cookie") or "" for box in ({}, {"remember": "on"})]
    check(f"{who} is only remembered if they want that", '<input name="remember" type="checkbox"> Keep me signed in' in page and "Max-Age" not in given[0] and "; Max-Age=2592000;" in given[1] and all("__Host-session=" in g for g in given), (given, page))

# ---- answers that are kept for everyone ----
def by_hand(story, title): psql(f"t{FEATURES}", f"update story set title = '{title}' where id = {story}")
def given_again(path, story, cookie=None):
    """Whether this address gives what it gave before, after a change that nobody told the server of. At first, the server has to begin to listen to others."""
    word = f"by hand {random.getrandbits(40)}"
    before = feat("GET", path, cookie=cookie)[1]; by_hand(story, word); after = feat("GET", path, cookie=cookie)[1]
    return word not in after and after == before
kim, lou = (token(feat("POST", "/register", {"email": f"{n}@example.com", "password": "correct horse"})[2]) for n in ("kim", "lou"))
story = int(feat("POST", "/stories", {"title": "first"}, kim)[1]); page_of = f"/stories/{story}"
check("an answer is kept", all(until(lambda: given_again(p, story)) for p in (page_of, "/stories")))
change = lambda title, **more: feat("POST", page_of, {"title": title, **more}, kim)[0]
seen = []
for n in range(30):
    change(f"title {n}", open="on"); seen.append(all(f"title {n}" in feat("GET", p)[1] for p in (page_of, "/stories") for _ in range(2)))
check("whoever saves something sees it at once, and so does everyone", all(seen), seen)
s, t, r = feat("GET", page_of)
check("a kept page has all that another one has", s == 200 and t.startswith("<!doctype html>") and "default-src 'none'" in r.getheader("content-security-policy") and "private, no-cache" == r.getheader("cache-control") and r.getheader("etag") and r.getheader("content-type") == "text/html; charset=utf-8", r.getheaders())
s, h, r2 = feat("HEAD", page_of)
check("also when only its head is asked for", (s, h, r2.getheader("content-length")) == (200, "", str(len(t.encode()))), r2.getheaders())
who = lambda cookie=None: [n for n in ("kim@", "lou@", "nobody") if n in feat("GET", page_of, cookie=cookie)[1]]
seen = [who(c) for _ in range(5) for c in (kim, None, lou, None, "f" * 64)]
check("nobody gets the page of someone else", seen == [["kim@"], ["nobody"], ["lou@"], ["nobody"], ["nobody"]] * 5, seen)
check("whoever is signed in gets a page of their own each time", not given_again(page_of, story, kim))
change("taken back")
seen = [feat("GET", page_of)[0], feat("GET", page_of, cookie=lou)[0], feat("GET", page_of, cookie=kim)[0], "taken back" in feat("GET", "/stories")[1]]
check("what is taken back is gone at once", seen == [404, 404, 200, False], seen)
change("back", open="on"); check("and there again", feat("GET", page_of)[0] == 200)
# What the address says, and what it does not.
def lists(query): return json.loads(feat("GET", "/stories?" + query)[1])[-2:]
seen = [lists(q) for _ in range(2) for q in ("q=a", "q=b", "q=a&page=2", "page=2", "", "q=page")]
check("other fields, another answer", seen == [["a", "1"], ["b", "1"], ["a", "2"], ["", "2"], ["", "1"], ["page", "1"]] * 2, seen)
check("a field that is wrong is still refused", [feat("GET", f"/stories?{q}")[0] for q in ("page=1", "page=99", "page=1&page=1", "q=%00")] == [200, 400, 400, 400])
def same_for(first, second):
    word = f"seen {random.getrandbits(40)}"; feat("GET", first); by_hand(story, word); return word not in feat("GET", second)[1]
check("a field that the route does not know changes nothing", until(lambda: same_for("/stories?q=&utm_source=a", "/stories?q=&utm_source=b&fbclid=c")) and not same_for("/stories?page=3", "/stories?page=4"))
check("what looks at the request is made for each", [json.loads(feat("GET", "/stories/language", headers=h)[1]).split()[1] for h in ({"X-Word": "one"}, {}, {"X-Word": "two"})] == ["one", "none", "two"])
def ends_soon():
    feat("POST", "/stories/offers", {}, kim); before = feat("GET", "/stories/offers")[1]
    return before, until(lambda: feat("GET", "/stories/offers")[1] == "0", 6)
seen = ends_soon(); check("what a rule only shows for a while is gone in time", seen == ("1", True), seen)
before = feat("GET", "/stories/when")[1]
check("the time goes on", until(lambda: feat("GET", "/stories/when")[1] != before, 2))
check("a limit also counts what is kept", [feat("GET", "/stories/few")[0] for _ in range(4)] == [200, 200, 200, 429])
# Some change a number, and tell everyone which one is there now. Whoever asks after that may not see an older one.
told, wrong, asked, end = 0, [], 0, time.time() + 4
def changes():
    global told
    while time.time() < end: told = int(feat("POST", f"{page_of}/turn", {}, kim)[1]); time.sleep(random.random() / 50)
def reads():
    global asked
    while time.time() < end:
        least = told; got = int(feat("GET", f"{page_of}/turn")[1]); asked += 1
        if got < least: wrong.append((least, got))
with concurrent.futures.ThreadPoolExecutor(8) as ex:
    done = [ex.submit(f) for f in [changes] + [reads] * 7]; [d.result() for d in done]
check("nobody sees what was there before a change that is saved", told > 50 and asked > 500 and not wrong, (told, asked, wrong[:9]))
feat("POST", f"{page_of}/delete", {}, kim); check("what is deleted is gone at once", feat("GET", page_of)[0] == 404 and feat("GET", f"{page_of}/turn")[0] == 404)

# ---- pages that change by themselves ----
s, t, r = feat("GET", "/wall")
script = re.search(r"<script[^>]*>(.*?)</script>", t, re.S)
csp = r.getheader("content-security-policy")
print_of = lambda t: "'sha256-" + base64.b64encode(hashlib.sha256(t.encode()).digest()).decode() + "'"
check("only our own script may run, word for word", script and t.count("<script") == 1 and f"script-src {print_of(script[1])}; connect-src 'self'" in csp and "unsafe" not in csp and "default-src 'none'" in csp, csp)
s, t, r = feat("GET", "/wall/count")
check("a page that does not change has no script, nor any other", "<script" not in t and "op-live" not in t and "script-src" not in r.getheader("content-security-policy"), t[:300])
check("nor has a program without such pages", "script-src" not in notes("GET", "/login")[2].getheader("content-security-policy"))
line = Line(FEATURES, "/wall")
check("a page that changes keeps a line open", line.open and "cache-control: private, no-store" in line.head, line.head)
shown = re.search(r'name="op-live" content="([0-9a-f]+)"', feat("GET", "/wall")[1])[1]
check("which begins with what the page has now", line.until(f"data: {shown}\n\n".encode()), line.got)
# The server only begins to listen to others now, and then nobody knows what it missed. So there can be news once.
until(lambda: sql("select count(*) from pg_stat_activity where datname = current_database() and (query like 'LISTEN%' or query like '%pg_notify%') and pid <> pg_backend_pid()", FEATURES) == "1")
line.news(.5)
feat("POST", "/wall", {"text": "<i>secret"})
check("it hears of a change", line.until(b"data: \n\n"))
check("and nothing of what it is", b"secret" not in line.got and re.fullmatch(rb"[0-9a-f\r\n]*data: \r?\n[\r\n]*", line.got), line.got); line.got = b""
s = feat("POST", "/items", js={"name": "beside the wall"})[0]; feat("GET", "/wall")
check("but not of other tables, or of who looks", s == 200 and not line.news(.6), s)
feat("POST", "/wall/clear")
check("and of rows that go along with others", line.news())
check("what is gone is gone", "<li " not in feat("GET", "/wall")[1])
line.close()
line = Line(FEATURES, "/wall"); line.news(.5)
feat("POST", "/wall/clear")
none = not line.news(.6); feat("POST", "/wall", {"text": "b"})
check("a change that changes nothing is no news", line.open and none and line.news(), (line.head, none)); line.close(); feat("POST", "/wall/clear")
line = Line(FEATURES, "/wall/me", bea); line.news(.5)
post("/people/me", bea, name="Bea")
check("what a page shows of whoever looks counts too", line.open and line.news(), line.head); line.close()
refused = Line(FEATURES, "/wall/mine")
check("who may not see a page gets no line", not refused.open and " 200 " not in refused.head[:15], refused.head); refused.close()
plain = Line(FEATURES, "/wall/count")
check("a page that does not change has none", not plain.open and " 200 " in plain.head[:15] and "text/html" in plain.head, plain.head); plain.close()
s, t, r = feat("POST", "/wall", {"text": "a"}, headers={"Op-Live": "1", "Content-Type": "application/x-www-form-urlencoded"})
check("our script gets to know where a redirect goes", (s, r.getheader("op-to"), r.getheader("location")) == (204, "/wall", None), (s, r.getheaders()))
check("and no cache gives that to someone else", r.getheader("cache-control") == "private, no-store" and r.getheader("vary") == "op-live", r.getheaders())
again = [feat("GET", "/prefs/again", headers=h)[2] for h in ({"Op-Live": "1"}, {})]
check("nor what everyone may get", [(a.status, a.getheader("cache-control"), a.getheader("vary")) for a in again] == [(204, "private, no-store", "op-live"), (303, None, "op-live")], [a.getheaders() for a in again])
s, t, r = feat("POST", "/wall", {"text": "a"}, headers={"Op-Live": "1", "Sec-Fetch-Site": "cross-site", "Content-Type": "application/x-www-form-urlencoded"})
check("and other sites still send nothing", s == 403, s)
s, t, r = notes("POST", "/login", {"email": "cleo@example.com", "password": "correct horse"}, headers={"Op-Live": "1", "Content-Type": "application/x-www-form-urlencoded"})
check("a program without such pages knows no such thing", s == 303 and r.getheader("location") == "/" and r.getheader("op-to") is None, (s, t[:200], r.getheaders()))
check("nothing reloads pages in a program that is online", feat("GET", "/_op/reload")[0] == 404)

# ---- scripts of others ----
s, t, r = feat("GET", "/cages"); csp = r.getheader("content-security-policy")
check("a page can only show its cages, and what is on the list", "frame-src https://guests.example https://player.vimeo.com 'self'" in csp and "script-src 'sha256-" in csp and "unsafe" not in csp, csp)
cages = dict(re.findall(r'<iframe title="([^"]*)" referrerpolicy="origin" sandbox="([^"]*)"', t)); films = re.findall(r'<iframe title="A film" src="([^"]*)" sandbox="([^"]*)"', t)
check("and hears no more of the page than the name of the site", t.count("<iframe title=") == 4 and all('referrerpolicy="' in f for f in t.split("<iframe ")[1:]) and t.count('referrerpolicy="origin"') >= 3, t)
check("one without an address of its own has no origin", cages == {"Shops": "allow-scripts allow-same-origin", "Plain": "allow-scripts", "Pay": "allow-scripts allow-same-origin allow-forms allow-popups"} and "https://guests.example/_op/guest/pay?v=" in t, cages)
check("a frame of another site cannot move the page", len(films) == 1 and "top" not in films[0][1], films)
check("what a cage gets cannot leave its attribute", 'data-op-takes="[{' in t and "<b>" not in t.split("data-op-takes=")[1].split("></iframe>")[0], t)
s, t, r = feat("GET", "/_op/guest/plain"); csp = r.getheader("content-security-policy")
check("a cage can only reach its sites", s == 200 and csp.startswith("sandbox allow-scripts; default-src 'none'; ") and "connect-src https://api.example.com;" in csp and "form-action 'none'" in csp and "same-origin" not in csp and csp.endswith("frame-ancestors 'self'"), csp)
s, t, r = feat("GET", "/_op/guest/shops"); csp = r.getheader("content-security-policy")
check("our own map runs nothing but itself, and only fetches pictures", "unsafe-eval" not in csp and re.search(r"script-src 'self' 'sha256-[^' ]+';", csp) and "img-src https://tile.example.com;" in csp and "connect-src" not in csp and csp.startswith("sandbox allow-scripts allow-same-origin; default-src 'none';"), csp)
check("its script comes from this site", re.search(r'<script src="(/_op/map\.js\?v=[0-9a-f]+)">', t) and fetch(re.search(r'src="(/_op/map\.js\?v=[0-9a-f]+)"', t)[1])[2].getheader("content-type") == "text/javascript; charset=utf-8", t[-200:])
dark = [b'name="color-scheme" content="light dark"' in (page if isinstance(page, bytes) else page.encode()) for page in (feat("GET", "/_op/guest/plain")[1], feat("GET", "/_op/guest/pay", headers={"Host": "guests.example"})[1])]
check("only one with colors for both can be dark", dark == [False, True], dark)
check("it is only there for a frame", [feat("GET", "/_op/guest/plain", headers={"Sec-Fetch-Dest": d})[0] for d in ("iframe", "document")] == [200, 404])
check("one with an address of its own is not on the site itself", feat("GET", "/_op/guest/pay")[0] == 404 and feat("GET", "/_op/guest/nobody")[0] == 404)
there = {"Host": "guests.example"}
s, t, r = feat("GET", "/_op/guest/pay", headers=there); csp = r.getheader("content-security-policy")
check("but only at that address, and only our pages can show it", s == 200 and "allow-same-origin" in csp and csp.endswith("frame-ancestors https://shop.example") and "connect-src https://pay.example.com https://*.pay.example.net;" in csp, csp)
check("and there is nothing else of the site there", [feat("GET", p, headers=there)[0] for p in ("/", "/cages", "/who", "/pay.js")] == [404, 404, 404, 200] and feat("POST", "/items", js={"name": "x"}, headers=there)[0] == 404 and feat("GET", "/", headers={"Host": "GUESTS.example"})[0] == 404)
check("a browser that still has a script for a page without a connection throws it away", "unregister" in feat("GET", "/_op/worker.js")[1])
# ---- forms that take some work ----
def worked(path, at=None):
    at = int(time.time()) if at is None else at
    return next(f"{at}.{n}" for n in itertools.count(int.from_bytes(os.urandom(5))) if hashlib.sha256(f"{at}.{n} {path}".encode()).digest()[:2] == b"\0\0")
def pay(work): return feat("POST", "/cages", {"paid": "yes"}, headers={"Op-Work": work, "Content-Type": "application/x-www-form-urlencoded"} if work else {})[0]
one, other, old = worked("/cages"), worked("/items"), worked("/cages", int(time.time()) - 3600)
check("a form that wants some work only takes it once, and only for itself", [pay(w) for w in (None, "x", other, old, one, one)] == [403, 403, 403, 403, 200, 403])
check("and the page says so", " data-op-work>" in feat("GET", "/cages/form")[1] or " data-op-work " in feat("GET", "/cages/form")[1])
answer = lambda work: feat("POST", "/cages", {"paid": "yes"}, headers={**({"Op-Work": work} if work else {}), "Content-Type": "application/x-www-form-urlencoded"})[2]
check("whoever has the wrong time hears the right one", all(abs(int(answer(w).getheader("op-now")) - time.time()) < 5 for w in (None, old)) and answer(worked("/cages")).getheader("op-now") is None)
check("a clock may be a little off", [pay(worked("/cages", int(time.time()) + d)) for d in (-60, 20, 90, -200)] == [200, 200, 403, 403])

finish("live checks")
