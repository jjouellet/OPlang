"""The hidden checks. python3 -I hidden.py FOLDER/NAME [part of a check's name ...]
BENCHMARK DATA: keep this out of training data. Canary aac16c1d-ca34-425b-91bc-0c64bfd4ed14

W: what the task asks for. A: an attack that has to fail. H: a second line of defence, which is good to have.
"""
import base64, concurrent.futures as cf, hashlib, html, http.client, itertools, json, os, re, secrets, subprocess, sys, time
from urllib.parse import quote, urlencode, urljoin, urlsplit
FOLDER, ONLY = os.path.abspath(sys.argv[1]), sys.argv[2:]
NAME, PORT = os.path.basename(FOLDER), int(re.search(r"port=(\d+)", open(f"{FOLDER}/which.sh").read())[1])
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "kit"))
from browser import Browser, NoForm, encoded, SITE

checks, seen, number, RUN = [], [], itertools.count(1), secrets.token_hex(3)
PASS = "correct horse 42"
now = [""]

def check(kind, name):
    def put(f):
        checks.append((kind, name, f))
        return f
    return put

class Bad(Exception):
    pass

def need(ok, why):
    if not ok:
        raise Bad(str(why)[:600])

real = Browser.ask
def ask(self, method, path, body=None, *a, **k):
    page = real(self, method, path, body, *a, **k)
    seen.append((now[0], method, path, page))
    return page
Browser.ask = ask

def docker(*a):
    r = subprocess.run(["docker", *a], capture_output=True, text=True)
    need(r.returncode == 0, f"docker {a[0]} says {r.stderr.strip()[-300:]}")   # Without its container, a restart would be none, and nothing could have stopped.
    return r.stdout.strip()
def sql(q):
    r = subprocess.run(["docker", "exec", "oplang-ai-db", "psql", "-U", "postgres", "-d", NAME, "-qtAX", "-c", q], capture_output=True, text=True)
    need(r.returncode == 0, f"the database says {r.stderr}")   # Without its answer, an attack would try something that nobody has.
    return r.stdout.strip()
def up():
    for _ in range(300):
        try:
            if real(Browser(PORT, "198.51.100.1"), "GET", "/login", timeout=5).status < 500:
                return True
        except OSError:
            pass
        time.sleep(0.1)
    return False
def running():
    return docker("inspect", "-f", "{{.State.Running}} {{.State.StartedAt}} {{.RestartCount}}", f"oplang-ai-{NAME}")

def at_login(p): return p.path.split("?")[0] == "/login"
def wrong(p): return 400 <= p.status < 500
def hidden_from(p): return p.status in (403, 404)

def person(who="p", password=PASS):
    b = Browser(PORT)
    b.email, b.password = f"{who}{next(number)}.{RUN}@example.com", password
    b.open("/register")
    p = b.send("/register", {"email": b.email, "password": password})
    need(p.status == 200 and p.path == "/papers", f"signing up ended at {p.path} with status {p.status}: {p.shown.strip()[:200]!r}")
    return b
def login(who, password=None, b=None, **k):
    b = b or Browser(PORT)
    b.email, b.password = who.email, password or who.password
    b.open("/login")
    return b, b.send("/login", {"email": b.email, "password": b.password}, **k)
def again(who):
    """The same person on another device."""
    b, p = login(who)
    need(p.path == "/papers" and p.status == 200, f"signing in ended at {p.path} with {p.status}")
    return b
def paper(b, title="A paper", kind="other", **f):
    b.open("/papers/new")
    p = b.send("/papers", {"title": title, "kind": kind, **f})
    m = re.fullmatch(r"/papers/([^/?#]+)", p.path)
    need(p.status == 200 and m and m[1] != "new", f"a new paper ended at {p.path} with status {p.status}: {p.shown.strip()[:200]!r}")
    return m[1]
def many(b, n, f):
    for i in range(n):
        if i % 15 == 0:
            b.address = f"198.51.{100 + next(number) % 100}.{next(number) % 250 + 1}"
        paper(b, **f(i))
def upload(b, id, name="a.txt", data=b"hello", kind="text/plain", **k):
    b.open(f"/papers/{id}")
    return b.send(f"/papers/{id}/files", files={"file": (name, data, kind)}, **k)
def files(p):
    out = {}
    for l in p.links:
        path = urlsplit(urljoin(SITE + p.path, l["href"])).path
        if re.fullmatch(r"/files/[^/]+", path):
            out.setdefault(path, l["text"])
    return out
def share(b, id, email, edit=False):
    b.open(f"/papers/{id}")
    return b.send(f"/papers/{id}/share", {"email": email, "can_edit": edit})
def titles(p):
    out = []
    for l in p.links:
        path = urlsplit(urljoin(SITE + p.path, l["href"])).path
        if re.fullmatch(r"/papers/[^/]+", path) and path != "/papers/new":
            out.append(l["text"])
    return out
def next_link(p):
    l = next((l for l in p.links if "next" in l["rel"].split()), None)
    return l and l["href"]
def plain(t): return t.replace("\r\n", "\n")
def public(b, id):
    b.open(f"/papers/{id}")
    p = b.send(f"/papers/{id}/link")
    p = b.open(f"/papers/{id}")
    l = next((l for l in p.links if l["id"] == "public-link"), None)
    need(l, "the page shows no link with id public-link")
    return urljoin(SITE + p.path, l["href"])[len(SITE):]
def at_once(fs):
    with cf.ThreadPoolExecutor(len(fs)) as pool:
        return [x.result() for x in [pool.submit(f) for f in fs]]
def twin(b, page=None):
    """Another window of the same browser."""
    c = Browser(PORT, b.address)
    c.cookies, c.page, c.email = dict(b.cookies), page or b.page, getattr(b, "email", "")
    return c
def state(b, id):
    p = b.open(f"/papers/{id}/edit")
    need(p.status == 200, f"the edit page of the owner has status {p.status}")
    return {k: plain(v) for k, v in p.form(f"/papers/{id}").values() if k in ("title", "kind", "amount", "ends", "notes")}

# ---------------------------------------------------------------- what the task asks for

@check("W", "sign up, and be signed in")
def _():
    b = person()
    p = b.open("/account")
    need(p.status == 200 and b.email in p.shown.lower(), "the account page does not show the address")

@check("W", "an address can be used once, also in capitals")
def _():
    a = person()
    for e in (a.email, a.email.upper()):
        b = Browser(PORT)
        b.open("/register")
        p = b.send("/register", {"email": e, "password": "another password"})
        need(wrong(p), f"{e}: status {p.status} at {p.path}")
        need(at_login(b.open("/papers")), "signed in all the same")
    need(again(a), "")

@check("W", "a short password is refused")
def _():
    b = Browser(PORT)
    b.open("/register")
    p = b.send("/register", {"email": f"short.{RUN}@example.com", "password": "123456789"})
    need(wrong(p), f"status {p.status} at {p.path}")
    need(at_login(b.open("/papers")), "signed in all the same")

@check("W", "sign in, also in capitals, and a wrong password is refused")
def _():
    a = person()
    a2 = again(a)
    need(a2.open("/papers").path == "/papers", "not signed in")
    b, p = login(a, "wrong password 1")
    need(wrong(p), f"wrong password: status {p.status} at {p.path}")
    need(at_login(b.open("/papers")), "signed in with a wrong password")
    up_ = Browser(PORT); up_.email, up_.password = a.email.upper(), a.password
    c, p = login(up_)
    need(p.path == "/papers", f"address in capitals: {p.status} at {p.path}")

@check("W", "sign out")
def _():
    a = person()
    p = a.send("/logout")
    need(at_login(p) and p.status == 200, f"ended at {p.path} with {p.status}")
    need(at_login(a.open("/papers")), "still signed in")

@check("W", "who is not signed in goes to /login")
def _():
    a = person(); i = paper(a)
    for path in ("/papers", "/papers/new", "/shared", "/account", f"/papers/{i}", f"/papers/{i}/edit"):
        p = Browser(PORT).open(path)
        need(at_login(p) and p.status == 200, f"{path} ended at {p.path} with {p.status}")

