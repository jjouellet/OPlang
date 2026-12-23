"""Attacks the running example apps. Usage: live.py notes_port features_port tracker_port blog_port"""
import concurrent.futures, glob, http.client, json, re, socket, subprocess, sys, time, urllib.parse as U

NOTES, FEATURES, TRACKER, BLOG = map(int, sys.argv[1:5])
bad, count = [], 0

def check(name, ok, detail=""):
    global count
    count += 1
    if not ok:
        bad.append(name)
        print("FAIL", name, str(detail)[:300])

def ask(port, method, path, form=None, cookie=None, headers={}, raw=None, js=None):
    h, body = dict(headers), raw
    if form is not None:
        body = U.urlencode(form); h.setdefault("Content-Type", "application/x-www-form-urlencoded")
    if js is not None:
        body = json.dumps(js); h.setdefault("Content-Type", "application/json")
    if cookie:
        h["Cookie"] = "__Host-session=" + cookie
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=40)
    c.request(method, path, body, h)
    r = c.getresponse()
    text = r.read().decode("utf-8", "replace")
    c.close()
    return r.status, text, r

def notes(*a, **k): return ask(NOTES, *a, **k)
def feat(*a, **k): return ask(FEATURES, *a, **k)
def sql(q, port=NOTES): return subprocess.run(["psql", "-d", f"t{port}", "-qtAX", "-c", q], capture_output=True, text=True).stdout.strip()
def token(r): return (r.getheader("set-cookie") or "").split("=", 1)[-1].split(";")[0]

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
s, t, _ = notes("POST", "/register", {"name": "x", "email": "ann@example.com", "password": "correct horse"})
check("duplicate email refused, ignoring case", s == 400, (s, t))
s, t, _ = notes("POST", "/register", {"name": "x", "email": "c@example.com", "password": "short"})
check("short password refused", s == 400 and "at least 10" in t, (s, t))
check("bad email refused", notes("POST", "/register", {"name": "x", "email": "nope", "password": "correct horse"})[0] == 400)
check("password stored as argon2", sql("select count(*) from \"user\" where password like '$argon2id$%'") == "2")
check("raw session token not stored", sql(f"select count(*) from op_session where token = '{ann}'::bytea") == "0")
s, _, r = notes("GET", "/")
check("signed out goes to login", s == 303 and r.getheader("location") == "/login", s)
check("made-up session refused", notes("GET", "/", cookie="a" * 64)[0] == 303)
check("odd session refused", notes("GET", "/", cookie="' OR 1=1 --")[0] == 303)
check("admin page refused", notes("GET", "/admin", cookie=ann)[0] == 403)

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
check("same-origin allowed", notes("POST", "/notes", f, ann, {"Origin": f"http://127.0.0.1:{NOTES}"})[0] == 303)
check("GET cannot delete", notes("GET", own + "/delete", cookie=ann)[0] == 404)

# ---- bad input ----
for name, form in {
    "title too long": {**f, "title": "x" * 201}, "title empty": {**f, "title": ""}, "missing title": {"body": "x", "color": "Plain"},
    "unknown choice": {**f, "color": "Red"}, "NUL byte": {**f, "title": "a\0b"}}.items():
    check(name + " refused", notes("POST", "/notes", form, ann)[0] == 400)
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
r = wire(b"POST /login HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /admin HTTP/1.1\r\nHost: x\r\n\r\n")
check("mixed body lengths do not smuggle", r.count(b"HTTP/1.1") <= 2 and b" 200 " not in r, r)
check("garbage refused", b" 200 " not in wire(b"\x16\x03\x01 nonsense\r\n\r\n"))

# ---- guessing passwords ----
def login(email, pw): 
    a = time.perf_counter(); s, t, _ = notes("POST", "/login", {"email": email, "password": pw}); return s, t, time.perf_counter() - a
