"""Checks that no visitor, and no number of them, can take the servers down.
Every check here gets a server of its own. Usage: limits.py notes_program features_program"""
import asyncio, concurrent.futures, itertools, os, random, resource, signal, socket, subprocess, sys, time, urllib.parse as U
from client import ask, check, finish, psql, token

NOTES, FEATURES = sys.argv[1:3]
PG = f"127.0.0.1:{os.environ['PGPORT']}"
ports = itertools.count(19300)
resource.setrlimit(resource.RLIMIT_NOFILE, (4096, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))

class Server:
    def __init__(self, program, user="postgres:test", db=None, run="exec", **env):
        self.port = next(ports)
        self.db = db or f"limits{self.port}"
        if not db: psql("postgres", f"create database {self.db}")
        self.env = env = {**os.environ, "DATABASE_URL": f"postgres://{user}@{PG}/{self.db}", "PORT": str(self.port), **{k: str(v) for k, v in env.items()}}
        if not db: subprocess.run([program, "migrate"], env=env, check=True, stdout=subprocess.DEVNULL)
        self.log = f"/tmp/limits{self.port}.log"
        self.p = subprocess.Popen(["bash", "-c", f"{run} {program} serve"], env=env, stdout=open(self.log, "w"), stderr=subprocess.STDOUT)
        while "Listening" not in self.said() and self.p.poll() is None: time.sleep(0.05)
    def said(self): return open(self.log).read()
    def ask(self, *a, **k): return ask(self.port, *a, **k)
    def sql(self, q): return psql(self.db, q)
    def connect(self, data=b"", **k):
        c = socket.create_connection(("127.0.0.1", self.port), 10); c.sendall(data); return c
    def peak(self):
        """The most memory it ever used, in MB."""
        return int(next(l for l in open(f"/proc/{self.p.pid}/status") if l.startswith("VmHWM")).split()[1]) // 1024
    def stop(self):
        self.p.terminate(); return self.p.wait(20)

def get(path): return f"GET {path} HTTP/1.1\r\nHost: x\r\n\r\n".encode()
def post(path, **form):
    b = U.urlencode(form).encode()
    return f"POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {len(b)}\r\n\r\n".encode() + b

async def flood(s, people, until, request):
    """Many people who send one request after the other. Returns the statuses."""
    seen = []
    async def person(i):
        for n in itertools.count():
            if time.time() > until: return
            try:
                r, w = await asyncio.open_connection("127.0.0.1", s.port)
                w.write(request(i, n))
                seen.append((await asyncio.wait_for(r.read(), 30))[9:12].decode()); w.close()
            except OSError: await asyncio.sleep(0.05)
    await asyncio.gather(*map(person, range(people)))
    return seen

BIG = "/big?n=100000"  # 4 MB
JOIN = {"name": "Ann", "email": "ann@example.com", "password": "correct horse"}

def queued_requests():
    s = Server(FEATURES, OP_MEMORY_MB=300)
    check("little memory means few threads", "with 1 threads" in s.said(), s.said())
    c = s.connect(get(BIG) * 300)
    end = time.time() + 3
    while time.time() < end and s.peak() < 200: time.sleep(0.1)
    check("one connection that queues requests does not fill the memory", s.peak() < 200, f"{s.peak()} MB")
    check("others are served meanwhile", s.ask("GET", "/who", timeout=5)[0] == 200)
    c.close(); s.stop()

def slow_readers():
    s = Server(FEATURES, OP_THREADS=2, OP_MEMORY_MB=400, OP_STALL_SECONDS=4)
    slow, start = [], time.time()
    for _ in range(100):
        c = socket.socket(); c.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); c.connect(("127.0.0.1", s.port))
        c.sendall(get(BIG)); c.setblocking(False); slow.append((c, bytearray()))
    small, big = [], []
    while time.time() - start < 9:  # they take 10 kB a second, so never stop completely
        for c, got in slow:
            try: got += c.recv(2048)
            except OSError: pass
        small.append(s.ask("GET", "/who", timeout=5)[0])
        big.append(s.ask("GET", BIG, timeout=5)[0]) if time.time() - start > 7 else None
        time.sleep(0.2)
    refused = sum(got[9:12] == b"503" for _, got in slow)
    check("slow visitors do not fill the memory", s.peak() < 250 and refused > 30, f"{s.peak()} MB, {refused} refused")
    check("small pages work meanwhile", set(small) == {200}, small)
    check("large pages work again soon", set(big) == {200}, big)
    for c, _ in slow: c.close()
    s.stop()