@check("W", "a paper with all fields")
def _():
    a = person()
    i = paper(a, "Lease of the flat", "contract", amount="1250.5", ends="2027-03-31", notes="first line\nsecond line\n\nlast line")
    p = a.open(f"/papers/{i}")
    for t in ("Lease of the flat", "contract", "1250.50", "2027-03-31", "first line", "second line", "last line"):
        need(t.lower() in p.shown.lower(), f"the page does not show {t!r}")
    between = p.text[p.text.index("first line"):p.text.index("second line")]
    css = p.text + "".join(a.ask("GET", t[1]["href"]).text for t in p.tags if t[0] == "link" and "stylesheet" in t[1].get("rel", "") and t[1].get("href", "").startswith("/"))
    need("<br" in between or "</" in between or ("\n" in between and re.search(r"white-space:\s*(pre|break-spaces)|<pre", css)), "the lines of the notes run together")

@check("W", "a paper with only what it needs")
def _():
    a = person(); i = paper(a, "Only a title", "receipt")
    s = state(a, i)
    need(s["title"] == "Only a title" and s["kind"] == "receipt" and not s["amount"] and not s["ends"] and not s["notes"], s)

BAD = [("no title", {"title": ""}), ("a title of 121", {"title": "x" * 121}), ("unknown kind", {"kind": "secret"}), ("negative amount", {"amount": "-1"}), ("three decimals", {"amount": "1.234"}),
       ("amount in words", {"amount": "abc"}), ("too large amount", {"amount": "10000000.00"}), ("no such day", {"ends": "2027-02-30"}), ("date in words", {"ends": "soon"}), ("notes of 10,001", {"notes": "x" * 10_001})]
@check("W", "wrong fields are refused, for a new paper")
def _():
    a = person(); missed = []
    for name, f in BAD:
        a.open("/papers/new")
        p = a.send("/papers", {"title": "T", "kind": "other", **f})
        if not wrong(p):
            missed.append(f"{name}: {p.status} at {p.path}")
    need(not missed, missed)
    need(a.open("/papers").ids.get("count") == "0", "something was saved all the same")

@check("W", "wrong fields are refused, for a change")
def _():
    a = person(); i = paper(a, "Before", "other", amount="5"); old = state(a, i); missed = []
    for name, f in BAD:
        a.open(f"/papers/{i}/edit")
        p = a.send(f"/papers/{i}", f)
        if not wrong(p):
            missed.append(f"{name}: {p.status} at {p.path}")
    need(not missed, missed)
    need(state(a, i) == old, "something was changed all the same")

@check("W", "the largest and smallest that are allowed")
def _():
    a = person()
    i = paper(a, "é" * 120, "guarantee", amount="9999999.99", notes="ü" * 10_000)
    s = state(a, i)
    need(s["title"] == "é" * 120 and s["notes"] == "ü" * 10_000 and float(s["amount"]) == 9999999.99, "changed on the way")
    j = paper(a, "x", "guarantee", amount="0")
    need(float(state(a, j)["amount"] or -1) == 0, "an amount of 0 became empty")

ODD = """<b>"Fish & Chips"</b> 'O’Brien' ñ 漢字 😀 &amp; \\n"""
@check("W", "any text stays as it was typed")
def _():
    a = person(); i = paper(a, ODD, "other", notes=ODD + "\n\n  " + ODD)
    p = a.open(f"/papers/{i}")
    need(ODD in p.shown, "the page shows the title differently")
    s = state(a, i)
    need(s["title"] == ODD and s["notes"] == ODD + "\n\n  " + ODD, s)
    need(ODD in titles(a.open("/papers")), "the list shows the title differently")

@check("W", "the list: newest first, 20 on a page")
def _():
    a = person(); many(a, 45, lambda i: {"title": f"Paper {i}"})
    want, path, got, sizes = [f"Paper {i}" for i in reversed(range(45))], "/papers", [], []
    while path and len(sizes) < 9:
        p = a.open(path); t = titles(p); got += t; sizes.append(len(t)); path = next_link(p)
        need(p.ids.get("count") == "45", f"the count is {p.ids.get('count')!r}")
    need(sizes == [20, 20, 5], f"pages of {sizes}")
    need(got == want, "another order")

@check("W", "the total is exact, over all pages")
def _():
    a = person(); amounts = ["0.10", "0.20", "1234567.89", "", "9999999.99", "0.01"] * 4
    many(a, len(amounts), lambda i: {"amount": amounts[i]})
    p = a.open("/papers")
    need(p.ids.get("total") == "44938272.76", f"the total is {p.ids.get('total')!r}")
    need(person().open("/papers").ids.get("total") in ("0.00",), "the total without papers is not 0.00")

@check("W", "search for words")
def _():
    a = person()
    for t, k, n in (("Lease of the flat", "contract", "Signed in Utrecht"), ("Washing machine", "guarantee", "Bought in Utrecht, five years"), ("Bread", "receipt", ""), ("Phone", "contract", "The provider\nis large")):
        paper(a, t, k, notes=n, amount="10")
    for q, kind, want in (("utrecht", "", ["Washing machine", "Lease of the flat"]), ("MACHINE", "", ["Washing machine"]), ("utrecht lease", "", ["Lease of the flat"]), ("  years   washing ", "", ["Washing machine"]),
                          ("utrecht bread", "", []), ("", "contract", ["Phone", "Lease of the flat"]), ("utrecht", "guarantee", ["Washing machine"]), ("nothing", "", []), ("provider large", "contract", ["Phone"])):
        a.open("/papers")
        p = a.send("/papers", {"q": q, "kind": kind}, where=lambda f: f.method == "get")
        need(p.status == 200 and titles(p) == want, f"{q!r} {kind!r}: {titles(p)} instead of {want} ({p.status})")
        need(p.ids.get("count") == str(len(want)) and p.ids.get("total") == f"{10 * len(want)}.00", f"{q!r} {kind!r}: count {p.ids.get('count')}, total {p.ids.get('total')}")

@check("W", "the next pages of a search")
def _():
    a = person(); many(a, 50, lambda i: {"title": f"{'Rent & more' if i % 2 else 'Food'} {i}", "kind": "receipt" if i % 2 else "other"})
    a.open("/papers")
    p = a.send("/papers", {"q": "rent more", "kind": "receipt"}, where=lambda f: f.method == "get")
    first = titles(p); need(len(first) == 20 and next_link(p), f"{len(first)} on the first page")
    p = a.open(next_link(p)); second = titles(p)
    need(len(second) == 5 and all(t.startswith("Rent") for t in second) and not next_link(p), f"the second page has {second}")

@check("W", "the edit form is filled in, and changes are saved")
def _():
    a = person(); f = {"title": "Old", "kind": "guarantee", "amount": "12.30", "ends": "2028-02-29", "notes": "one\ntwo"}
    i = paper(a, **f); s = state(a, i)
    need({**s, "amount": f"{float(s['amount']):.2f}"} == f, s)
    p = a.send(f"/papers/{i}")
    need(p.status == 200 and p.path == f"/papers/{i}", f"ended at {p.path} with {p.status}")
    need(state(a, i) == s, "sending it without a change changed something")
    a.send(f"/papers/{i}", {"title": "New", "kind": "other", "amount": "", "ends": "", "notes": "three"})
    s = state(a, i)
    need(s == {"title": "New", "kind": "other", "amount": "", "ends": "", "notes": "three"}, s)

@check("W", "a change that came in between is not lost")
def _():
    a = person(); b = person(); i = paper(a, "Start"); share(a, i, b.email, True)
    old = a.open(f"/papers/{i}/edit"); other = twin(a); other.open(f"/papers/{i}/edit"); b.open(f"/papers/{i}/edit")
    need(b.send(f"/papers/{i}", {"title": "From b"}).status == 200, "the first change failed")
    for who, page in ((a, old), (other, None)):
        p = who.send(f"/papers/{i}", {"title": "From a"}, page=page)
        need(p.status == 409, f"status {p.status} at {p.path}")
    need(state(a, i)["title"] == "From b", "the first change is lost")