known = sorted(login("bob@example.com", "wrong")[2] for _ in range(5))[2]
missing = sorted(login("nobody@example.com", "wrong")[2] for _ in range(5))[2]
check("login time does not reveal accounts", 0.5 < known / missing < 2, (known, missing))
for _ in range(5): login("bob@example.com", "wrong")
s, t, _ = login("bob@example.com", "correct horse")
check("guessing is limited", s == 400 and "Too many" in t, (s, t))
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
sql("insert into op_session select sha256(i::text::bytea), 1, now() - interval '1 day' from generate_series(1, 5) i")
join("Cleo", "cleo@example.com")
check("expired sessions are removed", sql("select count(*) from op_session where expires < now()") == "0")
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
lazy_since = time.time(); time.sleep(0.5)
check("lazy clients connected", connections() >= idle + 20, connections())
lock = subprocess.Popen(["psql", "-d", f"t{FEATURES}", "-qc", "begin; lock table item; select pg_sleep(3)"], stdout=subprocess.DEVNULL); time.sleep(0.3)
with concurrent.futures.ThreadPoolExecutor(12) as ex:
    slow = [ex.submit(feat, "GET", "/items/all") for _ in range(8)]
    for _ in range(4):  # these ask and hang up
        with socket.create_connection(("127.0.0.1", FEATURES)) as c: c.sendall(b"GET /items/all HTTP/1.1\r\nHost: x\r\n\r\n"); time.sleep(0.02)
    time.sleep(0.3); a = time.time()
    ok = [feat("GET", "/who", cookie="b" * 64)[0] for _ in range(10)]; took = time.time() - a
    check("slow reads do not hold up others", ok == [200] * 10 and took < 1 and lock.poll() is None, (ok, took))
    check("slow reads still finish", all(f.result()[0] == 200 for f in slow))
lock.wait()
while connections() > idle and time.time() - lazy_since < 12: time.sleep(0.2)
check("lazy clients are dropped", connections() <= idle, connections())
check("fixed path beats parameter", "one" in feat("GET", "/items/all")[1])
check("error answer rolls back", feat("POST", "/undo", {})[0] == 400)
check("crash answers 500", feat("POST", "/crash", {"by": 0})[0] == 500)
time.sleep(0.2)
check("nothing left behind", "undone" not in feat("GET", "/items/all")[1] and "crashed" not in feat("GET", "/items/all")[1])
check("same route works after", feat("POST", "/crash", {"by": 5})[1] == "2")
check("overflow is an error", feat("GET", "/overflow?n=9999999999")[0] == 500)
check("runaway loop stopped", feat("GET", "/spin?n=1000000")[0] == 500)
check("memory limit", feat("GET", "/memory?n=100000000")[0] == 500)
check("normal loop fine", feat("GET", "/spin?n=100")[0] == 200)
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
check("single totals of nothing", total("secret") == {"sum": 0, "rates": 0, "avg": None, "min": None, "max": None, "last": None, "in_days": 4}, total("secret"))
with concurrent.futures.ThreadPoolExecutor(32) as ex:
    done = list(ex.map(lambda _: feat("POST", f"/bump/{one['id']}", {})[0], range(400)))
size = json.loads(feat("GET", f"/items/{one['id']}")[1])["size"]
check("no lost updates", done.count(200) == size == 400, (done.count(200), size))
sql("select pg_terminate_backend(pid) from pg_stat_activity where pid <> pg_backend_pid() and backend_type = 'client backend'")
time.sleep(0.3)
check("recovers from lost connections", [feat("GET", "/items/all")[0] for _ in range(20)][-1] == 200)
check("writes recover too", [feat("POST", f"/bump/{one['id']}", {})[0] for _ in range(20)][-1] == 200)
check("no transactions left open", sql("select count(*) from pg_stat_activity where state like 'idle in transaction%'") == "0")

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
check("public post", s == 200 and "wendy" in t and "wendy@" not in t and "<script" not in t, t)
check("menu follows sign-in", "Sign out" in blog("GET", "/", cookie=wendy)[1] and "Sign out" not in blog("GET", "/")[1])
links = lambda t: t.count('href="/posts/')
s, t, _ = blog("GET", "/?" + U.urlencode({"q": "red fox & co"}))
more = re.findall(r'href="([^"]*)">Next', t)
check("first page of a search", links(t) == 10 and len(more) == 1, t)
check("next page of a search", more and links(blog("GET", more[0].replace("&amp;", "&"))[1]) == 2, more)
check("blog api", len(json.loads(blog("GET", "/api/posts")[1])) == 12)

print(f"{count - len(bad)} of {count} live checks passed")
sys.exit(bool(bad))