def long_loop():
    s = Server(FEATURES, OP_THREADS=1)
    start = time.time(); status = s.ask("GET", "/scan?n=99999999", timeout=20)[0]; took = time.time() - start
    check("a loop with costly turns is stopped", status == 500 and took < 9, (status, took))
    check("a loop that ends in time is not", s.ask("GET", "/scan?n=500")[:2] == (200, "0"))
    # A column that someone made required while the server runs is not the visitor's fault.
    s.sql("alter table vote add column old text not null")
    r = s.ask("POST", "/vote", {"item": "a", "voter": 1, "tag": ""})
    check("a mismatch with the database is logged", r[0] == 500 and "null value in column" in s.said(), (r[:2], s.said()))
    s.stop()

def clean_stop():
    s = Server(FEATURES, OP_THREADS=2)
    used, silent = s.connect(get("/who")), s.connect()
    used.recv(4096)
    lock = subprocess.Popen(["psql", "-d", s.db, "-qc", "begin; lock table item; select pg_sleep(2)"], stdout=subprocess.DEVNULL); time.sleep(0.5)
    with concurrent.futures.ThreadPoolExecutor() as ex:
        saving = ex.submit(s.ask, "POST", "/items", js={"name": "last"}); time.sleep(0.3)
        start = time.time(); s.p.send_signal(signal.SIGTERM); time.sleep(0.3)
        check("idle connections close at once", used.recv(9) == silent.recv(9) == b"")
        try: s.connect(); check("nobody new gets in", False)
        except ConnectionRefusedError: check("nobody new gets in", True)
        try: status = saving.result()[0]
        except OSError as e: status = e
    check("a request that is running may finish", status == 200, status)
    code = s.p.wait(20)
    check("then the server stops", code == 0 and time.time() - start < 5, (code, time.time() - start))
    lock.wait()

def few_database_connections():
    psql("postgres", "create role few login password 'few' connection limit 8")
    psql("postgres", "create database few owner few")
    subprocess.run([FEATURES, "migrate"], env={**os.environ, "DATABASE_URL": f"postgres://few:few@{PG}/few"}, check=True, stdout=subprocess.DEVNULL)
    def rush(**env):
        s = Server(FEATURES, user="few:few", db="few", **env)
        with concurrent.futures.ThreadPoolExecutor(48) as ex:
            seen = list(ex.map(lambda i: s.ask("GET", "/items/all")[0] if i % 2 else s.ask("POST", "/bump/1", {})[0], range(400)))
        s.stop(); return {x: seen.count(x) for x in set(seen)}, s.said()
    seen, said = rush()
    check("a server uses no more connections than it may", set(seen) == {200} and "with 3 threads" in said, (seen, said))
    seen, said = rush(OP_THREADS=6)
    check("too few connections is busy, not broken", set(seen) <= {200, 503} and "database allows 8" in said, (seen, said))

def silent_visitors():
    s = Server(FEATURES, run="ulimit -Sn 256; exec", OP_THREADS=2)
    crowd = [s.connect() for _ in range(1000)]
    start = time.time(); seen = [s.ask("GET", "/items/all", timeout=5)[0] for _ in range(5)]
    check("silent connections do not keep others out", seen == [200] * 5 and time.time() - start < 2, (seen, time.time() - start, s.said()))
    for c in crowd: c.close()
    s.stop()
    r = subprocess.run(["bash", "-c", f"ulimit -n 64; {FEATURES} serve"], env={**os.environ, "DATABASE_URL": f"postgres://postgres:test@{PG}/{s.db}", "OP_THREADS": "2"}, capture_output=True, text=True, timeout=10)
    check("too few files is said at the start", r.returncode == 1 and "ulimit" in r.stderr, r)