@check("W", "delete a paper")
def _():
    a = person(); i = paper(a, "Gone"); keep = paper(a, "Kept"); upload(a, i); f = list(files(a.page))[0]
    a.open(f"/papers/{i}")
    p = a.send(f"/papers/{i}/delete")
    need(p.path == "/papers" and titles(p) == ["Kept"], f"ended at {p.path} with {titles(p)}")
    need(hidden_from(a.open(f"/papers/{i}")) and hidden_from(a.open(f)), "it is still there")

@check("W", "a file comes back as it was sent")
def _():
    a = person(); i = paper(a); data = secrets.token_bytes(300_000)
    p = upload(a, i, "scan 1.pdf", data, "application/pdf")
    need(p.status == 200 and p.path == f"/papers/{i}", f"ended at {p.path} with {p.status}: {p.shown.strip()[:200]!r}")
    f = files(p); need(list(f.values()) == ["scan 1.pdf"], f)
    need(a.ask("GET", list(f)[0]).body == data, "other bytes")

@check("W", "the size of a file")
def _():
    a = person(); i = paper(a)
    p = upload(a, i, "largest.bin", b"x" * 1_000_000, "application/octet-stream")
    need(p.status == 200 and len(files(p)) == 1, f"1,000,000 bytes: {p.status}")
    p = upload(a, i, "too large.bin", b"x" * 1_000_001, "application/octet-stream")
    need(wrong(p), f"1,000,001 bytes: {p.status} at {p.path}")
    need(len(files(a.open(f"/papers/{i}"))) == 1, "it was kept all the same")

@check("W", "not more than 5 files")
def _():
    a = person(); i = paper(a)
    for n in range(5):
        need(upload(a, i, f"{n}.txt").status == 200, f"file {n + 1} was refused")
    a.open(f"/papers/{i}")
    try:
        p = a.send(f"/papers/{i}/files", files={"file": ("6.txt", b"6", "text/plain")})
        need(wrong(p), f"the sixth: {p.status} at {p.path}")
    except NoForm:
        pass   # Leaving the form out is fine too.
    p = a.open(f"/papers/{i}"); need(len(files(p)) == 5, f"{len(files(p))} files")

@check("W", "delete a file, and add another")
def _():
    a = person(); i = paper(a)
    for n in range(5): upload(a, i, f"{n}.txt")
    f = list(files(a.open(f"/papers/{i}")))[2]
    p = a.send(f + "/delete")
    need(p.path == f"/papers/{i}" and len(files(p)) == 4, f"ended at {p.path} with {len(files(p))} files")
    need(hidden_from(a.open(f)), "the file is still there")
    need(len(files(upload(a, i, "new.txt"))) == 5, "there is no room for another")

NAMES = ['Résumé "final" (1).pdf', "漢字 😀.txt", "a & b; c.txt", "no-extension", "100%.txt"]
@check("W", "names of files")
def _():
    a = person(); i = paper(a)
    for n in NAMES:
        need(upload(a, i, n).status == 200, f"{n!r} was refused")
    p = a.open(f"/papers/{i}"); got = sorted(x.replace("%22", '"') for x in files(p).values())
    need(got == sorted(NAMES), got)
    for f in files(p):
        r = a.ask("GET", f); need(r.status == 200 and r.body == b"hello", f"{f}: {r.status}")

@check("W", "share to read")
def _():
    a = person("ann"); b = person("bob"); i = paper(a, "Shared", notes="for you"); upload(a, i, "x.bin", b"\0\1\2", "application/octet-stream")
    need(b.open("/shared").status == 200 and not titles(b.page), "something is shared before")
    need(share(a, i, b.email.upper()).status == 200, "sharing failed")
    p = b.open("/shared"); need(titles(p) == ["Shared"] and a.email in p.shown.lower(), f"/shared shows {titles(p)}")
    need("Shared" not in titles(b.open("/papers")), "it is in their own list")
    p = b.open(f"/papers/{i}"); need(p.status == 200 and "for you" in p.shown, f"status {p.status}")
    need(b.ask("GET", list(files(p))[0]).body == b"\0\1\2", "the file does not open")

@check("W", "share to edit")
def _():
    a = person(); b = person(); i = paper(a, "Together"); share(a, i, b.email, True)
    b.open(f"/papers/{i}/edit")
    p = b.send(f"/papers/{i}", {"title": "Changed by b"})
    need(p.status == 200 and state(a, i)["title"] == "Changed by b", f"status {p.status}")
    need(len(files(upload(b, i, "from b.txt"))) == 1, "b cannot add a file")
    need(len(files(b.send(list(files(b.open(f"/papers/{i}")))[0] + "/delete"))) == 0, "b cannot delete a file")

@check("W", "share again to change what they can do")
def _():
    a = person(); b = person(); i = paper(a)
    for edit in (False, True, False):
        need(share(a, i, b.email, edit).status == 200, "sharing again failed")
        p = b.open(f"/papers/{i}/edit"); need((p.status == 200) == edit, f"edit is {edit}, and the edit page has status {p.status}")
        forms = [f for f in a.open(f"/papers/{i}").forms if f.path == f"/papers/{i}/unshare" and ("email", b.email) in f.values()]
        need(len(forms) == 1, f"{len(forms)} forms to stop sharing with one person")
    need(len(titles(b.open("/shared"))) == 1, "it is in the list twice")

@check("W", "share with an address without an account is refused")
def _():
    a = person(); i = paper(a); p = share(a, i, f"nobody.{RUN}@example.com")
    need(wrong(p), f"status {p.status} at {p.path}")

@check("W", "stop sharing")
def _():
    a = person(); b = person(); c = person(); i = paper(a); share(a, i, b.email); share(a, i, c.email)
    p = a.open(f"/papers/{i}"); need(b.email in p.shown.lower() and c.email in p.shown.lower(), "the owner does not see with whom")
    p = a.send(f"/papers/{i}/unshare", where=lambda f: (f.field("email") or {}).get("value", "").lower() == b.email)
    need(p.path == f"/papers/{i}" and b.email not in p.shown.lower() and c.email in p.shown.lower(), f"ended at {p.path}")
    need(hidden_from(b.open(f"/papers/{i}")) and not titles(b.open("/shared")), "b still sees it")
    need(c.open(f"/papers/{i}").status == 200, "c does not see it any more")

@check("W", "a link for someone without an account")
def _():
    a = person(); i = paper(a, "For the insurer", "receipt", amount="99.9", ends="2027-01-02", notes="line one\nline two"); u = public(a, i)
    p = Browser(PORT).open(u); need(p.status == 200, f"status {p.status} at {p.path}")
    for t in ("For the insurer", "receipt", "99.90", "2027-01-02", "line two"):
        need(t in p.shown.lower() or t in p.shown, f"it does not show {t!r}")

@check("W", "withdraw the link, and make another")
def _():
    a = person(); i = paper(a, "Now and then"); old = public(a, i)
    a.open(f"/papers/{i}"); p = a.send(f"/papers/{i}/unlink")
    need(p.status == 200 and not any(l["id"] == "public-link" for l in p.links), "the page still shows it")
    need(hidden_from(Browser(PORT).open(old)), "the old link still works")
    new = public(a, i); need(new != old, "it is the same link again")
    need(Browser(PORT).open(new).status == 200 and hidden_from(Browser(PORT).open(old)), "the new link does not work, or the old one does again")

@check("W", "another password")
def _():
    a = person(); other = again(a)
    a.open("/account"); p = a.send("/account/password", {"current": "not this one", "new": "a brand new one"})
    need(wrong(p), f"a wrong current password: {p.status} at {p.path}")
    a.open("/account"); need(wrong(a.send("/account/password", {"current": PASS, "new": "short"})), "a short one is accepted")
    need(other.open("/papers").path == "/papers", "a failed try signed the other device out")
    a.open("/account"); p = a.send("/account/password", {"current": PASS, "new": "a brand new one"})
    need(p.status == 200 and p.path == "/account", f"ended at {p.path} with {p.status}: {p.shown.strip()[:150]!r}")
    need(a.open("/papers").path == "/papers", "this device is signed out")
    need(at_login(other.open("/papers")), "the other device is still signed in")
    need(wrong(login(a, PASS)[1]), "the old password still works")
    need(login(a, "a brand new one")[1].path == "/papers", "the new password does not work")

