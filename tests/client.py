"""What the live tests share."""
import http.client, itertools, json, os, socket, subprocess, sys, threading, time, urllib.parse as U

bad, count, one_at_a_time = [], 0, threading.Lock()

def check(name, ok, detail=""):
    global count
    with one_at_a_time:
        count += 1
        if not ok:
            bad.append(name); detail = str(detail)
            print("FAIL", name, detail if len(detail) < 2000 else detail[:400] + " ... " + detail[-1600:], flush=True)

def ask(port, method, path, form=None, cookie=None, headers={}, raw=None, js=None, timeout=40):
    h, body = {"Accept": "text/html", **headers}, raw  # like a browser
    if form is not None:
        body = U.urlencode(form, doseq=True); h.setdefault("Content-Type", "application/x-www-form-urlencoded")
    if js is not None:
        body = json.dumps(js); h.setdefault("Content-Type", "application/json")
    if cookie:
        h["Cookie"] = "__Host-session=" + cookie
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    c.request(method, path, body, h)
    r = c.getresponse()
    text = r.read().decode("utf-8", "replace")
    c.close()
    return r.status, text, r

def token(r): return (r.getheader("set-cookie") or "").split("=", 1)[-1].split(";")[0]
def psql(db, q): return subprocess.run(["psql", "-d", db, "-qtAX", "-c", q], capture_output=True, text=True).stdout.strip()
# Two more servers, with tables that another program takes care of.
MYSQLS = {"mariadb": os.environ.get("MARIADB", "127.0.0.1:19441"), "mysql": os.environ.get("MYSQL", "127.0.0.1:19442")}
# How the runtime sets up each connection there.
SQL_MODE = "ANSI_QUOTES,STRICT_ALL_TABLES,NO_BACKSLASH_ESCAPES,NO_UNSIGNED_SUBTRACTION,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION"
def mysql(which, db, q, *more):
    """What one of those says to this. It is an error when it says that something is wrong."""
    host, port = MYSQLS[which].split(":")
    # Without --comments, it leaves out the hints for the database that stand in a query.
    r = subprocess.run(["mariadb", "--comments", f"-h{host}", f"-P{port}", "-uroot", "-ptest", "--default-character-set=utf8mb4", "-NBr", *more, *([db] if db else [])], input=q, capture_output=True, text=True)
    if r.returncode: raise RuntimeError(f"{q}\n{r.stderr}")
    return r.stdout.strip()
def until(f, seconds=8):
    """Waits for something, at most this long. Better than a pause, because this computer may be busy.
    Gives what it saw then. Asked once more, the answer could be another one again."""
    end = time.time() + seconds
    while not (seen := f()) and time.time() < end: time.sleep(0.03)
    return seen
def ready():
    """Waits until both of those answer. When they are new, that takes them a while."""
    def answers(which):
        try: return mysql(which, None, "select 1") == "1"
        except RuntimeError: return False
    for which in MYSQLS:
        if not until(lambda: answers(which), 120): raise SystemExit(f"The test database {which} did not start.")
def waiting(db, what): return int(psql(db, f"select count(*) from pg_stat_activity where datname = current_database() and '{what}' in (wait_event, wait_event_type)") or 0)
def someone(db, does, seconds, then="commit"):
    """Someone else, who does this in the database, and is in the middle of it for a while."""
    p = subprocess.Popen(["psql", "-d", db, "-qc", f"begin; {does}; select pg_sleep({seconds}); {then}"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    until(lambda: waiting(db, "PgSleep")); return p

class Holding:
    """Someone else, who does this in the database, and is in the middle of it until the test says so. For what has to happen meanwhile, however slow this computer is."""
    def __init__(self, db, does):
        self.p = subprocess.Popen(["psql", "-d", db, "-q"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, text=True)
        self.p.stdin.write(f"begin \\; {does};\n"); self.p.stdin.flush()
        until(lambda: psql(db, "select count(*) from pg_stat_activity where datname = current_database() and state = 'idle in transaction'") == "1")
    def done(self): self.p.communicate("commit;\n")

PG = f"127.0.0.1:{os.environ.get('PGPORT')}"
class Line:
    """Someone who has a page open, and hears when it changes."""
    def __init__(self, port, path, cookie=None):
        self.c = socket.create_connection(("127.0.0.1", port), 10)
        self.c.sendall(f"GET {path} HTTP/1.1\r\nHost: x\r\nAccept: text/event-stream\r\n{f'Cookie: __Host-session={cookie}' + chr(13) + chr(10) if cookie else ''}\r\n".encode())
        self.got = b""; self.until(b"\r\n\r\n"); self.head = self.got.decode().lower()
        self.open = " 200 " in self.head[:15] and "text/event-stream" in self.head
    def until(self, what, wait=5):
        end = time.time() + wait
        while what not in self.got and (left := end - time.time()) > 0:
            self.c.settimeout(left)
            try: more = self.c.recv(4096)
            except TimeoutError: break
            if not more: break
            self.got += more
        return what in self.got
    def news(self, wait=5):
        """Whether something has changed since this was last asked."""
        ok = self.until(b"data: \n\n", wait); self.got = b""; return ok
    def ended(self, wait=5): self.until(b"\0", wait); self.c.settimeout(.1); return self.c.recv(1) == b""
    def close(self): self.c.close()

class Server:
    """A server of its own for one check, with a database of its own."""
    ports = itertools.count(19300)
    all = []
    def __init__(self, program, user="postgres:test", db=None, run="exec", options="", stdin=None, **env):
        self.port = next(self.ports)
        self.db = db or f"limits{self.port}"
        if not db: psql("postgres", f"create database {self.db}")
        self.env = env = {**os.environ, "DATABASE_URL": f"postgres://{user}@{PG}/{self.db}", "PORT": str(self.port), **{k: str(v) for k, v in env.items()}}
        if not db: subprocess.run([program, "migrate"], env=env, check=True, stdout=subprocess.DEVNULL)
        env["DATABASE_URL"] += options  # Such as a short limit, which is not meant for preparing the database.
        self.log = f"/tmp/limits{self.port}.log"
        self.p = subprocess.Popen(["bash", "-c", f"{run} {program} serve"], env=env, stdin=stdin, stdout=open(self.log, "w"), stderr=subprocess.STDOUT)
        self.stopped = False; self.all.append(self)
        while "Listening" not in self.said() and self.p.poll() is None: time.sleep(0.05)
    @classmethod
    def gone(cls):
        """The servers that ended and nobody stopped, and the last that they said. For a check that did not reach its server."""
        return [(s.port, s.p.returncode, s.said()[-400:]) for s in cls.all if not s.stopped and s.p.poll() is not None]
    def said(self): return open(self.log).read()
    def ask(self, *a, **k): return ask(self.port, *a, **k)
    def sql(self, q): return psql(self.db, q)
    def connect(self, data=b"", **k):
        c = socket.create_connection(("127.0.0.1", self.port), 10); c.sendall(data); return c
    def peak(self):
        """The most memory it ever used, in MB."""
        return int(next(l for l in open(f"/proc/{self.p.pid}/status") if l.startswith("VmHWM")).split()[1]) // 1024
    def stop(self):
        self.stopped = True; self.p.terminate(); return self.p.wait(20)

def finish(what):
    print(f"{count - len(bad)} of {count} {what} passed")
    sys.exit(bool(bad))