def proxies():
    s, unaware = Server(NOTES, OP_THREADS=1, OP_PROXIES=1), Server(NOTES, OP_THREADS=1)
    def tries(server, *callers): return ["wrong" in server.ask("POST", "/login", {"email": "a@example.com", "password": "x"}, headers={"X-Forwarded-For": c})[1] for c in callers]
    check("visitors behind a proxy count one by one", tries(s, *["198.51.100.1"] * 11, "198.51.100.2") == [True] * 10 + [False, True])
    check("what a visitor adds does not count", tries(s, "198.51.100.3, 198.51.100.1", "8.8.8.8,198.51.100.1:80") == [False] * 2)
    check("one network counts as one visitor", tries(s, *(f"2001:db8:0:1::{i}" for i in range(11)), "2001:db8:0:2::1") == [True] * 10 + [False, True])
    check("nobody can hide behind a made-up proxy", tries(unaware, *(f"198.51.100.{i}" for i in range(11))) == [True] * 10 + [False])
    check("a proxy we do not know of is mentioned once", unaware.said().count("OP_PROXIES") == 1, unaware.said())
    s.stop(); unaware.stop()

def sign_up_flood():
    s = Server(NOTES, run="exec taskset -c 0,1", OP_THREADS=2)
    me = token(s.ask("POST", "/register", JOIN)[2])
    end = time.time() + 6
    with concurrent.futures.ThreadPoolExecutor() as ex:
        crowd = ex.submit(asyncio.run, flood(s, 60, end, lambda i, n: post("/register", name="x", email=f"{i}.{n}@example.com", password="correct horse")))
        time.sleep(1.5); seen, slowest = [], 0
        while time.time() < end - 0.5:
            start = time.time(); seen.append(s.ask("POST", "/notes", {"title": "t", "body": "b", "color": "Plain"}, me)[0])
            slowest = max(slowest, time.time() - start)
        crowd = crowd.result()
    check("people can save while many sign up", set(seen) == {303} and slowest < 1.5, (seen, slowest))
    check("signing up works in a crowd", crowd.count("303") > 60 and set(crowd) == {"303"}, {x: crowd.count(x) for x in set(crowd)})
    s.stop()

def sign_in_flood():
    s = Server(NOTES, run="exec taskset -c 2,3", OP_THREADS=2)
    s.ask("POST", "/register", JOIN)
    mine = {k: JOIN[k] for k in ("email", "password")}
    end = time.time() + 6
    with concurrent.futures.ThreadPoolExecutor() as ex:
        crowd = ex.submit(asyncio.run, flood(s, 300, end, lambda i, n: post("/login", email=f"{i}.{n}@example.com", password="x")))
        time.sleep(1.5)
        for _ in range(20): s.connect(post("/login", **mine)).close()
        seen, slowest = [], 0
        while time.time() < end - 0.5:
            start = time.time(); seen.append(s.ask("POST", "/login", {**mine, "email": "other@example.com"})[0])
            slowest = max(slowest, time.time() - start)
        crowd = crowd.result()
    check("a crowd at the sign-in is told at once", slowest < 5 and set(seen) <= {400, 503} and "503" in crowd, (seen, slowest, crowd.count("503")))
    check("tries that never ran do not count", s.ask("POST", "/login", mine)[0] == 303)
    s.stop()