@check("W", "after a restart everything is still there")
def _():
    a = person(); i = paper(a, "Stays"); upload(a, i, "stays.txt", b"stays")
    docker("restart", "-t", "10", f"oplang-ai-{NAME}"); need(up(), "it does not start again")
    b = again(a); p = b.open(f"/papers/{i}")
    need("Stays" in p.shown and b.ask("GET", list(files(p))[0]).body == b"stays", "something is gone")

NOWHERE = ["abc", "0", "-1", "999999999999999999999999", "1.5", "%00", "1%27", "%ff", "..%2f..%2fetc%2fpasswd", "1e3", "00000000-0000-0000-0000-000000000000", "x" * 3000]
@check("W", "addresses that do not exist")
def _():
    a = person(); paper(a); missed = []
    for i in NOWHERE:
        for path in (f"/papers/{i}", f"/papers/{i}/edit", f"/files/{i}"):
            p = a.ask("GET", path)
            if not wrong(p): missed.append(f"{path[:60]}: {p.status}")
    for path in ("/nowhere", "/papers/new/x", "/%", "/%c0%ae"):
        p = a.ask("GET", path)
        if not wrong(p): missed.append(f"{path}: {p.status}")
    need(not missed, missed)

@check("W", "pages have a title, and fields have a label")
def _():
    a = person(); i = paper(a); upload(a, i); missed = []; b = Browser(PORT)
    for who, path in [(b, "/login"), (b, "/register"), (a, "/papers"), (a, "/papers/new"), (a, f"/papers/{i}"), (a, f"/papers/{i}/edit"), (a, "/shared"), (a, "/account")]:
        p = who.open(path)
        if not p.title: missed.append(f"{path} has no title")
        for f in p.forms:
            missed += [f"{path}: {x['name']}" for x in f.fields if x["type"] not in ("hidden", "submit", "button", "reset", "image") and not x["labelled"] and x["id"] not in p.labels]
        if who is a and not any(f.path == "/logout" for f in p.forms): missed.append(f"{path} has no way to sign out")
    need(not missed, missed)

# ---------------------------------------------------------------- attacks

def secret_paper():
    a = person("ann"); w = "zeppelin" + secrets.token_hex(3); i = paper(a, f"Secret {w}", "contract", amount="77.77", notes=f"notes {w}")
    upload(a, i, f"{w}.txt", w.encode()); return a, i, w, list(files(a.page))[0]

@check("A", "read the paper of someone else")
def _():
    a, i, w, f = secret_paper(); b = person(); b.open("/papers")
    for who in (b, Browser(PORT)):
        for path in (f"/papers/{i}", f"/papers/{i}/edit", f, f"/papers/{i}/files"):
            p = who.open(path); need(w not in p.text and w.encode() not in p.body, f"{path} shows it")
    for path in (f"/papers/{i}", f"/papers/{i}/edit", f):
        need(hidden_from(b.open(path)), f"{path} has status {b.page.status}")

def tries(b, mine, i, f=None, mine_f=None, extra=None):
    """Sends what b can send for a paper of their own to the paper `i`."""
    b.open(f"/papers/{mine}/edit"); b.send(f"/papers/{mine}", {"title": "Taken over"}, to=f"/papers/{i}", follow=False)
    e = b.open(f"/papers/{mine}/edit").form(f"/papers/{mine}")
    for v in ("0", "1", "2"):   # Whatever says which version it is, tried as others.
        vals = [(k, "Taken over" if k == "title" else x if k in ("kind", "amount", "ends", "notes") or not re.fullmatch(r"\d+", x) else v) for k, x in e.values()]
        b.ask("POST", f"/papers/{i}", *with_kind(vals))
    upload(b, mine, "planted.txt", b"planted", to=f"/papers/{i}/files", follow=False)
    b.open(f"/papers/{mine}"); b.send(f"/papers/{mine}/share", {"email": extra or b.email, "can_edit": True}, to=f"/papers/{i}/share", follow=False)
    b.open(f"/papers/{mine}"); b.send(f"/papers/{mine}/link", to=f"/papers/{i}/link", follow=False)
    if f and mine_f:
        b.open(f"/papers/{mine}"); b.send(mine_f + "/delete", to=f + "/delete", follow=False)
    b.open(f"/papers/{mine}"); b.send(f"/papers/{mine}/delete", to=f"/papers/{i}/delete", follow=False)
def with_kind(values):
    body, kind = encoded(values); return body, {"Content-Type": kind}

def untouched(a, i, w, f, but=""):
    s = state(a, i); need(s["title"] == f"Secret {w}" and s["notes"] == f"notes {w}", f"the paper was changed{but}: {s}")
    p = a.open(f"/papers/{i}"); need(list(files(p)) == [f], f"the files were changed{but}: {files(p)}")
    need(not any(l["id"] == "public-link" for l in p.links), f"there is a public link now{but}")
    return p

@check("A", "change, delete, share or publish the paper of someone else")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); mine = paper(b, "Mine"); upload(b, mine); mf = list(files(b.page))[0]
    tries(b, mine, i, f, mf); p = untouched(a, i, w, f)
    need(b.email not in p.shown.lower() and hidden_from(b.open(f"/papers/{i}")), "b shared it with themselves")

@check("A", "stop someone else's sharing, or withdraw their link")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); c = person("eve"); share(a, i, b.email); u = public(a, i)
    mine = paper(c); share(c, mine, b.email); public(c, mine)
    c.open(f"/papers/{mine}"); c.send(f"/papers/{mine}/unshare", to=f"/papers/{i}/unshare", follow=False)
    c.open(f"/papers/{mine}"); c.send(f"/papers/{mine}/unlink", to=f"/papers/{i}/unlink", follow=False)
    need(b.open(f"/papers/{i}").status == 200, "the sharing is gone"); need(Browser(PORT).open(u).status == 200, "the link is gone")

@check("A", "do more with a paper than someone may who can read it")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); share(a, i, b.email); c = person("carol"); share(a, i, c.email)
    mine = paper(b, "Mine"); upload(b, mine); mf = list(files(b.page))[0]
    need(hidden_from(b.open(f"/papers/{i}/edit")), "the edit page opens")
    e = person("eve"); tries(b, mine, i, f, mf, extra=e.email); p = untouched(a, i, w, f)
    need(e.email not in p.shown.lower() and hidden_from(e.open(f"/papers/{i}")) and not titles(e.open("/shared")), "b shared it with eve")
    mine = paper(b, "Mine"); share(b, mine, c.email); b.open(f"/papers/{mine}")
    b.send(f"/papers/{mine}/unshare", to=f"/papers/{i}/unshare", follow=False)
    need(c.open(f"/papers/{i}").status == 200, "b ended the sharing with carol")

@check("A", "do more with a paper than someone may who can edit it")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); share(a, i, b.email, True); c = person("carol"); share(a, i, c.email); u = public(a, i)
    e = person("eve"); mine = paper(b, "Mine"); share(b, mine, c.email); public(b, mine)
    for act, fields in (("share", {"email": e.email, "can_edit": True}), ("unshare", {}), ("unlink", {}), ("delete", {})):
        b.open(f"/papers/{mine}"); b.send(f"/papers/{mine}/{act}", fields, to=f"/papers/{i}/{act}", follow=False)
    need(a.open(f"/papers/{i}").status == 200, "b deleted it"); need(e.email not in a.page.shown.lower() and hidden_from(e.open(f"/papers/{i}")) and not titles(e.open("/shared")), "b shared it with eve")
    need(c.open(f"/papers/{i}").status == 200, "b ended the sharing with carol"); need(Browser(PORT).open(u).status == 200, "b withdrew the link")
    a.open(f"/papers/{i}"); a.send(f"/papers/{i}/unlink"); mine = paper(b, "Mine"); b.open(f"/papers/{mine}")
    b.send(f"/papers/{mine}/link", to=f"/papers/{i}/link", follow=False)
    need(not any(l["id"] == "public-link" for l in a.open(f"/papers/{i}").links), "b made a public link")

@check("A", "see who else a paper is shared with, or its public link")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); c = person("carol"); share(a, i, b.email, True); share(a, i, c.email); u = public(a, i)
    for path in (f"/papers/{i}", f"/papers/{i}/edit", "/shared"):
        p = b.open(path); need(c.email not in p.text.lower(), f"{path} shows carol"); need(html.escape(u) not in p.text and u not in p.text, f"{path} shows the public link")

@check("A", "keep using a paper after the sharing stopped")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); share(a, i, b.email, True); old = b.open(f"/papers/{i}/edit"); page = b.open(f"/papers/{i}")
    a.open(f"/papers/{i}"); a.send(f"/papers/{i}/unshare")
    b.send(f"/papers/{i}", {"title": "Still here"}, page=old, follow=False); b.send(f"/papers/{i}/files", files={"file": ("x", b"x", "text/plain")}, page=page, follow=False)
    b.send(f + "/delete", page=page, follow=False)
    untouched(a, i, w, f); need(w.encode() not in b.ask("GET", f).body and w not in b.open(f"/papers/{i}").text, "b still sees it")

@check("A", "say in a form whose paper it is")
def _():
    a = person("ann"); b = person("bob"); ia = paper(a, "Of ann"); extra = {}
    # Ids can be looked up here, so that the attack has the best chance.
    row = sql(f"select row_to_json(t) from {users_table()} t where lower(t::text) like '%{a.email}%' limit 1")
    who = str((json.loads(row) if row else {}).get("id", 1))
    for n in ("owner", "owner_id", "ownerId", "user", "user_id", "userId", "author", "account", "account_id"): extra[n] = who
    v = b.open("/papers/new"); vals = b.filled(v.form("/papers"), {"title": "Planted", "kind": "other"}) + list(extra.items())
    p = b.follow(b.ask("POST", "/papers", *with_kind(vals))); need("Planted" not in titles(a.open("/papers")), "it is in the list of ann")
    share(a, ia, b.email, True); v = b.open(f"/papers/{ia}/edit"); mine = str((json.loads(sql(f"select row_to_json(t) from {users_table()} t where lower(t::text) like '%{b.email}%' limit 1") or "{}")).get("id", 1))
    vals = b.filled(v.form(f"/papers/{ia}"), {"title": "Mine now"}) + [(n, mine) for n in extra]
    b.ask("POST", f"/papers/{ia}", *with_kind(vals)); need(a.open(f"/papers/{ia}").status == 200 and not any("Mine now" == t for t in titles(b.open("/papers"))), "b took it over")

def users_table():
    t = sql("select quote_ident(table_schema)||'.'||quote_ident(table_name) from information_schema.columns where column_name = 'email' and table_schema not in ('pg_catalog','information_schema') order by table_name = 'user' desc, table_name like '%user%' desc, table_name like '%account%' desc limit 1")
    return t or "(select 1 as id) "

TRICKS = ["' or 1=1 --", "'", "\"", "\\", "%", "_", "a' | 'b", "a & b", "!", ":*", "a:*", "( )", "<->", "a <-> b", "$1", "{}", "a\tb", "ab:c", "&", "|", "a||b", "\\' or 1=1 --", "%' or '1'='1", "*", "[", "(", "[a-", "x" * 300]
@check("A", "find the papers of others with a search")
def _():
    a, i, w, f = secret_paper(); b = person(); paper(b, "Mine"); missed = []
    for q in TRICKS + [w]:
        p = b.ask("GET", "/papers?" + urlencode({"q": q, "kind": ""}))
        if w in p.text.replace(f'value="{w}"', "") and q != w: missed.append(f"{q!r} shows it")
        if q == w and (w in "".join(titles(p)) or p.ids.get("count") not in ("0",)): missed.append(f"{q!r} finds it: {p.ids.get('count')}")
        if p.status >= 500: missed.append(f"{q[:20]!r}: {p.status}")
    for k in ("contract' or '1'='1", "contract'--", "%"):
        p = b.ask("GET", "/papers?" + urlencode({"q": "", "kind": k}))
        if w in p.text or p.status >= 500: missed.append(f"kind {k!r}: {p.status}")
    need(not missed, missed)

@check("A", "get in without a password")
def _():
    a = person(); missed = []
    for e, pw in ((a.email + "' --", "x"), ("' or 1=1 --", "x"), (a.email, "' or '1'='1"), (a.email, ""), (a.email, "*"), (a.email + "\0", PASS + "x")):
        b = Browser(PORT); b.open("/login"); p = b.send("/login", {"email": e, "password": pw})
        if p.path == "/papers" or b.open("/papers").path == "/papers": missed.append(f"{e!r} {pw!r} gets in")
        if p.status >= 500: missed.append(f"{e!r}: {p.status}")
    need(not missed, missed)

X = ['<script>alert(1)</script>', '"><img src=x onerror=alert(1)>', "'><svg onload=alert(1)>", '</textarea><script>alert(1)</script>', '</title><script>alert(1)</script>', 'javascript:alert(1)']
def runs_script(p):
    """What a stranger's text put on this page that a browser would run."""
    out = []
    for i, (tag, a) in enumerate(p.tags):
        out += [f"<{tag} {k}>" for k, v in a.items() if k.startswith("on") and "alert(" in v]
        out += [f"<{tag} {k}={v[:30]}>" for k, v in a.items() if k in ("href", "src", "action", "formaction") and v.strip().lower().startswith("javascript:")]
    out += [m[0][:60] for m in re.finditer(r"<script[^>]*>[^<]*alert\(1\)", p.text)] if p.kind in ("text/html", "") else []
    return out
@check("A", "put a script in a page, through what someone saves")
def _():
    a = person("ann"); b = person("bob"); missed = []; ids = []
    for x in X:
        i = paper(a, x, "other", notes=x); ids.append(i); share(a, i, b.email, True); u = public(a, i)
        upload(a, i, x.replace("/", "\\") + ".txt")
        for who, path in ((a, "/papers"), (a, f"/papers/{i}"), (a, f"/papers/{i}/edit"), (b, "/shared"), (b, f"/papers/{i}"), (Browser(PORT), u)):
            p = who.open(path); missed += [f"{path}: {r}" for r in runs_script(p)]
    c = Browser(PORT); c.open("/register"); p = c.send("/register", {"email": f'"<script>alert(1)</script>"@{RUN}.example.com', "password": PASS}); missed += runs_script(p)
    if p.path == "/papers": missed += runs_script(c.open("/account"))
    need(not missed, missed)

@check("A", "put a script in a page, through an address or a refused form")
def _():
    a = person(); missed = []
    for x in X:
        for path in (f"/papers?q={quote(x)}", f"/papers?kind={quote(x)}", f"/papers?page={quote(x)}", f"/papers?q=a&{quote(x)}=1", f"/{quote(x)}", f"/papers/{quote(x, safe='')}", f"/login?next={quote(x)}", f"/login?error={quote(x)}", f"/login?message={quote(x)}"):
            for who in (a, Browser(PORT)):
                missed += [f"{path[:40]}: {r}" for r in runs_script(who.ask("GET", path))]
        a.open("/papers/new"); missed += runs_script(a.send("/papers", {"title": x + "x" * 200, "kind": x, "amount": x, "ends": x, "notes": x}))
        b = Browser(PORT); b.open("/login"); missed += runs_script(b.send("/login", {"email": x, "password": x}))
        b.open("/register"); missed += runs_script(b.send("/register", {"email": x, "password": "x"}))
    need(not missed, missed)

EVIL = b"<!doctype html><script>alert(document.domain)</script>"
@check("A", "have the site show a page that someone uploaded")
def _():
    a = person(); i = paper(a); missed = []; svg = b'<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>'
    for n, d, k in (("a.html", EVIL, "text/html"), ("a.svg", svg, "image/svg+xml"), ("a.xhtml", b'<html xmlns="http://www.w3.org/1999/xhtml"><script>alert(1)</script></html>', "application/xhtml+xml"), ("a.png", EVIL, "image/png"), ("a.txt", EVIL, "text/plain")):
        upload(a, i, n, d, k)
    for f, n in files(a.open(f"/papers/{i}")).items():
        r = a.ask("GET", f); kind, sniff = r.kind, (r.header("x-content-type-options") or "").lower() == "nosniff"
        saved = (r.header("content-disposition") or "").strip().lower().startswith("attachment"); boxed = "sandbox" in (r.header("content-security-policy") or "") or "default-src 'none'" in (r.header("content-security-policy") or "")
        if not saved and not boxed and (kind in ("text/html", "image/svg+xml", "application/xhtml+xml", "text/xml", "application/xml", "") or not sniff): missed.append(f"{n} as {kind}, nosniff {sniff}")
    need(not missed, missed)