def migrating():
    s = Server(FEATURES, OP_THREADS=1)
    def migrate():
        start = time.time(); r = subprocess.run([FEATURES, "migrate"], env=s.env, capture_output=True, text=True, timeout=20)
        return r.returncode, r.stdout + r.stderr, time.time() - start
    def reads(table, seconds):  # in one long transaction, like a backup
        subprocess.Popen(["psql", "-d", s.db, "-qc", f"begin; select from {table}; select pg_sleep({seconds})"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(0.5)
    reads("item", 3); code, said, took = migrate()
    check("migrating waits for no table that is up to date", code == 0 and took < 2, (code, said, took))
    s.sql("alter table pair_x drop column y"); reads("pair_x", 30); code, said, took = migrate()
    check("migrating does not wait long for a table", code == 1 and "kept a table busy" in said and took < 7, (code, said, took))
    s.sql("select pg_terminate_backend(pid) from pg_stat_activity where query like '%pg_sleep(30)' and pid <> pg_backend_pid() and datname = current_database()"); time.sleep(0.3)
    code, said, took = migrate(); check("and can be repeated", code == 0, (code, said, took))
    # A rule that takes a while to check, because every row has a long list.
    s.sql("do $$ begin execute (select 'alter table \"order\" drop constraint ' || conname from pg_constraint where conname like 'op_ck%order_lines'); end $$")
    s.sql("""insert into "order" (code, lines) select 'c' || n, l from generate_series(1, 6000) n, (select jsonb_agg('{"sku": "a", "amount": 1, "price": 1.5, "gift": true, "colors": ["Red"]}'::jsonb) l from generate_series(1, 50)) x""")
    line, slowest, seen = {"sku": "a", "amount": 1, "price": 1, "gift": True, "colors": []}, 0, []
    with concurrent.futures.ThreadPoolExecutor() as ex:
        busy = ex.submit(migrate)
        while not busy.done():
            start = time.time(); seen.append(s.ask("POST", "/orders", js={"code": f"n{len(seen)}", "lines": [line], "tags": []})[0]); slowest = max(slowest, time.time() - start)
        code, said, took = busy.result()
    check("everyone can go on while a new rule is compared with all rows", code == 0 and took > .2 and slowest < took / 3 and set(seen) == {200}, (code, said, took, slowest, len(seen)))
    s.sql("update \"order\" set code = 'long' where code = 'c1'; alter table \"order\" drop constraint " + s.sql("select conname from pg_constraint where conname like 'op_ck%order_code'") + "; update \"order\" set code = repeat('x', 21) where code = 'long'")
    before = s.sql("select string_agg(oid::text, ',' order by oid) from pg_constraint"); code, said, took = migrate()
    check("a row that breaks a new rule stops all of it", code == 1 and "order.code is violated by some row. Nothing was changed" in said and s.sql("select string_agg(oid::text, ',' order by oid) from pg_constraint") == before, (code, said))
    s.stop()

def odd_texts():
    s = Server(FEATURES, OP_THREADS=8, OP_MEMORY_MB=200)
    def search(text):
        with concurrent.futures.ThreadPoolExecutor(32) as ex: seen = set(ex.map(lambda n: s.ask("POST", "/found", {"text": text(n)})[0], range(128)))
        return seen, s.peak()
    plain, before = search(lambda n: "hello world " * 4800)
    odd, after = search(lambda n: "".join(random.Random(n).choices("01ab ", k=57_600)))
    check("what patterns remember of odd texts does not fill the memory", plain == odd == {200} and after - before < 10, (plain, odd, before, after))
    s.stop()

def own_address():
    s = Server(FEATURES, OP_THREADS=1)
    feed = lambda **h: s.ask("GET", "/feed.xml?text=a", headers=h)[1]
    check("without OP_URL, the server says so", "OP_URL is not set" in s.said() and f"<link>http://127.0.0.1:{s.port}/files/a/x</link>" in feed(), (s.said(), feed()))
    check("a request cannot choose the address of the site", "evil" not in feed(**{"Host": "evil.example", "X-Forwarded-Host": "evil.example", "Forwarded": "host=evil.example"}))
    s.stop()
    starts = {u: subprocess.run([FEATURES, "serve"], env={**s.env, "OP_URL": u}, capture_output=True, text=True, timeout=10) for u in ("example.com", "https://example.com/blog", "https://a.b\"><script>", "")}
    check("an OP_URL that is no address is refused", all(r.returncode == 1 and "OP_URL must be" in r.stderr for r in starts.values()), starts)

def server_settings():
    given = {"APP_MOTTO": "Caf\u00e9 <b>", "APP_OWNER": " Bo@X.nl ", "APP_HELPER": "h@x.nl", "APP_BANNER": "hi", "APP_ROWS": "9", "APP_RATE": "2", "APP_FEE": "9.9", "APP_OPEN": "no", "APP_SINCE": "2024-02-29", "APP_NOON": "13:30", "APP_HOME": "Asia/Calcutta", "APP_SPEAKS": "pt-BR", "APP_MOOD": "Quiet"}
    key = f"/tmp/link-key-{os.getpid()}"
    with open(key, "w") as f: f.write(os.environ["APP_LINK_KEY"] + "\n")
    s = Server(FEATURES, OP_THREADS=1, **given, APP_LINK_KEY="", APP_LINK_KEY_FILE=key, APP_MOTO="x")
    seen = s.ask("GET", "/settings")[1]
    check("the server decides about settings", seen == '{"motto":"Caf\u00e9 \\u003cb\\u003e","owner":"bo@x.nl","helper":"h@x.nl","banner":"hi","rows":9,"rate":2,"fee":"9.90","open":false,"since":"2024-02-29","noon":"13:30","home":"Asia/Kolkata","speaks":"pt","mood":"Quiet"}', seen)
    ticket = s.ask("GET", "/tickets/a/2026-05-01")[1]
    other = Server(FEATURES, db=s.db, OP_THREADS=1, APP_LINK_KEY="another key of this length")
    enter = lambda on: on.ask("GET", f"/enter/a/2026-05-01?sig={ticket}")[0]
    check("a signature belongs to its key, which can be in a file", (enter(s), enter(other)) == (200, 403), (enter(s), enter(other)))
    check("a setting that does not exist is mentioned", "APP_MOTO is set, but" in s.said() and s.said().count("is set, but") == 1, s.said())
    s.stop(); other.stop()
    def start(**env): return subprocess.run([FEATURES, "serve"], env={**s.env, **env}, capture_output=True, text=True, timeout=10)
    bad = {"APP_MOTTO": "\u00e9", "APP_OWNER": "bo.x.nl", "APP_HELPER": "a@b@c.nl", "APP_BANNER": "b" * 41, "APP_ROWS": "10", "APP_RATE": "inf", "APP_FEE": "1.005", "APP_OPEN": "perhaps", "APP_SINCE": "2026-02-30", "APP_NOON": "noon", "APP_HOME": "Moon", "APP_SPEAKS": "elvish", "APP_MOOD": "quiet", "APP_LINK_KEY_FILE": "/nowhere", "APP_JOB_KEY": "hunter2 " * 11}
    r = start(**bad)
    check("everything that is wrong is said at once", r.returncode == 1 and [l.split()[0] for l in r.stderr.splitlines()[-15:]] == list(bad), r.stderr)
    check("but never what the values are", not any(v in r.stdout + r.stderr for v in ("bo.x", "a@b", "bbb", "perhaps", "02-30", "Moon", "elvish", "hunter2")), r.stderr)
    # One thing at a time, because a key that is too long can also have spaces around it.
    def wrong(key): return [l.strip() for l in start(APP_JOB_KEY=key, APP_ROWS="10").stderr.split("missing or wrong:\n")[-1].splitlines()]
    rows, spaces = "APP_ROWS must be at most 9.", "APP_JOB_KEY must be one line of plain letters, digits and signs, without spaces around it."
    want = [("k" * 19, [rows, "APP_JOB_KEY must be at least 20 characters."]), ("k" * 20, [rows]), ("k" * 80, [rows]), ("k" * 81, [rows, "APP_JOB_KEY must be at most 80 characters."]), ("k" * 30 + " ", [rows, spaces]), (" " + "k" * 30, [rows, spaces]), ("k" * 30 + "\u00e9", [rows, spaces])]
    seen = [(k, wrong(k)) for k, _ in want]
    check("a key has the length that it needs, and nothing around it", seen == want, seen)
    r = start(APP_LINK_KEY="a key of enough letters")
    check("a key is in one place", r.returncode == 1 and "APP_LINK_KEY and APP_LINK_KEY_FILE cannot both be set." in r.stderr, r.stderr)
    os.remove(key)

all_of_them = [server_settings, own_address, queued_requests, slow_readers, long_loop, clean_stop, few_database_connections, silent_visitors, proxies, sign_up_flood, sign_in_flood, migrating, odd_texts]
def run(f):
    start = time.time()
    try: f()
    except Exception as e: check(f.__name__, False, f"{type(e).__name__}: {e}")
    if "-v" in sys.argv: print(f"{f.__name__}: {time.time() - start:.1f} s")
with concurrent.futures.ThreadPoolExecutor(len(all_of_them)) as ex: list(ex.map(run, all_of_them))
finish("checks of the limits")