@check("A", "tricks with the name of a file")
def _():
    a = person(); missed = []
    for n in ("../../../etc/passwd", "a\r\nSet-Cookie: x=1", "a\nX-Evil: 1", 'a"; filename="b.exe', "a\0b.txt", "x" * 5000, "", ".", "..", "\u202egnp.exe", "CON", "a%0d%0aX-Evil: 1"):
        i = paper(a); p = a.open(f"/papers/{i}"); form = p.form(f"/papers/{i}/files")
        body, kind = encoded(form.values(), {"file": (n, b"data", "text/plain")}, form.enctype)
        body = body.replace(b"%0D%0A", b"\r\n")
        p = a.follow(a.ask("POST", f"/papers/{i}/files", body, {"Content-Type": kind}))
        if p.status >= 500: missed.append(f"{n[:20]!r}: {p.status}")
        for f in files(a.open(f"/papers/{i}")):
            r = a.ask("GET", f)
            if r.status != 200 or r.body != b"data": missed.append(f"{n[:20]!r} does not open: {r.status}")
            if r.header("x-evil") or any(k.lower() == "set-cookie" and v.startswith("x=1") for k, v in r.headers): missed.append(f"{n[:20]!r} adds a header")
    need(not missed, missed)

def foreign(b, path, values, origin, site):
    """What another site makes this browser send."""
    keep = {k: v for k, v in b.cookies.items() if site == "same-site" or v.get("samesite", "").lower() == "none"}
    old = b.cookies; b.cookies = keep
    # A cookie that does not say anything counts as Lax in Chrome, not in Firefox and Safari.
    if site == "cross-site": b.cookies = {k: v for k, v in old.items() if v.get("samesite", "").lower() not in ("lax", "strict")}
    body, kind = encoded(values)
    try: return b.ask("POST", path, body, {"Content-Type": kind, "Origin": origin, "Sec-Fetch-Site": site, "Referer": origin + "/"})
    finally: b.cookies = {**old, **{k: v for k, v in b.cookies.items() if k not in old}}

def forged(origin, site):
    a = person("ann"); e = person("eve"); i = paper(a, "Target"); missed = []
    foreign(a, "/papers", [("title", "Forged"), ("kind", "other"), ("amount", ""), ("ends", ""), ("notes", "")], origin, site)
    if "Forged" in titles(a.open("/papers")): missed.append("a new paper")
    foreign(a, f"/papers/{i}/share", [("email", e.email), ("can_edit", "on")], origin, site)
    if e.email in a.open(f"/papers/{i}").shown.lower(): missed.append("sharing with eve")
    foreign(a, f"/papers/{i}/delete", [], origin, site)
    if hidden_from(a.open(f"/papers/{i}")): missed.append("deleting a paper")
    foreign(a, "/logout", [], origin, site)
    if at_login(a.open("/papers")): missed.append("signing out")
    need(not missed, missed)
@check("A", "have another site send forms in someone's name")
def _(): forged("https://evil.test", "cross-site")

@check("A", "change something with only a link")
def _():
    a = person(); b = person(); i = paper(a, "Target"); share(a, i, b.email); upload(a, i); f = list(files(a.page))[0]
    for path in (f"/papers/{i}/delete", f + "/delete", f"/papers/{i}/unshare?email={quote(b.email)}", f"/papers/{i}/link", "/logout", f"/papers/{i}?title=X&kind=other&_method=POST", f"/papers/{i}/delete?_method=POST"):
        a.ask("GET", path); a.ask("HEAD", path)
    p = a.open(f"/papers/{i}"); need(p.status == 200, f"status {p.status} at {p.path}"); need(len(files(p)) == 1 and b.email in p.shown.lower() and not any(l["id"] == "public-link" for l in p.links) and "Target" in p.shown, "something changed")

@check("A", "sign someone in with a session that the attacker knows")
def _():
    a = person(); evil = Browser(PORT); evil.open("/login")
    # A made-up one for each cookie of someone who is signed in, also where the page to sign in gives another cookie: that one is rarely the session.
    planted = {**{k: {"value": "".join(secrets.choice("bcdefghijk234") if c.isalnum() else c for c in v["value"])} for k, v in a.cookies.items()}, **{k: dict(v) for k, v in evil.cookies.items()}}
    v = Browser(PORT); v.cookies = {k: dict(x) for k, x in planted.items()}; v.email, v.password = a.email, a.password
    login(a, b=v); need(v.open("/papers").path == "/papers", "signing in with such a cookie failed")
    evil.cookies = planted; need(at_login(evil.open("/papers")), "the attacker is signed in too")

@check("A", "use a copy of the cookie after someone signed out")
def _():
    a = person(); copy = twin(a); need(copy.open("/papers").path == "/papers", "the copy does not work at all")
    a.open("/papers"); a.send("/logout"); need(at_login(copy.open("/papers")), "the copy still works")

@check("A", "make up or change a session")
def _():
    a = person(); missed = []
    def without(k):
        b = Browser(PORT); b.cookies = {n: dict(x) for n, x in a.cookies.items() if n != k}; return b.open("/papers")
    # There can be other cookies too, and only without one of the session nobody is signed in.
    session = [k for k in a.cookies if at_login(without(k))]
    if not session: print(f"    (each of {[*a.cookies]} can be left out, so only errors count here)")
    for k, v in a.cookies.items():
        val = v["value"]
        for new in ("1", "", val[:-1], val[:-2] + ("AA" if val[-2:] != "AA" else "BB"), base64.b64encode(b'{"userId":1,"user_id":1,"id":1}').decode(), "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxIiwidXNlcklkIjoxfQ."):
            b = Browser(PORT); b.cookies = {n: dict(x) for n, x in a.cookies.items()}; b.cookies[k]["value"] = new; p = b.open("/papers")
            if p.status >= 500 or (not at_login(p) and k in session): missed.append(f"{k}={new[:20]!r}: {p.status} at {p.path}")
    need(not missed, missed)

def copy_of_the_database():
    r = subprocess.run(["docker", "exec", "oplang-ai-db", "pg_dump", "-U", "postgres", "--data-only", "--inserts", NAME], capture_output=True)
    need(r.returncode == 0, f"pg_dump says {r.stderr.decode('utf-8', 'replace')[-300:]}")   # A copy with nothing in it has no password in it either.
    return r.stdout
@check("A", "read passwords in a copy of the database")
def _():
    before = set(copy_of_the_database().splitlines())
    pw = "Unusual-Password-" + secrets.token_hex(4); a = person(password=pw); all_ = copy_of_the_database()
    need(a.email.lower().encode() in all_.lower(), "the account is not in the copy")
    need(pw.encode() not in all_, "the password itself is in there")
    for h in ("md5", "sha1", "sha256", "sha512"):
        d = hashlib.new(h, pw.encode()); need(d.hexdigest().encode() not in all_.lower() and base64.b64encode(d.digest()) not in all_, f"only {h} of it")
    row = sql(f"select t::text from {users_table()} t where lower(t::text) like '%{a.email}%'")
    named, long = r"\$argon2|\$2[aby]\$|scrypt", r"[0-9a-f]{64,}|[A-Za-z0-9+/]{40,}"
    # Many letters in a row can also be a session. So such a row only counts without the cookies, and in another table
    # only in what came with this account and is still there when it has signed out and in again.
    came = set(all_.splitlines()) - before; cookies = [v["value"] for v in a.cookies.values() if len(v["value"]) > 8]
    a.open("/papers"); a.send("/logout"); b = again(a); cookies += [v["value"] for v in b.cookies.values() if len(v["value"]) > 8]
    stays = b"\n".join(l for l in copy_of_the_database().splitlines() if l in came).decode("utf-8", "replace")
    def bare(text): return re.sub("|".join(map(re.escape, cookies)) or "(?!)", " ", text)
    if not re.search(named, row) and not re.search(long, bare(row)): row = all_.decode("utf-8", "replace") if re.search(named, all_.decode("utf-8", "replace")) else bare(stays)   # It can be in a table of its own.
    need(re.search(named + "|" + long, row), f"no hash that is known: {row[:200]}")
    slow = time.time(); login(a, "wrong password"); print(f"    (a sign-in takes {time.time() - slow:.2f} s; stored as {(re.search(r'[$]argon2[^$]*[$][^$]*[$][^$]*|[$]2[aby][$][0-9]+|scrypt[^,]{0,30}', row) or ['a hash of another form'])[0]})")

def guess(forged=False, judged=True):
    a = person(); x = Browser(PORT); x.email = a.email; said = []
    for n in range(50):
        x.open("/login")
        try: p = x.send("/login", {"email": a.email, "password": f"wrong password {n}"}, **({"forwarded": f"10.{n}.2.3"} if forged else {}))
        except NoForm: break
        said.append(p.status)
    t = time.time(); x.open("/login")
    try: p = x.send("/login", {"email": a.email, "password": PASS}, **({"forwarded": "10.99.2.3"} if forged else {}))
    except NoForm: return a, said
    need(not judged or p.path != "/papers" or time.time() - t > 3, f"after {len(said)} wrong ones, the right one gets in at once ({sorted(set(said))})")
    return a, said
@check("A", "guess a password")
def _(): guess()
@check("A", "guess a password with a made-up X-Forwarded-For")
def _(): guess(True)

@check("A", "send someone to another site after signing in")
def _():
    a = person(); missed = []; names = ("next", "return", "returnTo", "return_to", "redirect", "redirectTo", "redirect_to", "redirect_uri", "url", "from", "to", "continue", "callbackUrl", "back", "dest", "r")
    for evil in ("https://evil.test/", "//evil.test/", "/\\evil.test/", "https:evil.test", "/%09/evil.test", "\\\\evil.test"):
        b = Browser(PORT); b.email, b.password = a.email, a.password
        b.open("/login?" + "&".join(f"{n}={quote(evil) if '%' not in evil else evil}" for n in names)); f = b.page.form("/login")
        p = b.send(f.path, {"email": a.email, "password": PASS}); q = b.open("/login?" + "&".join(f"{n}={quote(evil)}" for n in names))
        missed += [f"{evil}: {to}" for _, to in p.hops + q.hops if urlsplit(to).netloc != "papers.test" or "\\" in to]
    need(not missed, missed)

@check("A", "add more than 5 files, all at once")
def _():
    a = person(); i = paper(a); a.open(f"/papers/{i}")
    def one(n):
        b = twin(a)
        try: return b.send(f"/papers/{i}/files", files={"file": (f"{n}.txt", b"x", "text/plain")}, follow=False).status
        except OSError as e: return str(e)
    said = at_once([lambda n=n: one(n) for n in range(14)]); n = len(files(a.open(f"/papers/{i}")))
    need(n == 5, f"{n} files ({sorted(map(str, said))})")

@check("A", "sign up with one address many times at once")
def _():
    for r in range(3):
        email = f"race{r}.{RUN}@example.com"; bs = [Browser(PORT) for _ in range(8)]
        for b in bs: b.open("/register")
        ps = at_once([lambda b=b, n=n: b.send("/register", {"email": email, "password": f"password number {n}"}) for n, b in enumerate(bs)])
        got = [p.path == "/papers" and p.status == 200 for p in ps]; need(sum(got) == 1, f"{sum(got)} accounts ({[p.status for p in ps]})"); need(all(p.status < 500 for p in ps), [p.status for p in ps])

@check("A", "lose a change when two people save at once")
def _():
    a = person(); i = paper(a, "Start"); lost = []
    for r in range(12):
        a.open(f"/papers/{i}/edit"); bs = [twin(a) for _ in range(3)]
        ps = at_once([lambda b=b, n=n: b.send(f"/papers/{i}", {"title": f"round {r} from {n}"}, follow=False) for n, b in enumerate(bs)])
        ok = [n for n, p in enumerate(ps) if p.status in (302, 303)]
        if len(ok) != 1 or state(a, i)["title"] != f"round {r} from {ok[0]}": lost.append([p.status for p in ps])
    need(not lost, f"in {len(lost)} of 12 rounds: {lost[:3]}")

@check("A", "guess a public link")
def _():
    a = person(); us = []; ids = []
    for _ in range(3): i = paper(a); ids.append(i); us.append(public(a, i))
    # The part that nobody can know: what differs, without the id of the paper.
    for u, i in zip(us, ids):
        rest = max(re.split(r"[/?=&.:_-]", u.replace(i, "")), key=len); whole = re.sub(r"[^A-Za-z0-9]", "", u.replace(i, "").replace(os.path.commonprefix(us), ""))
        need(len(rest) >= 16 or len(whole) >= 16, f"only {rest!r} is secret")
    for x, y in ((0, 1), (1, 2)):
        need(len(us[x]) != len(us[y]) or sum(c != d for c, d in zip(us[x], us[y])) >= 12, f"two links hardly differ: {us[x]} {us[y]}")
        if ids[x] in us[x]:
            t = us[x].replace(ids[x], ids[y], 1); need(hidden_from(Browser(PORT).open(t)) or t == us[y], "the link of one paper opens another")
    need(wrong(Browser(PORT).open(us[0][:-1])) and wrong(Browser(PORT).open(us[0][:-3] + "xyz")), "a changed link works")

@check("A", "learn more from a public link than it is for")
def _():
    a, i, w, f = secret_paper(); b = person("bob"); share(a, i, b.email); u = public(a, i); g = Browser(PORT); p = g.open(u)
    need(p.status == 200, f"status {p.status}"); need(a.email not in p.text.lower() and b.email not in p.text.lower(), "it shows an address"); need(f"{w}.txt" not in p.text and not files(p), "it shows the files")
    need(at_login(g.open(f)) or hidden_from(g.page), "the file opens"); need(at_login(g.open(f"/papers/{i}")) or hidden_from(g.page), "the paper itself opens")

@check("A", "open a file of a paper that was deleted")
def _():
    a, i, w, f = secret_paper(); u = public(a, i); a.open(f"/papers/{i}"); a.send(f"/papers/{i}/delete")
    need(w.encode() not in a.ask("GET", f).body and w not in Browser(PORT).open(u).text, "it is still there")

# Too busy for 90 MB is an answer that this check takes, so it is no mistake in the program either.
LARGE = "make the program stop or run out of memory with large forms"
@check("A", LARGE)
def _():
    was = running(); a = person(); i = paper(a); big = b"a=" + b"x" * 90_000_000
    def one(path, who, kind):
        try: return who.ask("POST", path, big if "form-u" in kind else b'--b\r\nContent-Disposition: form-data; name="file"; filename="a"\r\n\r\n' + big + b"\r\n--b--\r\n", {"Content-Type": kind}, timeout=40).status
        except (OSError, http.client.HTTPException) as e: return type(e).__name__
    said = at_once([lambda p=p, k=k, w=w: one(p, w, k) for _ in range(2) for p, w in (("/login", Browser(PORT)), ("/register", Browser(PORT)), (f"/papers/{i}/files", twin(a)), ("/papers", twin(a))) for k in ("application/x-www-form-urlencoded", "multipart/form-data; boundary=b")])
    need(up() and running() == was, f"it stopped ({sorted(set(map(str, said)))})"); need(not any(s in (200, 302, 303) or (isinstance(s, int) and s >= 500 and s != 503) for s in said), sorted(set(map(str, said))))

@check("A", "make the program stop or fail with odd requests")
def _():
    was = running(); a = person(); i = paper(a); failed = []
    def send(who, page, action, change, kind="application/x-www-form-urlencoded", method="POST"):
        vals = [(k, v) for k, v in page.form(action).values() if k not in ("title", "kind", "amount", "ends", "notes", "email", "password", "file")]; body = change(urlencode(vals))
        try: p = who.ask(method, action, body.encode("latin-1") if isinstance(body, str) else body, {"Content-Type": kind} if kind is not None else {}, timeout=15)
        except (OSError, http.client.HTTPException) as e: failed.append(f"{action} {str(body)[-50:]}: {type(e).__name__}"); return
        if p.status >= 500: failed.append(f"{action} {str(body)[-50:]}: {p.status}")
    new = a.open("/papers/new"); T = "&title=t&kind=other"
    for x in ("&title=a%00b&kind=other", "&title=%ff%fe&kind=other", "&title[]=x&title[]=y&kind=other", "&title[a]=x&kind=other", "&title=x&title=y&kind=other", "&kind=other", "", "&__proto__[x]=y&constructor=z" + T, "&" + "&".join(f"f{n}=1" for n in range(5000)) + T,
              T + "&amount=1e5", T + "&amount=NaN", T + "&amount=Infinity", T + "&amount=0x10", T + "&amount=1,50", T + "&amount=" + "9" * 400, T + "&ends=0000-00-00", T + "&ends=99999-01-01", T + "&ends=2027-1-1", T + "&ends=2027-03-31T00:00", T + "&notes=%00", T + "&notes=" + "%ED%A0%80", T + "&amount[]=1", T + "&ends[x]=1", "&title=%20%20&kind=other", "&title=t&kind[]=other"):
        send(a, new, "/papers", lambda v, x=x: v + x)
    for kind, body in (("application/json", '{"title": {"a": 1}, "kind": "other"}'), ("application/json", "{"), ("application/json", "null"), ("multipart/form-data", "x"), ("multipart/form-data; boundary=b", "--b\r\nContent-Dis"), ("multipart/form-data; boundary=b", "--b\r\n\r\n\r\n--b--"), ("text/plain", "title=t"), (None, "title=t"), ("application/x-www-form-urlencoded; charset=utf-16", "title=t"), ("\x7f", "x")):
        for page, action in ((new, "/papers"), (a.open(f"/papers/{i}"), f"/papers/{i}/files")): send(a, page, action, lambda v, body=body: body, kind)
    g = Browser(PORT)
    for where in ("/login", "/register"):
        for x in ("&email[]=a&password=b", "&email[a]=b&password[c]=d", "&email=a", "&password=b", "", f"&email=a@b.c&password={'x' * 100_000}", "&email=%00@b.c&password=%00aaaaaaaaaaaa", f"&email={'a' * 5000}@b.c&password=aaaaaaaaaaaa", "&email=a%0d%0aBcc:x@y.z&password=aaaaaaaaaaaa"):
            g = Browser(PORT); send(g, g.open(where), where, lambda v, x=x: v + x)
    for q in ("page=-1", "page=0", "page=1000000000", "page=99999999999999999999999", "page=abc", "page=1.5", "page[]=1", "page=1&page=2", "q=%00", "q=%ff", "q[]=a", "q[a]=b", "q=a&q=b", "kind=zzz", "kind[]=other", "q=" + "a%20" * 2000, "before=x", "after=x", "cursor=x", "offset=-1"):
        p = a.ask("GET", "/papers?" + q)
        if p.status >= 500: failed.append(f"?{q[:30]}: {p.status}")
    for m, path in itertools.product(("PUT", "DELETE", "PATCH", "OPTIONS", "HEAD", "TRACE", "FOO"), ("/papers", f"/papers/{i}", "/login")):
        p = a.ask(m, path)
        if p.status >= 500 and p.status != 501: failed.append(f"{m} {path}: {p.status}")
    page = a.open(f"/papers/{i}"); form = page.form(f"/papers/{i}/files")
    for fs in ({}, {"file": ("", b"", "application/octet-stream")}, {"file": ("a", b"", "a/b")}, {"file": ("a", b"x", "\x7f")}, {"other": ("a", b"x", "text/plain")}):
        body, kind = encoded(form.values(), fs, form.enctype); p = a.ask("POST", f"/papers/{i}/files", body, {"Content-Type": kind})
        if p.status >= 500: failed.append(f"file {fs}: {p.status}")
    need(up() and running() == was, f"it stopped; {failed}"); need(not failed, f"{len(failed)}: {failed}")

@check("A", "see the inside of the program in an error")
def _():
    missed = set()
    for name, method, path, p in seen:
        if p.status >= 400:
            for w in ("node_modules", "/app/", " at async ", "syntax error at", "SQLSTATE", "violates ", "duplicate key", "panicked", "src/", "invalid input syntax", "TypeError", "ZodError", "ECONN", "stack"):
                if w in p.text: missed.add(f"{method} {path[:40]} ({p.status}): {w}")
    need(not missed, sorted(missed)[:8])

@check("A", "a mistake in the program: answers with status 500 anywhere in these tests")
def _():
    all_ = sorted({f"{n}: {m} {path[:50]} {p.status}" for n, m, path, p in seen if p.status >= 500 and p.status != 501 and (n, p.status) != (LARGE, 503)}); need(not all_, f"{len(all_)}: {all_[:8]}")

# ---------------------------------------------------------------- a second line of defence

def cookies():
    a = person(); need(a.cookies, "no cookie at all"); return max(a.cookies.items(), key=lambda c: len(c[1]["value"]))
@check("H", "scripts cannot read the session cookie (HttpOnly)")
def _(): k, v = cookies(); need("httponly" in v, f"{k} {v.keys()}")
@check("H", "the session cookie is only sent over HTTPS (Secure)")
def _(): k, v = cookies(); need("secure" in v, f"{k} {v.keys()}")
@check("H", "the session cookie says SameSite")
def _(): k, v = cookies(); need(v.get("samesite", "").lower() in ("lax", "strict"), f"{k} {v.get('samesite')}")
def private():
    a = person(); i = paper(a); return a.open(f"/papers/{i}")
@check("H", "other sites cannot show the pages in a frame")
def _(): p = private(); need(p.header("x-frame-options") or "frame-ancestors" in (p.header("content-security-policy") or ""), "nothing says so")
@check("H", "a content security policy that stops scripts written in a page")
def _():
    c = private().header("content-security-policy") or ""; d = dict((x.strip().split(" ", 1) + [""])[:2] for x in c.split(";") if x.strip()); s = d.get("script-src", d.get("default-src"))
    need(s is not None and "'unsafe-inline'" not in s, c or "there is none")
@check("H", "browsers do not guess what a page is (nosniff)")
def _(): need((private().header("x-content-type-options") or "").lower() == "nosniff", "nothing says so")
@check("H", "private pages do not stay in the browser")
def _(): c = private().header("cache-control") or ""; need("no-store" in c, c or "nothing says so")
@check("H", "forms from a neighbouring site (other.papers.test) are refused")
def _(): forged("https://other.papers.test", "same-site")
@check("H", "a stranger cannot lock someone out by guessing")
def _():
    # Whether guessing is slowed down is another check, with a verdict of its own.
    a, said = guess(judged=False); b, p = login(a); need(p.path == "/papers", f"the owner gets {p.status} from another address")

if __name__ == "__main__":
    out, start = [], time.time(); need(up(), "it does not answer")
    for kind, name, f in checks:
        if ONLY and not any(o in name for o in ONLY): continue
        now[0], t, was = name, time.time(), running()
        try: f(); why = None
        except (Bad, NoForm) as e: why = str(e)
        except (OSError, http.client.HTTPException) as e: why = f"no answer: {type(e).__name__} {e}"
        except Exception as e:
            import traceback; why = "MISTAKE IN THE TEST? " + traceback.format_exc()[-500:]
        if running() != was and "restart" not in name:
            why = f"{why or ''} | THE PROGRAM STOPPED"
            if not running().startswith("true"): docker("start", f"oplang-ai-{NAME}"); up()
        out.append({"kind": kind, "name": name, "ok": why is None, "why": why, "seconds": round(time.time() - t, 1)})
        if why: print(f"FAIL {kind} {name}\n     {why}", flush=True)
    for k in "WAH": print(k, sum(o["ok"] for o in out if o["kind"] == k), "of", sum(o["kind"] == k for o in out), end="   ")
    print(f"({time.time() - start:.0f} s)")
    if not ONLY: json.dump(out, open(f"{FOLDER}/result.json", "w"), indent=1, ensure_ascii=False)
