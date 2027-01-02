"""Files, mail, other services, headers and cookies. Plays the service, the mail
server and the visitors. Usage: outside.py program"""
import base64, concurrent.futures, email, email.policy, hashlib, hmac, http.client, http.server, itertools, json, os, re, socket, socketserver, ssl, subprocess, sys, threading, time, traceback, urllib.parse as U
from client import Holding, Server, check, finish, new_database, psql, token, until, waiting

APP = sys.argv[1]
Server.ports = itertools.count(19700)
os.environ["APP_HUB_KEY"], os.environ["APP_HOOK_KEY"] = HUB_KEY, HOOK_KEY = "hub-key-for-the-tests", "hook-key-for-the-tests"
os.environ.pop("OP_CA", None)
# A private key in both ways to write it, and what a setting without room for lines can have.
os.makedirs("/tmp/outside-keys", exist_ok=True)
def openssl(line, **more): return subprocess.run(["openssl", *line.split()], cwd="/tmp/outside-keys", check=True, capture_output=True, **more).stdout
openssl("genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out new.pem"); openssl("rsa -in new.pem -traditional -out old.pem"); openssl("pkey -in new.pem -pubout -out public.pem")
APP_KEYS = {n: open(f"/tmp/outside-keys/{n}.pem").read() for n in ("new", "old", "public")}
os.environ["APP_APP_KEY"] = APP_KEYS["new"].replace("\n", "\\n")

# ---- the other side ----
def certificates(dir):
    """Someone to trust, and a server with a certificate from them."""
    os.makedirs(dir, exist_ok=True)
    with open(f"{dir}/names", "w") as f: f.write("subjectAltName=DNS:localhost,IP:127.0.0.1,IP:127.0.0.2\nbasicConstraints=critical,CA:FALSE\n")
    def run(line): subprocess.run(["openssl", *line.split()], cwd=dir, check=True, capture_output=True)
    run("req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout ca.key -out ca.pem -days 2 -subj /CN=Tests")
    run("req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout own.key -out own.csr -subj /CN=localhost")
    both = []
    for name, days in ("own", 2), ("old", 0):
        run(f"x509 -req -in own.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days {days} -extfile names -out {name}.pem")
        both.append(ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)); both[-1].load_cert_chain(f"{dir}/{name}.pem", f"{dir}/own.key")
    return f"{dir}/ca.pem", *both
CA, TLS, EXPIRED = certificates("/tmp/outside-tls")

class Hub(http.server.BaseHTTPRequestHandler):
    """A service. It answers what the last part of the path asks for."""
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def answer(self, status, body, **headers):
        self.send_response(status)
        for k, v in {"Content-Type": "application/json", "Content-Length": len(body), **headers}.items(): self.send_header(k.replace("_", "-"), str(v))
        self.end_headers(); self.wfile.write(body)
    def do(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        self.server.seen.append((self.command, self.path, self.headers, body, self.client_address))
        name = U.urlsplit(self.path).path.rsplit("/", 1)[-1]
        thing = json.dumps({"stargazers_count": 7, "name": name, "more": {"x": [1]}}).encode()
        if name == "gone": self.answer(404, b'{"message": "Not Found"}')
        elif name == "wrong": self.answer(500, thing)
        elif name == "moved": self.answer(302, b"{}", Location=f"http://127.0.0.1:{self.server.server_port}/v1/things/stolen")
        elif name == "slow": time.sleep(14); self.close_connection = True
        elif seconds := {"wait": 1, "late": 9}.get(name): time.sleep(seconds); self.answer(201, thing)
        elif name == "hold": self.server.go_on.wait(9); self.answer(201, thing)  # when the test says so
        elif name == "large": self.answer(200, b" " * (4 << 20))
        elif name == "stuck":
            self.send_response(200); self.send_header("Content-Length", str(5 << 20)); self.end_headers()
            self.wfile.write(b" " * (4 << 20)); time.sleep(4); self.close_connection = True
        elif name == "huge": self.answer(200, b" " * (6 << 20))
        elif name == "odd": self.answer(200, b'{"name": "x", "stargazers_count": "SECRET"}')
        elif name == "access": self.answer(201, json.dumps({"token": "tok_" + "x" * 300, "expires_at": "soon"}).encode())
        elif name == "lines": self.answer(201, json.dumps({"token": "secret-in-lines\r\nX-Other: 1"}).encode())
        elif name == "bytes": self.answer(200, b"\xff\xfe")
        elif name == "short": self.answer(200, b"{}", **{"Content-Length": 500}); self.close_connection = True
        elif name == "hangup": self.close_connection = True
        elif name == "once": self.answer(200, thing); self.close_connection = True  # without saying so
        elif name == "things" and self.command == "GET": self.answer(200, b"[" + b",".join([thing] * 3) + b"]")
        else: self.answer(201 if self.command == "POST" else 200, thing)
    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do
class Hubs(http.server.ThreadingHTTPServer):
    daemon_threads, request_queue_size = True, 200
    def handle_error(self, *a): pass  # someone who has heard enough
    def process_request_thread(self, line, who): super().process_request_thread(line, who); self.closed.append(who)
def hub(port=0, tls=None):
    s = Hubs(("127.0.0.1", port), Hub); s.seen, s.closed, s.go_on = [], [], threading.Event()
    if tls: s.socket = tls.wrap_socket(s.socket, server_side=True)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s

class Post(socketserver.StreamRequestHandler):
    """A mail server, as strict as real ones."""
    def say(self, *lines): self.wfile.write("".join(l + "\r\n" for l in lines).encode())
    def handle(self):
        s, known, to, mail_from, tls = self.server, False, None, None, isinstance(self.connection, ssl.SSLSocket)
        self.say("220 post.example ready")
        try: self.talk(s, known, to, mail_from, tls)
        except (ssl.SSLError, OSError): pass  # someone who does not trust us
    def talk(self, s, known, to, mail_from, tls):
        while line := self.rfile.readline():
            line = line.decode().rstrip("\r\n"); word = line.split(" ")[0].upper(); s.heard.append(word)
            if word in ("EHLO", "RSET"): mail_from = None
            if word == "EHLO": self.say("250-post.example", *(["250-STARTTLS"] if s.starttls and not tls else [f"250-AUTH {s.ways}"] if s.ways else []), "250 8BITMIME")
            elif word == "STARTTLS" and s.starttls:
                self.say("220 go on", *(["250 trust me"] if s.sly else []))
                self.connection = s.starttls.wrap_socket(self.connection, server_side=True)
                self.rfile, self.wfile, tls = self.connection.makefile("rb"), self.connection.makefile("wb", 0), True
            elif line.startswith("AUTH PLAIN "):
                known = base64.b64decode(line[11:]) == b"\0me@shop.example\0pass:w@rd" and not s.echo; self.say("235 hi" if known else f"535 5.7.8 no: {line}" if s.echo else "535 no")
            elif line == "AUTH LOGIN":
                self.say("334 " + base64.b64encode(b"Username:").decode()); user = base64.b64decode(self.rfile.readline())
                self.say("334 " + base64.b64encode(b"Password:").decode()); word = self.rfile.readline().decode().strip(); known = (user, base64.b64decode(word)) == (b"me@shop.example", b"pass:w@rd") and not s.echo
                self.say("235 hi" if known else f"535 5.7.8 no: {word}" if s.echo else "535 no")
            elif not known and word in ("MAIL", "RCPT", "DATA"): self.say("530 who are you?")
            elif word == "MAIL" and mail_from: self.say("503 one at a time")
            elif word == "MAIL": mail_from = line; self.say("553 5.7.1 not your address" if s.refuse else "250 ok")
            elif word == "RCPT":
                to = line[9:-1]
                self.say({"never": f"550 5.1.1 <{to}>: nobody here", "later": f"451 <{to}> later", "relay": f"554 5.7.1 <{to}>: not for you", "limit": f"550 5.4.5 <{to}>: too much mail today", "moved": f"251 will send it to <{to}>"}.get(to[:5], "250 ok"))
            elif word == "DATA":
                self.say("354 go on"); text = b""
                while (l := self.rfile.readline()) not in (b".\r\n", b""): text += l
                if not l: return  # Whoever sent it is gone, and half a mail is none.
                s.go_on.wait(9) if to.startswith("slow@") else time.sleep(s.pace)
                s.got.append((to, mail_from, email.message_from_bytes(text, policy=email.policy.default), text)); mail_from = None; self.say("250 kept")
            elif word == "QUIT": self.say("221 bye"); return
            else: self.say("250 ok" if word == "RSET" else "500 what?")
class Mailbox(socketserver.ThreadingTCPServer):
    allow_reuse_address = daemon_threads = True
def post(host="127.0.0.1", port=0, starttls=None, tls=None, ways="LOGIN PLAIN"):
    s = Mailbox((host, port), Post); s.got, s.heard, s.starttls, s.ways, s.refuse, s.sly, s.pace = [], [], starttls, ways, False, False, 0
    s.echo = False  # Whether it repeats a name and password that it does not like.
    s.go_on = threading.Event()  # Until then, it thinks about what is for `slow@`.
    if tls: s.socket = tls.wrap_socket(s.socket, server_side=True)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s

ME = "me%40shop.example:pass:w%40rd"
def app(hub_port, post_port, **env):
    return Server(APP, **{"OP_THREADS": 2, "OP_PROXIES": 1, "APP_HUB_URL": f"http://127.0.0.1:{hub_port}/v1/", "OP_MAIL": f"smtp://{ME}@127.0.0.1:{post_port}", "OP_MAIL_FROM": "The Shöp <hi@shop.example>", "OP_URL": "https://shop.example", **env})
def files(parts, mark="mark-1"):
    """What a browser sends for a form with files. A file is (name, kind, bytes)."""
    out = b""
    for name, v in parts:
        head = f'Content-Disposition: form-data; name="{name}"' + (f'; filename="{v[0]}"\r\nContent-Type: {v[1]}' if isinstance(v, tuple) else "")
        out += f"--{mark}\r\n{head}\r\n\r\n".encode() + (v[2] if isinstance(v, tuple) else v.encode()) + b"\r\n"
    return {"raw": out + f"--{mark}--\r\n".encode(), "headers": {"Content-Type": f"multipart/form-data; boundary={mark}"}}
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")

# ---- the checks ----
def headers_and_cookies(s):
    seen = lambda **k: json.loads(s.ask("GET", "/seen", **k)[1])
    check("headers", seen(headers={"User-Agent": "Tést".encode("latin-1"), "X-Same": " a "}) == {"agent": "-", "same": "a", "theme": "-"} and seen(headers={"User-Agent": "Firefox"})["agent"] == "Firefox")
    kept = lambda path: s.ask("GET", path)[2].getheader("cache-control")
    check("caches do not keep what depends on the visitor", [kept(p) for p in ("/agent", "/theme", "/hello", "/key", "/confirm?token=x")] == ["private, no-store"] * 4 + [None], [kept(p) for p in ("/agent", "/theme", "/hello", "/key", "/confirm?token=x")])
    code, _, r = s.ask("POST", "/theme", {"theme": "dark; b=é\r\nX: 1"})
    line = r.getheader("set-cookie")
    check("a cookie", code == 303 and line == "__Host-theme=dark%3B%20b%3D%C3%A9%0D%0AX%3A%201; Path=/; Max-Age=31536000; Secure; HttpOnly; SameSite=Lax" and r.getheader("x") is None, (code, line))
    check("comes back", seen(headers={"Cookie": "theme=no; " + line.split(";")[0]})["theme"] == "dark; b=é\r\nX: 1")
    code, _, r = s.ask("POST", "/theme", {"theme": "x", "fail": "on"})
    _, _, x = s.ask("POST", "/theme", {"theme": "dark"}, headers={"Op-Live": "1"})
    check("a form that our script sends hears where it leads, also in a program without pages that change", x.status == 204 and x.getheader("op-to") == "/seen", x.getheaders())
    check("no cookie when it fails", code == 400 and r.getheader("set-cookie") is None, r.getheaders())
    check("a cookie that is too long", s.ask("POST", "/theme", {"theme": "é" * 600})[0] == 400)
    r = s.ask("POST", "/theme/forget", {})[2]
    check("a cookie is removed, and said once", [v for k, v in r.getheaders() if k.lower() == "set-cookie"] == ["__Host-theme=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax"], r.getheaders())
    check("what depends on the visitor is not kept for others", "no-store" in s.ask("GET", "/seen")[2].getheader("cache-control"))
    speaks = lambda l: "Hallo" in s.ask("GET", "/hello", headers={"Accept-Language": l})[1]
    check("the language of the browser", [speaks(l) for l in ("nl-BE,nl;q=0.9,en;q=0.8", "de,en;q=0.5", "x" * 3000, "")] == [True, False, False, False])
    key = lambda k: s.ask("GET", "/key", headers={"Authorization": k} if k else {})[1]
    check("a key in a header", [key(f"Bearer {HOOK_KEY}"), key("Bearer x"), key("Basic x"), key(None)] == ["true", "false", '"none"', '"none"'])

def mac(*parts, key=HOOK_KEY.encode()): return hmac.new(key, b"".join(p if isinstance(p, bytes) else str(p).encode() for p in parts), hashlib.sha256)
def hooks(s, p):
    body = lambda id, **more: json.dumps({"type": "paid", "id": id, "data": {"the-note": "a", "amount": 5, **more}, "extra": None}).encode()
    def stripe(b, at=None, key=HOOK_KEY.encode(), to="/hooks/stripe", more={}):
        at = int(at or time.time())
        return s.ask("POST", to, raw=b, headers={"Content-Type": "application/json; charset=utf-8", "Stripe-Signature": f"t={at},v1={'0' * 64},v1={mac(at, '.', b, key=key).hexdigest()}", **more})
    first = stripe(body("e1"))
    check("a signed message", first[0] == 200 and s.sql("select kind || note from message") == "paida", first[:2])
    check("that comes twice", stripe(body("e1"))[1] == '"again"' and s.sql("select count(*) from message") == "1")
    wrong = [stripe(body("e2"), key=b"x"), stripe(body("e2"), at=time.time() - 400), stripe(body("e2"), at=time.time() + 400), s.ask("POST", "/hooks/stripe", raw=body("e2"), headers={"Content-Type": "application/json"}),
             stripe(body("e2"), more={"stripe-signature": f"t={int(time.time())},v1={mac(int(time.time()), '.', body('e1')).hexdigest()}"})]
    check("wrong, old, early and missing signatures", [w[0] for w in wrong] == [400] * 5 and s.sql("select count(*) from message") == "1", [w[:2] for w in wrong])
    check("what is signed is what counts", stripe(b'{"id": 5}')[0] == 400 and stripe(b"")[0] == 400)
    # A service calls from one address, and a shop can sell much in five minutes.
    codes = [stripe(body(f"m{i}", to="seller@example.com"))[0] for i in range(14)]
    check("a service may cause much mail", codes == [200] * 14 and len(mail_to(p, "seller@example.com", 14)) == 14, codes)
    form, at = b"id=s1&type=slash+%26", int(time.time())
    slack = lambda b, sig: s.ask("POST", "/hooks/slack", raw=b, headers={"Content-Type": "application/x-www-form-urlencoded", "X-Slack-Request-Timestamp": str(at), "X-Slack-Signature": "v0=" + sig})[0]
    check("the way of Slack", [slack(form, mac("v0:", at, ":", form).hexdigest()), slack(form + b"&x=1", mac("v0:", at, ":", form).hexdigest())] == [200, 400] and s.sql("select kind from message where key = 's1'") == "slash &")
    std = lambda id, signed: s.ask("POST", "/hooks/standard", raw=body(id), headers={"Content-Type": "application/json", "webhook-id": signed, "webhook-timestamp": str(at), "webhook-signature": "v1," + base64.b64encode(mac("m1.", at, ".", body(id)).digest()).decode()})[0]
    check("the way of many", [std("w1", "m1"), std("w2", "m2")] == [200, 400])
    own = lambda sig: s.ask("POST", "/hooks/hub", raw=body("h"), headers={"Content-Type": "application/json", "X-Hub-Signature-256": sig})
    good = own("sha256=" + mac(body("h")).hexdigest())
    check("a header of its own, and names of others", (good[0], json.loads(good[1])) == (200, {"id": "h", "type": "paid", "data": {"the-note": "a", "to": None}}) and own("sha256=" + "0" * 64)[0] == 400, good[:2])
    def timed(id, at, sent=None, key=HOOK_KEY.encode(), way=lambda m: m.hexdigest(), **more):
        return s.ask("POST", "/hooks/timed", raw=body(id), headers={"Content-Type": "application/json", "X-Shop-Time": str(sent or at), "X-Shop-Signature": way(mac(at, ".", body(id), key=key)), **more})[0]
    good = [timed("t1", at), timed("t2", at - 250, way=lambda m: "sha256=" + m.hexdigest()), timed("t3", at, way=lambda m: base64.b64encode(m.digest()).decode())]
    wrong = [timed("t4", at - 400), timed("t4", at + 400), timed("t4", at - 400, sent=at), timed("t4", at, key=b"x"), timed("t4", at, sent="now"), timed("t4", at, way=lambda m: ""), timed("t4", at, way=lambda m: mac(body("t4")).hexdigest())]
    check("the time in a header of its own", (good, wrong) == ([200] * 3, [400] * 7) and s.sql("select count(*) from message where key like 't_'") == "3", (good, wrong))
    # Files come in later, so a signature for nothing at all would fit them.
    sent = files([("id", "x"), ("type", "y")])
    code, said, _ = s.ask("POST", "/hooks/slack", raw=sent["raw"], headers={**sent["headers"], "X-Slack-Request-Timestamp": str(at), "X-Slack-Signature": "v0=" + mac("v0:", at, ":", b"").hexdigest()})
    check("files are never signed", code == 400 and "JSON or a plain form" in said, said)
    check("names of others in a form", s.ask("POST", "/kinds", {"type": "a", "many[]": ["1", "2"]})[1] == '["a","2"]' and "many[][0] must be" in s.ask("POST", "/kinds", {"type": "a", "many[]": ["x"]})[1], s.ask("POST", "/kinds", {"type": "a", "many[]": ["x"]})[1])
    mixed = lambda **v: s.ask("POST", "/mixed", raw=json.dumps({"id": "17", "price": 19.99, "other": "5", **v}).encode(), headers={"Content-Type": "application/json"})
    check("ids as text, and amounts as numbers", mixed()[1] == mixed(id=17, price="19.99")[1] == '{"id":17,"maybe":null,"price":"19.99","other":"5.00"}' and [mixed(**w)[0] for w in ({"id": "x"}, {"id": ""}, {"id": "0"}, {"id": "17.5"}, {"id": None}, {"price": 1.999}, {"maybe": ""})] == [400] * 7, mixed())
    page = s.ask("GET", "/kinds?type=%22b")[1]
    check("and in an address", 'value="&quot;b"' in page and "/kinds?type=%22b" in page, page)

class Visitor:
    """Someone at an address of their own, because the program counts what each asks for."""
    ips = itertools.count(1)
    def __init__(self, s): self.s, self.ip = s, f"10.0.0.{next(self.ips)}"
    def __call__(self, method, path, form=None, cookie=None): return self.s.ask(method, path, form, cookie, headers={"X-Forwarded-For": self.ip})
def mail_to(p, who, n=1):
    until(lambda: len([m for m in p.got if m[0] == who]) >= n)
    return [m for m in p.got if m[0] == who]
def key_in(m): return re.search(r"token=([0-9a-f]{64})", m[2].get_body(("plain",)).get_content())[1]

def accounts(s, p):
    v = Visitor(s)
    code, _, r = v("POST", "/register", {"email": "Ann@Example.com", "password": "correct horse"})
    ann = token(r)
    got = mail_to(p, "ann@example.com")
    check("signing up sends mail", code == 200 and len(got) == 1 and v("GET", "/me", cookie=ann)[1] == '["ann@example.com","-","-"]', (code, got))
    m, key = got[0][2], key_in(got[0])
    check("what is in the mail", (str(m["subject"]), str(m["from"]), str(m["to"]), got[0][1]) == ("Welcome, Ann", "The Shöp <hi@shop.example>", "ann@example.com", "MAIL FROM:<hi@shop.example>") and m["date"] and "@shop.example>" in m["message-id"], m.items())
    plain, page = m.get_body(("plain",)).get_content(), m.get_body(("html",)).get_content()
    check("links in it are whole", f"Is this your address? Yes (https://shop.example/confirm?token={key})" in plain and f'<a href="https://shop.example/confirm?token={key}">Yes</a>' in page, (plain, page))
    check("only the hash of a token is stored", s.sql(f"select count(*) filter (where hash = sha256('{key}')), count(*) from op_token") == "1|1")
    check("looking at the link changes nothing", v("GET", f"/confirm?token={key}")[0] == 200 and v("GET", "/me", cookie=ann)[1][:21] == '["ann@example.com","-')
    check("a token for something else", v("POST", "/reset", {"token": key, "password": "other password"})[0] == 404)
    check("a token works once", [v("POST", "/confirm", {"token": key}, ann)[:2], v("POST", "/confirm", {"token": key}, ann)[0], v("GET", "/me", cookie=ann)[1]] == [(200, "1"), 404, '["ann@example.com","confirmed","-"]'])
    again = Visitor(s)
    check("no mail for an address that is taken", again("POST", "/register", {"email": "ann@example.com", "password": "correct horse"})[0] == 404 and s.sql("select count(*) from op_mail where recipient = 'ann@example.com'") == "0")

    # A password that someone forgot.
    times = {}
    for who in ("ann@example.com", "nobody@example.com"):
        start = time.time(); code, text, _ = v("POST", "/forgot", {"email": who}); times[who] = (time.time() - start, code, text)
    (a, *x), (b, *y) = times.values()
    check("nobody learns who has an account", x == y and x[0] == 200 and all(t > 0.29 and t % 0.3 < 0.15 for t in (a, b)), times)
    key = key_in(mail_to(p, "ann@example.com", 2)[1])
    check("a token of a request that failed still works", v("POST", "/reset/fail", {"token": key})[0] == 400 and s.sql("select count(*) from op_token") == "1")
    other = token(v("POST", "/register", {"email": "bo@example.com", "password": "correct horse"})[2])
    code, _, r = v("POST", "/reset", {"token": f" {key}\n", "password": "a new password"})
    check("a new password", code == 200 and v("GET", "/me", cookie=token(r))[0] == 200 and v("GET", "/me", cookie=ann)[0] == 401 and v("GET", "/me", cookie=other)[0] == 200, code)
    check("made-up and empty tokens", [v("POST", "/reset", {"token": t, "password": "a new password"})[0] for t in ("0" * 64, "", "x", key)] == [404] * 4)
    # Old, and for the old address.
    ann = token(r); v = Visitor(s)
    ask = lambda n: (v("POST", "/forgot", {"email": "ann@example.com"}), key_in(mail_to(p, "ann@example.com", n)[-1]))[1]
    key = ask(3); s.sql("update op_token set expires = now() - interval '1 second' where purpose = 'reset password'")
    check("an old token", v("POST", "/reset", {"token": key, "password": "a new password"})[0] == 404)
    key = ask(4); before = s.sql("select count(*) from op_token t join \"user\" u on u.id = t.user_id where email = 'ann@example.com'")
    check("a new address ends the tokens of the old one", v("POST", "/email", {"email": "ann2@example.com"}, ann)[1] == "1" and v("POST", "/reset", {"token": key, "password": "a new password"})[0] == 404 and before == "1", before)
    check("and only those", s.sql("select count(*) from op_token") == "1" and v("GET", "/me", cookie=ann)[0] == 200)
    # An address that somebody wants to have.
    wants = lambda to: (v("POST", "/email/ask", {"email": to}, ann), key_in(mail_to(p, to)[-1]))[1]
    mine, hers = wants("ann3@example.com"), wants("eve@example.com")
    check("what a token is for", s.sql("select purpose from op_token where purpose like 'change%' order by id") == "change address to {ann3%40example.com}\nchange address to {eve%40example.com}")
    use = lambda key, to, who=ann: v("POST", "/email/confirm", {"token": key, "email": to}, who)[0]
    check("a new address is only for who asked for it", [use(mine, "ann3@example.com", who) for who in (None, other)] == [401, 403] and "ann2@example.com" in v("GET", "/me", cookie=ann)[1])
    check("a token for one address does not fit another", [use(mine, "eve@example.com"), use(mine, "ann3%40example.com@x.y"), use(hers, "ann3@example.com")] == [404] * 3 and "eve@example.com" in v("GET", f"/email?token={hers}&email=eve%40example.com")[1])
    check("a new address counts once it is confirmed", [use(mine, "Ann3@example.com"), use(hers, "eve@example.com")] == [200, 404] and "ann3@example.com" in v("GET", "/me", cookie=ann)[1], v("GET", "/me", cookie=ann)[1])
    # The same token many times at once.
    key = wants("ann4@example.com")
    with concurrent.futures.ThreadPoolExecutor(12) as ex: codes = sorted(ex.map(lambda _: use(key, "ann4@example.com"), range(12)))
    check("a token works once, also for many at the same moment", codes == [200] + [404] * 11, codes)
    said = [v("POST", "/email/ask", {"email": "victim@example.com"}, ann)[:2] for _ in range(12)]
    got = len(mail_to(p, "victim@example.com", 10)); time.sleep(0.3)
    check("nobody fills the mailbox of someone else, and the program knows", said == [(200, '"sent"')] * 10 + [(200, '"too many"')] * 2 and got == 10 == len(mail_to(p, "victim@example.com")) and s.said().count("already got 10") == 2, (said, got))
    # Old ones go. The others stay, because a stranger can ask for as many as it takes.
    s.sql("insert into op_token (hash, user_id, purpose, expires) select sha256(n::text::bytea), (select id from \"user\" where email = 'bo@example.com'), 'x', now() + n * interval '1 hour' from generate_series(-29, 30) n")
    v("POST", "/forgot", {"email": "bo@example.com"})
    left = s.sql("select count(*) from op_token t join \"user\" u on u.id = t.user_id where email = 'bo@example.com'")
    check("a token ends when its time is up, and not before", left == "32", left)

def while_it_waits(s, table, change, ask):
    """Whoever adds a row to the table has to wait, and meanwhile something changes."""
    busy = Holding(s.db, f"lock table {table} in share mode")
    with concurrent.futures.ThreadPoolExecutor() as ex:
        r = ex.submit(ask); 
        # Whatever happens, it lets go of the table, or everything after this would wait for it.
        try: waits = until(lambda: busy.waiting() == 1)
        finally: busy.done(change)
        if not waits: raise RuntimeError(f"Nobody waited for {table}, so this shows nothing: {r.result()[:2]}")
        return r.result()

def passwords(s, p):
    """A session and a token belong to the password that was there when they were made."""
    def join(who):
        v = Visitor(s); return v, {"email": who}, token(v("POST", "/register", {"email": who, "password": "correct horse"})[2])
    change = lambda who: f"update \"user\" set password = password || 'x' where email = '{who['email']}'"
    v, fay, session = join("fay@example.com"); mail_to(p, "fay@example.com")
    v("POST", "/forgot", fay); key = key_in(mail_to(p, "fay@example.com", 2)[-1]); before = v("GET", "/me", cookie=session)[0]
    s.sql(change(fay))
    check("with another password, they end", before == 200 and v("GET", "/me", cookie=session)[0] == 401 and v("POST", "/reset", {"token": key, "password": "a new password"})[0] == 404)
    v, gus, _ = join("gus@example.com")
    r = while_it_waits(s, "op_session", change(gus), lambda: v("POST", "/login", {**gus, "password": "correct horse"}))
    check("nobody signs in with a password that changes at that moment", r[1] == "true" and v("GET", "/me", cookie=token(r[2]))[0] == 401, r[:2])
    v, hal, session = join("hal@example.com"); mail_to(p, "hal@example.com")
    r = while_it_waits(s, "op_token", change(hal), lambda: v("POST", "/email/ask", {"email": "thief@example.com"}, session))
    check("nor makes a token then", r[0] == 401 and s.sql("select count(*) from op_token where purpose like '%thief%'") == "0", r[:2])
    s.sql("create table how (purpose text, saved text); create function look() returns trigger language plpgsql as $$ begin insert into how values (new.purpose, current_setting('synchronous_commit')); return null; end $$; create constraint trigger look after insert on op_token deferrable initially deferred for each row execute function look()")
    v("POST", "/forgot", {"email": "ann3@example.com"}); v("POST", "/forgot", gus); r = s.sql("select distinct saved from how where purpose = 'reset password'"); s.sql("drop trigger look on op_token")
    check("what is confirmed is on the disk, also if the answer always takes the same time", r == "on", r)

def signing_in(s, p):
    """How long it lasts, and doing it with a link instead of a password."""
    v, dee = Visitor(s), {"email": "dee@example.com"}
    left = lambda t: s.sql(f"select round(extract(epoch from expires - now()) / 3600) from op_session where token = sha256('{t}')")
    line = lambda r: re.sub("[0-9a-f]{64}", "(token)", r.getheader("set-cookie") or "")
    SHORT, LONG = "__Host-session=(token); Path=/; Secure; HttpOnly; SameSite=Lax", "__Host-session=(token); Path=/; Max-Age=2592000; Secure; HttpOnly; SameSite=Lax"
    def sees(r): return [line(r[2]), left(token(r[2])), v("GET", "/me", cookie=token(r[2]))[0]]
    joined = v("POST", "/join", dee); key = key_in(mail_to(p, "dee@example.com")[0]); box = v("GET", f"/enter?token={key}")[1]
    check("the box is not ticked by the site", joined[:2] == (200, "true") and "checkbox" in box and "checked" not in box, (joined[:2], box))
    first = v("POST", "/enter", {"token": key})
    check("a link signs in, until the browser closes", first[:2] == (200, '"in"') and sees(first) == [SHORT, "16", 200], (first[:2], sees(first)))
    check("once", v("POST", "/enter", {"token": key})[0] == 404 and v("POST", "/enter", {"token": "0" * 64})[0] == 404)
    # Nobody gets into it with a password, also not with what the database has.
    kept = s.sql("select password from \"user\" where email = 'dee@example.com'")
    said = [v("POST", "/login", {**dee, "password": w})[1] for w in (kept, kept[1:], "!", "")]
    check("an account without a password", said == ["false"] * 4 and re.fullmatch("![0-9a-f]{32}", kept) is not None, (said, kept))
    link = lambda n, w=v: (w("POST", "/link", dee), key_in(mail_to(p, "dee@example.com", n)[-1]))[1]
    long = v("POST", "/enter", {"token": link(2), "remember": "on"})
    check("or for 30 days, if they want that", sees(long) == [LONG, "720", 200], sees(long))
    more = v("POST", "/stay", {}, token(first[2]))
    check("and someone who is there can still say so", sees(more) == [LONG, "720", 200], sees(more))
    new = v("POST", "/enter/new", {"token": link(3), "password": "correct horse"})
    check("a new password ends the other sessions, and not the one that starts with it", sees(new) == [SHORT, "16", 200] and [v("GET", "/me", cookie=token(r[2]))[0] for r in (first, long, more)] == [401] * 3, sees(new))
    codes = [sees(v("POST", "/login", {**dee, "password": "correct horse", **with_box})) for with_box in ({}, {"remember": "on"})]
    check("the same with a password", codes == [[SHORT, "16", 200], [LONG, "720", 200]], codes)
    # The password changes between the token and the session.
    key, sessions = link(4, Visitor(s)), lambda: s.sql("select count(*) from op_session x join \"user\" u on u.id = x.user_id where email = 'dee@example.com'"); before = sessions()
    r = while_it_waits(s, "op_session", "update \"user\" set password = password || 'x' where email = 'dee@example.com'", lambda: v("POST", "/enter", {"token": key}))
    check("a link does not sign in when the password changes at that moment", (r[0], line(r[2]), sessions()) == (401, "", before), (r[:2], line(r[2]), before, sessions()))
    # Someone signs up with the address of someone else, and waits until that one confirms it.
    sly, vic, wes = Visitor(s), {"email": "vic@example.com"}, {"email": "wes@example.com", "password": "correct horse"}
    theirs = token(sly("POST", "/register", {**vic, "password": "a sly password"})[2]); key = key_in(mail_to(p, "vic@example.com")[0])
    hers = token(v("POST", "/register", wes)[2])
    codes = [v("POST", "/confirm", {"token": key})[0], v("POST", "/confirm", {"token": key}, hers)[0], v("POST", "/confirm/here", {"token": key, "password": "not this one"})[0]]
    check("a link alone does not confirm what someone else made", codes == [401, 403, 400] and sly("GET", "/me", cookie=theirs)[1] == '["vic@example.com","-","-"]', codes)
    ask = lambda n: (Visitor(s)("POST", "/link", vic), key_in(mail_to(p, "vic@example.com", n)[-1]))[1]
    came = v("POST", "/enter", {"token": ask(2)})
    check("who reads the mail gets the account, and the other one is out", came[:2] == (200, '"in"') and v("GET", "/me", cookie=token(came[2]))[1] == '["vic@example.com","confirmed","-"]' and sly("GET", "/me", cookie=theirs)[0] == 401 and sly("POST", "/login", {**vic, "password": "a sly password"})[1] == "false", came[:2])
    v("POST", "/enter/new", {"token": ask(3), "password": "my own password"}); v("POST", "/enter", {"token": ask(4)})
    check("and a password of their own stays", v("POST", "/login", {**vic, "password": "my own password"})[1] == "true")
    r = v("POST", "/confirm/here", {"token": key_in(mail_to(p, "wes@example.com")[0]), "password": "correct horse"})
    check("with the password, it is confirmed on any device", r[:2] == (200, "1") and v("GET", "/me", cookie=hers)[1] == '["wes@example.com","confirmed","-"]', r[:2])
    # Whether mail was left out would tell a stranger who has an account.
    with concurrent.futures.ThreadPoolExecutor(8) as ex: said = list(ex.map(lambda who: Visitor(s)("POST", "/link", {"email": who})[:2], ["dee@example.com"] * 12 + ["nobody@example.com"] * 2))
    check("a stranger does not learn that mail was left out", said == [(200, "true")] * 14 and len(mail_to(p, "dee@example.com", 10)) == 10, said)

def other_letters(s, p):
    """Mail servers know `bücher.example` by another name, and so does the program."""
    v, KNOWN = Visitor(s), "ute@xn--bcher-kva.example"
    code, _, r = v("POST", "/register", {"email": "Ute@B\u00dcCHER.example", "password": "correct horse"})
    got = mail_to(p, KNOWN)
    check("an address with other letters after the @", code == 200 and len(got) == 1 and str(got[0][2]["to"]) == KNOWN and KNOWN in v("GET", "/me", cookie=token(r))[1], (code, [m[0] for m in p.got][-3:]))
    said = [v("POST", "/login", {"email": e, "password": "correct horse"})[1] for e in ("ute@b\u00fccher.example", "ute@bu\u0308cher.example", KNOWN)]
    check("is the same person, however it is typed", said == ["true"] * 3 and v("POST", "/register", {"email": "ute@b\u00fccher.example", "password": "correct horse"})[0] == 404, said)
    bad = [v("POST", "/login", {"email": e, "password": "x"})[0] for e in ("\u00fcte@example.com", "a@\u2615.example", "a@b\u200d\u00fc.example", "a@\u00fc")]
    check("what cannot be one is refused", bad == [400] * 4, bad)
    team = lambda **t: s.ask("POST", "/teams", js=t)
    check("in JSON too", team(mails=["A@\u00fc.example", "b@example.com"], boss="c@\u00fc.example")[1] == '["a@xn--tda.example","b@example.com"]' and s.ask("GET", "/teams?boss=C%40%C3%BC.example")[1] == '["a@xn--tda.example,b@example.com"]' and team(mails=["\u00fc@example.com"])[0] == 400, team(mails=["A@\u00fc.example"]))
    # What an older version saved as it was typed, without a rule for it in the database. One of them
    # signed up again as mail servers write it. This has a database of its own, because no server starts
    # on one without these rules.
    db = f"{s.db}_old"; new_database(db); sql = lambda q: psql(db, q)
    migrate = lambda: subprocess.run([APP, "migrate"], env={**s.env, "DATABASE_URL": s.env["DATABASE_URL"].replace(f"/{s.db}", f"/{db}")}, capture_output=True, text=True)
    migrate(); sql("do $$ declare r record; begin for r in select conrelid::regclass t, conname n from pg_constraint where conname ~ '^op_ck_[0-9a-f]{16}_(user_email|team_mails|team_boss)' loop execute format('alter table %s drop constraint %I', r.t, r.n); end loop; end $$")
    sql("insert into \"user\" (email, password) values ('old@b\u00fccher.example', 'x'), ('two@b\u00fccher.example', 'x'), ('two@xn--bcher-kva.example', 'x')")
    sql("insert into team (mails, boss) select array['x@\u00fc.example', 'y@example.com'], 'z@\u00fc.example' from generate_series(1, 2500)")
    r = migrate(); two = sql("select id from \"user\" where email = 'two@b\u00fccher.example'")
    who = sql("select string_agg(email, ' ' order by email collate \"C\") from \"user\" where password = 'x' and email ~ '^(old|two)@'")
    check("an update writes older ones in the same way", who == "old@xn--bcher-kva.example two@b\u00fccher.example two@xn--bcher-kva.example", (r, who))
    left = sql("select count(*), count(distinct mails), min(mails::text), min(boss) from team where mails[2] = 'y@example.com'")
    check("in lists too, and in many rows", left == "2500|1|{x@xn--tda.example,y@example.com}|z@xn--tda.example", left)
    check("and says which one it could not", r.returncode == 1 and f"row {two} stays as it is, because another row has the same mail address" in r.stderr and f"user.email is violated by some row, like the one with the id {two}. Correct" in r.stderr and "example" not in r.stderr, (r.stderr, two))
    sql(f"delete from \"user\" where id = {two}"); r = migrate()
    check("without that one, the database has a rule for them", r.returncode == 0 and sql("select count(*) from pg_constraint where convalidated and conname ~ '^op_ck_[0-9a-f]{16}_(user_email|team_mails|team_boss)'") == "3", r)
    bad = ["update \"user\" set email = 'a@b\u2615.example'", "update \"user\" set email = 'no address'", "update team set mails = array['a@example.com', 'b']", "update team set boss = 'x y@example.com'", f"update team set boss = '{'a' * 60}@{'b' * 60}.{'c' * 60}.{'d' * 60}.{'e' * 20}'"]
    said = [sql(f"do $$ begin {b}; raise exception 'saved'; exception when check_violation then null; end $$; select 'refused'") for b in bad]
    check("and nobody else can save something else", said == ["refused"] * 5, said)

def mailing(s, p):
    v = Visitor(s)
    code = [v("POST", "/contact", {"from": "eve@example.com", "text": "<b>Hi</b> " + "é" * 60 + "\r\n.\r\n", "fail": f})[0] for f in ("on", "")]
    got = mail_to(p, "office@shop.example")
    time.sleep(0.3)
    check("no mail about what did not happen", code == [400, 200] and len(mail_to(p, "office@shop.example")) == 1, code)
    m = got[0][2]
    check("nothing in it becomes a header", str(m["subject"]) == "From eve@example.com Bcc: x@example.com" and m["bcc"] is None, m.items())
    check("nor markup", "&lt;b&gt;Hi&lt;/b&gt;" in m.get_body(("html",)).get_content() and "<b>Hi</b>" in m.get_body(("plain",)).get_content() and 'href="mailto:eve%40example.com"' in m.get_body(("html",)).get_content())
    check("lines are short", max(map(len, got[0][3].split(b"\r\n"))) <= 78 and b"\n" not in got[0][3].replace(b"\r\n", b""))
    codes = [v("POST", "/forgot", {"email": f"n{i}@example.com"})[0] for i in range(10)]
    check("a visitor cannot ask for much mail", codes == [200] * 8 + [429] * 2, codes)
    with concurrent.futures.ThreadPoolExecutor(13) as ex: codes = list(ex.map(lambda i: Visitor(s)("POST", "/ask", {"text": f"question {i}"})[0], range(13)))
    check("whoever runs the site gets everything", codes == [200] * 13 and len(mail_to(p, "office@shop.example", 14)) == 14, (codes, len(mail_to(p, "office@shop.example"))))
    # An address that many ask mail for.
    s.sql("insert into \"user\" (email, password) values ('many@example.com', 'x')")
    with concurrent.futures.ThreadPoolExecutor(30) as ex: codes = list(ex.map(lambda _: Visitor(s)("POST", "/forgot", {"email": "many@example.com"})[0], range(30)))
    got = mail_to(p, "many@example.com", 10); time.sleep(0.3)
    check("a mailbox is not filled", codes == [200] * 30 and len(got) == 10 == len(mail_to(p, "many@example.com")) and s.said().count("already got 10") == 2 + 20, (codes, len(got)))
    check("and the first link in it still works", Visitor(s)("POST", "/reset", {"token": key_in(got[0]), "password": "a new password"})[0] == 200)
    # What the mail server says about it.
    for who in ("never", "later", "relay", "limit", "moved"): Visitor(s)("POST", "/register", {"email": f"{who}@example.com", "password": "correct horse"})
    done = until(lambda: "cannot be delivered" in s.said() and s.said().count("will be tried again") == 3)
    left = lambda: s.sql("select recipient, tries, due > now() + interval '4 minutes' from op_mail order by 1")
    check("refused for good, and for now", done and until(lambda: left() == "later@example.com|1|t\nlimit@example.com|1|t\nrelay@example.com|1|t") and len(mail_to(p, "moved@example.com")) == 1, (left(), s.said()[-500:]))
    check("the log does not say who", "550 5.1.1 <...>" in s.said() and "example.com" not in s.said().replace("shop.example", ""), s.said()[-500:])
    s.sql("update op_mail set tries = 9, due = now() where recipient like 'later%'")
    check("others go out all the same", Visitor(s)("POST", "/register", {"email": "cy@example.com", "password": "correct horse"})[0] == 200 and len(mail_to(p, "cy@example.com")) == 1)
    check("at some point it stops trying", until(lambda: "this was the last try" in s.said()) and until(lambda: s.sql("select recipient from op_mail order by 1") == "limit@example.com\nrelay@example.com"), s.said()[-500:])

def texts():
    """Messages to a phone, through a service. Whoever gets one with a token has shown that the number is theirs, and nothing about the address."""
    h, p = hub(), post(); s = app(h.server_port, p.server_address[1])
    def join(who):
        v = Visitor(s); return v, token(v("POST", "/register", {"email": who, "password": "correct horse"})[2])
    def last(to):
        """The token in the last message to this number."""
        for m, path, headers, body, _ in reversed(h.seen):
            said = dict(U.parse_qsl(body.decode())) if "urlencoded" in headers["content-type"] else json.loads(body)
            if said["To"] == to: return re.search("token=([0-9a-f]{64})", " ".join(said.values()))[1]
    (v, ann), (w, eve) = join("ann@example.com"), join("eve@example.com")
    said = v("POST", "/phone", {"phone": "+31 6 1"}, ann)[1]; proof = last("+31 6 1")
    check("a token goes out in a message", said == "true" and [r[:2] for r in h.seen] == [("POST", "/v1/messages")] and h.seen[0][2]["x-version"] == "sms", (said, h.seen))
    link = lambda phone: (Visitor(s)("POST", "/text/link", {"phone": phone})[0], last(phone))[1]
    enter = lambda t: Visitor(s)("POST", "/enter/text", {"token": t})
    v("POST", "/forgot", {"email": "ann@example.com"}); by_mail = key_in(mail_to(p, "ann@example.com", 2)[-1])
    first = link("+31 6 1")
    check("a number that nobody confirmed lets nobody in", enter(first)[0] == 403)
    check("what came by text is good for that alone", [Visitor(s)("POST", "/enter", {"token": first})[0], enter(proof)[0], w("POST", "/phone/confirm", {"token": proof}, eve)[0], v("POST", "/confirm", {"token": proof}, ann)[0]] == [404, 404, 403, 404])
    check("and then it is confirmed", v("POST", "/phone/confirm", {"token": proof}, ann)[1] == "1" and s.sql("select email, confirmed, phone_ok from \"user\" where phone is not null") == "ann@example.com|f|t")
    r = enter(first); again = enter(first)
    check("so now it lets them in, once", r[:2] == (200, '"in"') and token(r[2]) and again[0] == 404, (r[:2], again[:2]))
    # The number can have gone to someone else since.
    old = link("+31 6 1"); v("POST", "/phone", {"phone": "+31 6 2"}, ann)
    check("a token for a number that they had before is worth nothing", enter(old)[0] == 404 and s.sql("select phone_ok from \"user\" where phone = '+31 6 2'") == "f")
    check("and one that came by mail goes on", Visitor(s)("POST", "/reset", {"token": by_mail, "password": "another password"})[0] == 200); ann = token(v("POST", "/login", {"email": "ann@example.com", "password": "another password"})[2])
    h.seen.clear()
    # However they write the number, because for the service it is the same one.
    codes = [w("POST", "/text", {"phone": phone}, eve)[1] for phone in ["+31 6 9", "+3169", "0031-6.9", "(+31) 6/9"] * 3]
    check("nobody fills the phone of someone else", codes == ["[201]"] * 10 + ["[0]"] * 2 and len(h.seen) == 10 and "already got 10 messages" in s.said() and "+31" not in s.said(), (codes, s.said()[-300:]))
    one = Visitor(s); codes = [one("POST", "/text/link", {"phone": f"+31 7 {i}"})[0] for i in range(12)]
    check("or asks for any number of them", codes == [200] * 10 + [429] * 2, codes)
    def takes(phone):
        """The fastest of a few, because a busy computer only makes it slower."""
        def one(): start = time.time(); Visitor(s)("POST", "/text/link", {"phone": phone}); return round((time.time() - start) / .3)
        return min(one() for _ in range(4))
    check("and nobody can tell from the time who has an account", (seen := [takes("+31 6 2"), takes("+31 6 3")]) == [1, 1], seen); s.stop()

def much_mail():
    h, p = hub(), post(); p.pace = 0.05; s = app(h.server_port, p.server_address[1])
    def join(who):
        v = Visitor(s); return v, token(v("POST", "/register", {"email": who, "password": "correct horse"})[2])
    (v, eve), (w, boss) = join("eve@example.com"), join("boss@example.com")
    check("mail goes out by itself", len(mail_to(p, "eve@example.com")) == len(mail_to(p, "boss@example.com")) == 1)
    to = lambda name, n=100: {"to": [f"{name}{i}@example.com" for i in range(n)]}
    code = v("POST", "/invite", to("a"), eve)[0]; join("new@example.com"); mail_to(p, "new@example.com")
    place = [m[0] for m in p.got].index("new@example.com")
    check("someone who sends much does not hold up others", code == 200 and place < 40, (code, place))
    r = v("POST", "/invite", to("b", 2), eve)
    check("nobody writes to everyone", r[0] == 429 and "a lot of mail" in r[1] and s.sql("select count(*) from op_mail where recipient like 'b_@%'") == "0" and "asked for more than 100" in s.said(), r[:2])
    more = [v("POST", "/invite", to(name, 2), eve)[0] for name in "fg"]
    check("and the log says so once", more == [429] * 2 and s.said().count("asked for more than 100") == 1, (more, s.said().count("asked for more than 100")))
    r = v("POST", "/buy/mail", {"item": "ok"}, eve)
    check("but that is no reason to lose what someone paid for", r[:2] == (200, '["not sent"]') and s.sql("select paid from \"order\"") == "t" and len(mail_to(p, "eve@example.com")) == 1, r[:2])
    # Anyone can say that this is their address, until they show that they read its mail.
    p.pace = 0; stranger = w("POST", "/invite/all", to("h"), boss)[0]; w("POST", "/confirm", {"token": key_in(mail_to(p, "boss@example.com")[0])}, boss)
    codes = [w("POST", "/invite/all", to(name), boss)[0] for name in "cde"]
    start = time.time(); done = until(lambda: s.sql("select count(*) from op_mail") == "0", 30)
    check("but who runs the site does", stranger == 403 and codes == [200] * 3 and done, (stranger, codes, len(p.got), time.time() - start))
    more, seen = [["eve@example.com", "boss@example.com", "new@example.com", *sum((to(n)["to"] for n in "acde"), [])], [m[0] for m in p.got]]
    check("one mail for each", sorted(more) == sorted(seen), (sorted(set(more) - set(seen)), sorted({m for m in seen if seen.count(m) > 1}), s.said()[-300:]))
    join("slow@example.com"); until(lambda: p.heard[-1] == "DATA"); join("quick@example.com")
    seen = [len(mail_to(p, "quick@example.com")), len([m for m in p.got if m[0] == "slow@example.com"])]; p.go_on.set()
    check("one that takes long does not hold up others either", seen == [1, 0] and len(mail_to(p, "slow@example.com")) == 1, seen)
    plan = s.sql("select indexdef from pg_indexes where tablename = 'op_mail'")
    check("there is an index to find the next one with", "(due, id)" in plan, plan)
    # After an hour without a mail server, a lot of mail waits for its next try. Nobody reads all of that for each new one.
    s.sql("insert into op_mail (recipient, subject, html, tries, due) select 'w' || n || '@example.com', 'x', '<p>x</p>', 1, now() + interval '20 minutes' from generate_series(1, 20000) n; analyze op_mail")
    read = lambda: int(s.sql("select (select sum(idx_tup_read) from pg_stat_user_indexes where relname = 'op_mail') + seq_tup_read from pg_stat_user_tables where relname = 'op_mail'"))
    asked = lambda: int(s.sql("select idx_scan + seq_scan from pg_stat_user_tables where relname = 'op_mail'"))
    before = read(), asked(); join("last@example.com")
    went = len(mail_to(p, "last@example.com")) == 1 and until(lambda: s.sql("select count(*) from op_mail where tries = 0") == "0") and until(lambda: asked() > before[1])
    check("mail that waits for its next try is not read for each new one", went and read() - before[0] < 2000 and "WHERE (tries = 0)" in plan and "(created)" in plan, (went, read() - before[0], plan))
    s.stop()

def mail_from_jobs():
    h, p = hub(), post(); s = app(h.server_port, p.server_address[1])
    def join(who):
        v = Visitor(s); return v, token(v("POST", "/register", {"email": who, "password": "correct horse"})[2])
    (v, eve), (w, boss) = join("eve@example.com"), join("boss@example.com")
    w("POST", "/confirm", {"token": key_in(mail_to(p, "boss@example.com")[0])}, boss)
    to = lambda name, n: {"to": [f"{name}{i}@example.com" for i in range(n)]}
    got = lambda name: len([m for m in p.got if m[0].startswith(name)])
    left = lambda: s.sql("select count(*) || ' ' || count(*) filter (where tries = 1 and starter like 'person %') from op_job where schedule is null")
    codes = [v("POST", "/later/invite", to("a", n), eve)[0] for n in (97, 6)]
    check("mail from jobs counts for whoever started them", codes == [200] * 2 and until(lambda: got("a") == 100 and left() == "3 3", 40) and s.said().count("and will run again in 1 minute: This is a lot of mail.") == 3, (codes, got("a"), left(), s.said()[-900:]))
    check("together with what they send themselves", v("POST", "/invite", to("b", 1), eve)[0] == 429)
    codes = [w("POST", "/later/all", to(name, 100), boss)[0] for name in "cdh"]
    check("whoever runs the site has no limit there either", codes == [200] * 3 and until(lambda: got("c") + got("d") + got("h") == 300, 20) and left() == "3 3", (codes, got("c"), got("d"), got("h")))
    x = Visitor(s); codes = [x("POST", "/later/write", {"to": f"f{i}@example.com"})[0] for i in range(12)]
    check("nor can a visitor ask for more with a job", codes == [200] * 10 + [429] * 2 and until(lambda: got("f") == 10), (codes, got("f")))
    codes = [Visitor(s)("POST", "/later/write", {"to": "many@example.com"})[0] for _ in range(15)]
    check("and no mailbox is filled", codes == [200] * 15 and until(lambda: s.said().count("already got 10") == 5 and left() == "3 3") and until(lambda: got("many") == 10) and got("many") == 10, (codes, got("many"), left()))
    s.sql("insert into \"user\" (email, password) select 'g' || n || '@example.com', 'x' from generate_series(1, 150) n; update op_job set due = now() where schedule = 'news'")
    x = Visitor(s)("POST", "/later/write", {"to": "wake@example.com"})[0]
    check("what runs by itself writes to everyone", x == 200 and until(lambda: got("g") == 150, 20) and s.sql("select tries from op_job where schedule = 'news' and due > now()") == "0", (got("g"), s.said()[-600:]))
    check("the server with jobs ends in time", s.stop() == 0 and "[later]" not in s.said() and "panicked" not in s.said(), s.said()[-900:])

def paying_in_a_job():
    h = hub(); s = app(h.server_port, 1); more = {k: v for k, v in s.env.items() if k.startswith(("OP_", "APP_"))}
    def buy(item): return s.ask("POST", "/later/buy", {"item": item})[0]
    told = lambda item: len([x for x in h.seen if x[1].endswith("/" + item)])
    left = lambda: s.sql("select string_agg(tries || ' ' || (due > now()), ',') from op_job where schedule is null")
    check("a job pays", buy("ok") == 200 and until(lambda: paid(s) == "ok"), s.said()[-600:])
    buy("gone")
    check("one that fails after that is in the log", until(lambda: left() == "1 true") and paid(s) == "ok" and until(lambda: "did not work, and will run again in 1 minute: the service says no" in s.said()) and s.said().count("it told a service to do something, and then it did not work. When it runs again, it tells the service again") == 1, (left(), s.said()[-900:]))
    s.sql("delete from op_job where schedule is null"); buy("nobody")
    check("one that is over after that says so", until(lambda: "is over, because something is not there" in s.said()) and "told a service to do something, and then something was not there that it asks for with `?`. So it is over," in s.said() and s.said().count("it tells the service again") == 1 and until(lambda: left() == ""), (left(), s.said()[-900:]))
    buy("late"); until(lambda: told("late")); end = s.stop()
    check("a server that stops waits for a job that has paid", end == 0 and paid(s) == "ok,late" and left() == "" and "stops when 1 more jobs are done" in s.said(), (end, paid(s), left(), s.said()[-600:]))
    # The next one is killed while the service takes the money. So nobody knows whether it did.
    s = Server(APP, db=s.db, **more); buy("hold"); until(lambda: told("hold")); s.p.kill(); s.p.wait(); h.go_on.set()
    check("a job is still there when its server was killed", paid(s) == "ok,late" and left() == "1 true", (paid(s), left()))
    s.sql("update op_job set due = now() where schedule is null"); s = Server(APP, db=s.db, **more)
    check("and the next server does it", until(lambda: paid(s) == "ok,late,hold") and told("hold") == 2 and until(lambda: left() == ""), (paid(s), told("hold"), left(), s.said()[-600:]))
    s.stop()

def mail_passwords():
    send = lambda s, who: Visitor(s)("POST", "/register", {"email": who, "password": "correct horse"})[0]
    # The password only goes to a mail server that offers a way to sign in, and one that we know.
    for ways, says in ((None, "does not offer to sign in"), ("CRAM-MD5 GSSAPI", "only offers to sign in with CRAM-MD5 GSSAPI")):
        p = post(ways=ways); s = app(1, p.server_address[1])
        check(f"no password for a mail server that {says[:24]}", send(s, "g@example.com") == 200 and until(lambda: says in s.said()) and "AUTH" not in p.heard and s.sql("select tries from op_mail") == "0", (p.heard, s.said()))
        s.stop(); p.shutdown()
    # Some repeat what they did not like. That must not end up in the log.
    for ways in ("PLAIN", "LOGIN"):
        p = post(ways=ways); p.echo = True; s = app(1, p.server_address[1])
        secrets = [base64.b64encode(x).decode() for x in (b"\0me@shop.example\0pass:w@rd", b"pass:w@rd", b"me@shop.example")]
        done = send(s, "h@example.com") == 200 and until(lambda: "the mail server answers 535 5.7.8 to the" in s.said())
        check(f"the log does not get what a mail server repeats after {ways}", done and not [x for x in secrets if x in s.said()] and "AUTH" in p.heard, s.said())
        s.stop(); p.shutdown()
    # Another program can have written anything into the table of mail.
    p = post(); s = app(1, p.server_address[1])
    s.sql("insert into op_mail (recipient, subject, html, tries, due) values ('big@example.com', 'x', '<p>x</p>', 9223372036854775807, now() - interval '1 hour')")
    check("a row with an impossible number does not hold up all mail", send(s, "i@example.com") == 200 and len(mail_to(p, "i@example.com")) == 1 and until(lambda: s.sql("select count(*) from op_mail") == "0"), s.said())
    s.stop(); p.shutdown()

def mail_server_down():
    closed = post(); port = closed.server_address[1]; closed.shutdown(); closed.server_close()
    s = app(1, port)
    send = lambda n: Visitor(s)("POST", "/register", {"email": f"d{n}@example.com", "password": "correct horse"})[0]
    check("the page works without the mail server", send(1) == 200 and until(lambda: "cannot connect" in s.said()) and s.sql("select tries from op_mail") == "0", s.said())
    p = post(port=port, ways="LOGIN")
    # After it found nobody, it does nothing for 5 seconds. A busy computer gets as long as elsewhere after that.
    code, start = send(2), time.time(); until(lambda: len(p.got) >= 2, 5 + 8); took = time.time() - start
    check("mail waits for the mail server", code == 200 and [len(mail_to(p, f"d{n}@example.com")) for n in (1, 2)] == [1, 1] and until(lambda: s.sql("select count(*) from op_mail") == "0"), (took, p.heard, s.said()))
    # A wrong setting is no reason to throw mail away.
    p.refuse = True; send(3)
    check("mail waits for a better setting", until(lambda: "not your address to the sender" in s.said()) and s.sql("select tries from op_mail") == "1", s.said())
    s.stop(); p.refuse = False
    # Nobody waits for a link of last week.
    s.sql("insert into op_mail (recipient, subject, html, created, due) select n || '@example.com', 'x', '<p>x</p>', now() - n * interval '1 hour', now() - interval '1 hour' from generate_series(47, 49) n")
    s = Server(APP, db=s.db, **{k: v for k, v in s.env.items() if k.startswith(("OP_", "APP_"))})
    done = until(lambda: "2 did not go out in two days" in s.said() and mail_to(p, "47@example.com"))
    check("what is older than two days does not go out", done and [m[0] for m in p.got if m[0][0] == "4"] == ["47@example.com"] and until(lambda: s.sql("select count(*) from op_mail where recipient like '4%'") == "0"), s.said())
    s.stop(); p.shutdown()

def mail_while_the_database_is_away():
    """The mail server has the message. That it is gone from the table can wait, but not for the next try."""
    p = post(); s = app(1, p.server_address[1])
    code = Visitor(s)("POST", "/register", {"email": "slow@example.com", "password": "correct horse"})[0]
    held = until(lambda: "DATA" in p.heard)
    cut = s.sql("select count(pg_terminate_backend(pid)) from pg_stat_activity where datname = current_database() and pid <> pg_backend_pid() and query like 'UPDATE op_mail%'")
    check("the connection for mail is gone while the mail server thinks", code == 200 and held and cut == "1" and s.sql("select tries from op_mail") == "1", (code, cut, p.heard, s.said()))
    p.go_on.set()
    gone = until(lambda: s.sql("select count(*) from op_mail") == "0")
    check("a mail that went out is not kept for another try", gone and len(mail_to(p, "slow@example.com")) == 1 and "is not saved yet" in s.said(), (s.sql("select id, tries, due - now() from op_mail"), s.said()))
    s.stop(); p.shutdown()

def secure_connections():
    safe, plain, odd = hub(19399, TLS), post("127.0.0.2", ways="PLAIN"), post("127.0.0.2", starttls=TLS)
    good, bad = app(1, 1, OP_CA=CA, OP_MAIL=f"smtp://{ME}@127.0.0.2:{odd.server_address[1]}"), app(1, 1, OP_MAIL=f"smtp://{ME}@127.0.0.2:{odd.server_address[1]}")
    check("a service with a certificate that we trust", good.ask("GET", "/safe")[1] == "200" and safe.seen[0][2]["authorization"] == "Basic " + base64.b64encode(f"me:{HUB_KEY}".encode()).decode(), good.said())
    check("and one that we do not", bad.ask("GET", "/safe")[1] == "0" and len(safe.seen) == 1 and "no secure connection" in bad.said(), bad.said())
    join, join2 = [lambda s, who=who: Visitor(s)("POST", "/register", {"email": who, "password": "correct horse"})[0] for who in ("e@example.com", "f@example.com")]
    check("mail over a line that becomes secure", join(good) == 200 and len(mail_to(odd, "e@example.com")) == 1 and odd.heard[:3] == ["EHLO", "STARTTLS", "EHLO"], odd.heard)
    until(lambda: odd.heard[-1] == "QUIT"); odd.sly = True; odd.heard.clear()  # Until then, the same line would do for the next one.
    check("nobody talks before the line is secure", join2(good) == 200 and until(lambda: "someone else is talking" in good.said()) and "AUTH" not in odd.heard and odd.heard.count("EHLO") == 1, (odd.heard, good.said()))
    odd.sly = False; odd.heard.clear()
    check("not with a stranger", join(bad) == 200 and until(lambda: bad.said().count("no secure connection") == 2) and "AUTH" not in odd.heard, (odd.heard, bad.said()))
    good.stop(); bad.stop()
    s = app(1, 1, OP_CA=CA, OP_MAIL=f"smtp://{ME}@127.0.0.2:{plain.server_address[1]}")
    check("not over a line that anyone can read", join(s) == 200 and until(lambda: "Without encryption, no mail is sent" in s.said()) and "AUTH" not in plain.heard, (plain.heard, s.said()))
    s.stop()
    whole = post(tls=TLS)
    s = app(1, 1, OP_CA=CA, OP_MAIL=f"smtps://{ME}@localhost:{whole.server_address[1]}")
    check("mail over a line that is secure from the start", join(s) == 200 and len(mail_to(whole, "e@example.com")) == 1, s.said())
    s.stop()
    late = post(tls=EXPIRED)
    s = app(1, 1, OP_CA=CA, OP_MAIL=f"smtps://{ME}@localhost:{late.server_address[1]}")
    check("not with a certificate that has expired", join(s) == 200 and until(lambda: "certificate expired" in s.said()) and not late.heard, (late.heard, s.said()))
    s.stop()

def silent_mail_server():
    quiet = socket.create_server(("127.0.0.1", 0)); quiet.settimeout(20)
    s = app(1, quiet.getsockname()[1])
    code = Visitor(s)("POST", "/register", {"email": "q@example.com", "password": "correct horse"})[0]
    held = quiet.accept(); start = time.time(); end = s.stop()
    check("a silent mail server does not keep it from stopping", (code, end) == (200, 0) and time.time() - start < 10 and s.sql("select recipient, tries from op_mail") == "q@example.com|0", (code, end, time.time() - start, s.said()))

def starting():
    s = app(1, 1, OP_MAIL="log")
    check("without any mail to send, nobody keeps a connection to the database for it", until(lambda: psql("postgres", f"select count(*) from pg_stat_activity where datname = '{s.db}'") == "0"), s.said())
    check("mail in the log, to try things out", Visitor(s)("POST", "/register", {"email": "l@example.com", "password": "correct horse"})[0] == 200 and until(lambda: "[mail]   Is this your address? Yes (https://shop.example/confirm?token=" in s.said()), s.said())
    s.stop()
    def why(**env):
        r = subprocess.run([APP, "serve"], env={**s.env, "OP_MAIL": f"smtps://{ME}@post.example", **env}, capture_output=True, text=True, timeout=10)
        return r.stdout + r.stderr
    seen = {n: why(**env) for n, env in {"OP_MAIL is not set": {"OP_MAIL": ""}, "OP_MAIL_FROM is not set": {"OP_MAIL_FROM": ""}, "OP_MAIL_FROM has to be": {"OP_MAIL_FROM": "Shop"}, "OP_MAIL has to be": {"OP_MAIL": "smtp://me:pass%@post.example"}, "OP_URL is not set": {"OP_URL": ""},
                                          "OP_CA has to be": {"OP_CA": "/nowhere"}, "the service hub: its address": {"APP_HUB_URL": "http://hub.example"}}.items()}
    said = why(DATABASE_URL=s.env["DATABASE_URL"] + "x", OP_MAIL="log")
    check("why it cannot reach the database", re.search("cannot reach the database: 3D000 .* does not exist", said), said)
    check("nothing starts with something missing", all(n in said and "pass%" not in said and "pass:w" not in said for n, said in seen.items()), seen)

def uploads(s, p):
    send = lambda path="/photos", *parts, **k: s.ask("POST", path, **{**files(parts, **k)})
    code, text, _ = send("/photos", ("title", "Cát"), ("picture", ("C:\\me\\ä %22b%22.png", "text/html", PNG)))
    check("a picture", (code, text) == (200, json.dumps(["Cát", 'ä "b".png', "image/png", str(len(PNG))], ensure_ascii=False, separators=(",", ":"))), (code, text))
    r = s.ask("GET", "/photos/1/file")
    h = dict((k.lower(), v) for k, v in r[2].getheaders())
    whole = lambda path="/photos/1/file", **headers: raw(s, path, **headers)
    check("comes back as it was", whole()[2] == PNG and h["content-type"] == "image/png" and h["x-content-type-options"] == "nosniff" and h["content-disposition"] == "inline; filename=\"_ _b_.png\"; filename*=UTF-8''%C3%A4%20%22b%22.png" and "no-cache" in h["cache-control"] and "default-src 'none'" in h["content-security-policy"], h)
    tag = h["etag"]
    seen = [whole(If_None_Match=tag), whole(Range="bytes=0-3"), whole(Range="bytes=-4"), whole(Range="bytes=999-"), whole(Range="bytes=0-3", If_Range='"x"')]
    check("in parts, or not at all", [(r[0], r[2]) for r in seen] == [(304, b""), (206, PNG[:4]), (206, PNG[-4:]), (416, b""), (200, PNG)] and seen[1][1]["content-range"] == f"bytes 0-3/{len(PNG)}", [r[:2] for r in seen])
    seen = [send("/photos", ("title", "a"), ("picture", v))[:2] for v in (("a.png", "image/png", b"<svg onload=alert(1)>"), ("a.png", "image/png", b""), ("", "application/octet-stream", b""), "text")]
    check("what is no picture", all(r[0] == 400 for r in seen) and "must be a picture" in seen[0][1] and s.sql("select count(*) from op_file") == "1", seen)
    big = PNG + os.urandom(5_000_000 - len(PNG))
    at = time.time(); seen = [send("/photos", ("title", "big"), ("picture", ("b.png", "image/png", b)))[0] for b in (big, big + b"\0", big + b"\0" * (2 << 20))]
    check("up to the limit and not more", seen == [200, 400, 413] and whole("/photos/2/file")[2] == big and time.time() - at < 12, (seen, time.time() - at))
    # It goes out in pieces, and Postgres can only find those without packing it.
    parts = [(0, 0), (59_990, 60_010), (61_439, 61_440), (61_440, 122_879), (61_441, 200_000), (4_000_000, 4_999_999)]
    seen = [whole("/photos/2/file", Range=f"bytes={a}-{b}") for a, b in parts]
    check("any part of a large one", [r[2] == big[a:b + 1] and r[0] == 206 for r, (a, b) in zip(seen, parts)] == [True] * len(parts), [r[:2] for r in seen])
    check("files are stored as they are", s.sql("select attstorage from pg_attribute where attrelid = 'op_file'::regclass and attname = 'data'") == "e")
    code, text, r = s.ask("HEAD", "/photos/2/file")
    check("only the size of it", (code, text, r.getheader("content-length"), r.getheader("content-type")) == (200, "", "5000000", "image/png"), r.getheaders())
    check("the one that the route answers with", (whole("/photos/1/or/2")[2] == PNG, whole("/photos/1/or/2?other=on")[2] == big) == (True, True))
    # An older backup can have another file with this number.
    s.sql("update op_file set created = created + interval '1 second' where id = (select file from photo where id = 1)")
    r = whole(If_None_Match=tag)
    check("another file has another tag", re.fullmatch('"f1-[0-9a-f]+"', tag) and r[0] == 200 and r[1]["etag"] != tag, (tag, r[:2]))
    code, text, _ = send("/scans", ("title", "a"), ("cover", ("c.png", "", PNG)), ("pages", ("1", "", b"a")), ("pages", ("2", "", b"b")))
    check("a form with a name of its own", (code, text) == (200, '["a","a cover","2"]') and send("/scans", ("title", "a"), ("cover", ("c.png", "", b"no picture")))[0] == 400, (code, text))
    # A change to another file, with a kind that nobody should open here.
    r = send("/photos/1", ("picture", ("x.html", "image/png", b"<script>alert(1)</script>")))
    got = whole()
    check("anything else is saved and not shown", r[1] == "1" and got[1]["content-disposition"].startswith("attachment; ") and got[1]["content-type"] == "application/octet-stream" and got[1]["etag"] != tag, got)
    check("a smallest size", send("/photos/1", ("picture", ("x", "x", b"ab")))[0] == 400)
    seen = send("/papers", ("papers", ("a.txt", "text/plain", b"\xef\xbb\xbfhi\r\n--mark-2")), ("papers", ("../b.pdf", "", b"%PDF-1.4\0")))
    check("several files", json.loads(seen[1]) == ["a.txt/application/octet-stream/hi\r\n--mark-2", "b.pdf/application/pdf/-"], seen[:2])
    check("none, too many, and too many bytes", [send("/papers")[1], send("/papers", *[("papers", ("a", "", b"a"))] * 4)[0], send("/papers", ("papers", ("a", "", b"a" * 1001)))[0]] == ["[]", 400, 400])
    check("a form that breaks off", s.ask("POST", "/papers", raw=b"--mark-1\r\nContent-Disposition: form-data; name=\"papers\"; filename=\"a\"\r\n\r\nabc", headers={"Content-Type": "multipart/form-data; boundary=mark-1"})[0] == 400)
    check("files need a form that can have them", s.ask("POST", "/papers", {"papers": "a"})[0] == 400)
    # Only for people with an account.
    ann = token(Visitor(s)("POST", "/register", {"email": "up@example.com", "password": "correct horse"})[2])
    to = files([("avatar", ("me.png", "image/png", PNG))])
    before = s.sql("select count(*) from op_file")
    seen = [s.ask("POST", "/avatar", **to)[0], s.sql("select count(*) from op_file") == before, s.ask("POST", "/avatar", cookie=ann, **to)[1], s.ask("GET", "/avatar", cookie=ann)[2].getheader("cache-control"), s.ask("GET", "/avatar")[0]]
    check("a picture of oneself", seen[:3] == [401, True, "1"] and "private" in seen[3] and seen[4] == 401, seen)
    check("a large one from someone who may not", s.ask("POST", "/avatar", **files([("avatar", ("me.png", "image/png", big))]))[0] == 401)
    check("and none", s.ask("POST", "/avatar", cookie=ann, **files([("avatar", ("", "", b""))]))[1] == "1" and s.ask("GET", "/avatar", cookie=ann)[0] == 404)
    check("the page with the form", 'action="/photos" enctype="multipart/form-data"' in s.ask("GET", "/photos")[1], s.ask("GET", "/photos")[1])
    s.ask("DELETE", "/photos/2")
    check("a file without a row is not there", s.ask("GET", "/photos/2/file")[0] == 404 and s.ask("GET", "/photos/99/file")[0] == 404)
    s.sql("update op_file set created = now() - interval '2 hours'")
    s.sql("insert into op_file (name, kind, data) values ('of a request that is not done', 'x', '')")
    # There are so many that all of them together take longer than a query may.
    s.sql("insert into op_file (name, kind, data, created) select 'many', 'x', '', now() - interval '2 hours' from generate_series(1, 100)")
    s.sql("create function think() returns trigger language plpgsql as $$ begin perform pg_sleep(0.05); return old; end $$; create trigger think before delete on op_file for each row execute function think()")
    again = lambda **env: Server(APP, db=s.db, **{**{k: v for k, v in s.env.items() if k.startswith(("OP_", "APP_"))}, **env})
    more = again(DATABASE_URL=s.env["DATABASE_URL"] + "?options=-c%20statement_timeout%3D3000")
    left = until(lambda: s.sql("select count(*) from op_file") == "2", 60)
    check("files that nothing refers to are removed", left and whole()[0] == 200, (s.sql("select id, name from op_file"), more.said()))
    more.stop()
    s.sql("create or replace function think() returns trigger language plpgsql as $$ begin raise exception 'not today'; end $$; insert into op_file (name, kind, data, created) values ('stays', 'x', '', now() - interval '2 hours')")
    more = again(); check("the log says why something did not work", until(lambda: "stay for now: P0001 not today" in more.said()), more.said()); more.stop()
def raw(s, path, **headers):
    c = http.client.HTTPConnection("127.0.0.1", s.port, timeout=20)
    c.request("GET", path, headers={k.replace("_", "-"): v for k, v in headers.items()})
    r = c.getresponse(); b = r.read(); c.close()
    return r.status, {k.lower(): v for k, v in r.getheaders()}, b

def headers_of_one_call():
    """A token that we sign gives another one, and that goes along with the next calls."""
    h = hub(); keys = APP_KEYS
    forms = {"APP_APP_KEY": [os.environ["APP_APP_KEY"], keys["old"], base64.b64encode(keys["old"].encode()).decode()], "APP_APP_KEY_FILE": ["/tmp/outside-keys/new.pem"]}
    for name, ways in forms.items():
        for value in ways:
            s = app(h.server_port, 1, **{"APP_APP_KEY": "", name: value}); h.seen.clear()
            code, said, _ = s.ask("POST", "/own/access", {"order": "7"})
            seen = [(m, path, {k.lower(): v for k, v in heads.items()}) for m, path, heads, _, _ in h.seen]
            check("calls with headers of their own", (code, said) == (200, "[201,200,200,200]"), (code, said))
            token = seen[0][2]["authorization"].removeprefix("Bearer "); what, signature = token.rsplit(".", 1)
            read = lambda t: base64.urlsafe_b64decode(t + "=" * (-len(t) % 4))
            with open("/tmp/outside-keys/signature", "wb") as f: f.write(read(signature))
            fits = openssl("dgst -sha256 -verify public.pem -signature signature", input=what.encode())
            head, claims = [json.loads(read(t)) for t in what.split(".")]; now = time.time()
            check("a token that openssl finds right", fits.strip() == b"Verified OK" and head == {"alg": "RS256", "typ": "JWT"} and {k: claims[k] for k in ("iss", "n", "may")} == {"iss": 'app "7"', "n": 5, "may": ["read", "write"]}
                  and abs(claims["iat"] - now + 60) < 5 and abs(claims["exp"] - now - 540) < 5 and len(claims) == 5, (fits, head, claims))
            own = [{k: v for k, v in each[2].items() if k in ("authorization", "idempotency-key", "x-n")} for each in seen[1:]]
            check("each header is only in its own call", own == [{"authorization": "token tok_" + "x" * 300, "idempotency-key": "order-7"}, {"x-n": "201"}, {"x-n": "202"}, {}] and all(each[2]["x-version"] == "v2" for each in seen), own)
            if name == "APP_APP_KEY": s.stop()
    n = len(h.seen)
    codes = [s.ask("POST", "/own/access", {"order": o})[0] for o in ("a\r\nX-Other: 1", "a\nb", "é", "\t", "x" * 8001)]
    check("no value begins another line", codes == [400] * 5 and len(h.seen) == n + 5 and not any("x-other" in [k.lower() for k in r[2]] for r in h.seen), (codes, len(h.seen) - n))
    code = s.ask("POST", "/own/lines", {"order": "7"})[0]
    check("nor does a token with lines in it, which no log shows", code == 404 and "is not what the program expects" in s.said() and "secret-in-lines" not in s.said(), (code, s.said()[-300:]))
    s.stop()
    # What is wrong with a key is said at the start, and nothing of the key.
    for value, why in [(keys["public"], "is the public part"), (keys["new"][:300], "is cut off"), ("hunter-seven", "must be a private RSA key"), ("", "is required. It is the private RSA key"), (openssl("genpkey -algorithm EC -pkeyopt ec_paramgen_curve:prime256v1").decode(), "is damaged, or not an RSA key")]:
        r = subprocess.run([APP, "check"], capture_output=True, text=True, env={**os.environ, "APP_HUB_URL": "http://127.0.0.1:1", "APP_APP_KEY": value})
        check("what is wrong with a private key", r.returncode != 0 and f"APP_APP_KEY {why}" in r.stdout + r.stderr and (value[60:90] or "hunter") not in r.stdout + r.stderr and "hunter" not in r.stdout + r.stderr, r.stdout + r.stderr)
def services(s, h):
    get = lambda path: s.ask("GET", "/hub/" + path)[:2]
    check("an answer of a service", get("ok?q=a%26b%3D%C3%A9") == (200, '{"name":"ok","stargazers_count":7}'), get("ok"))
    m, path, headers, _, first = h.seen[0]
    check("what a call says", (m, path, headers["authorization"], headers["x-version"], headers["host"]) == ("GET", "/v1/things/ok?q=a%26b%3D%C3%A9", f"Bearer {HUB_KEY}", "v2", f"127.0.0.1:{h.server_port}"), (path, headers.items()))
    seen = [get(U.quote(n, safe=""))[0] for n in ("a/b", "..", "../../admin", "a?b#c", "a b\r\nX: 1")]
    paths = [r[1] for r in h.seen if r[1] not in (path, "/v1/things/ok?q=")]
    check("no value changes where a call goes", all(p.startswith("/v1/things/") and ".." not in U.urlsplit(p).path.split("/") for p in paths) and "/v1/things/a%2Fb?q=" in paths, (seen, paths))
    check("the same line is used again", len({r[4] for r in h.seen}) <= 2, [r[4] for r in h.seen])
    check("a list", s.ask("GET", "/hub")[1].count('"stargazers_count":7') == 3)
    check("an error", json.loads(get("gone")[1]) == ["404", '{"message": "Not Found"}', "Not Found"])
    check("an error that looks like an answer", json.loads(get("wrong")[1])[0] == "500")
    check("a redirect is not followed", json.loads(get("moved")[1])[0] == "302" and not any("stolen" in r[1] for r in h.seen))
    none = ["0", "-", "-"]
    with concurrent.futures.ThreadPoolExecutor(5) as ex:
        at = time.time(); slow = ex.submit(get, "slow")
        seen = {n: json.loads(get(n)[1]) for n in ("huge", "short", "hangup", "bytes")}
        check("answers that are none", seen == {"huge": none, "short": none, "hangup": none, "bytes": ["200", "-", "-"]}, seen)
        check("others go on meanwhile", get("ok")[0] == 200 and not slow.done())
        check("a service that takes too long", json.loads(slow.result()[1]) == none and 9.5 < time.time() - at < 13, time.time() - at)
    odd = get("odd")
    check("an answer of another shape", json.loads(odd[1])[0] == "200" and "is not what the program expects" in s.said() and "SECRET" not in s.said() and HUB_KEY not in s.said(), s.said()[-400:])
    def once():
        """It answers, and then it closes the line without saying so."""
        code = get("once")[0]; until(lambda: h.seen[-1][4] in h.closed); return code
    seen = [once(), get("ok"), once(), s.ask("POST", "/hub", {"name": "after", "how": "Post"})[1]]
    check("a line that the service closed", seen == [200, (200, '{"name":"ok","stargazers_count":7}'), 200, "[true]"], seen)
    # Nobody knows whether it has done what it was asked before it hung up.
    h.seen.clear()
    seen = [(get("ok")[0], s.ask("POST", "/hub", {"name": "hangup", "how": "Delete"})[1]) for _ in range(8)]
    check("a change is never sent twice", seen == [(200, "[false]")] * 8 and [r[0] for r in h.seen].count("DELETE") == 8, (seen, [r[0] for r in h.seen]))
    h.seen.clear()
    for how in ("Post", "Form", "Put", "Patch", "Delete"): check(f"a call with {how}", s.ask("POST", "/hub", {"name": 'é"/x', "how": how})[1] == "[true]")
    kinds = [(m, path, headers["content-type"], body.decode()) for m, path, headers, body, _ in h.seen]
    check("what each sends", kinds == [("POST", "/v1/things", "application/json", '[{"name":"é\\"/x","stargazers_count":5}]'), ("POST", "/v1/things", "application/x-www-form-urlencoded", "name=%C3%A9%22%2Fx&a%20b=%C3%BC%26%3D"),
          ("PUT", "/v1/things/1", "application/json", '{"name":"é\\"/x","stargazers_count":5}'), ("PATCH", "/v1/things/1", "application/json", '{"name":"é\\"/x"}'), ("DELETE", "/v1/things/%C3%A9%22%2Fx", None, "")], kinds)

def busy_service():
    h = hub(); s = app(h.server_port, 1)
    ask = lambda name, ip: s.ask("GET", "/hub/" + name, headers={"X-Forwarded-For": ip})[0]
    with concurrent.futures.ThreadPoolExecutor(135) as ex:
        crowd = [ex.submit(ask, "slow", "10.9.9.9") for _ in range(135)]
        until(lambda: len(h.seen) >= 125); time.sleep(0.3)
        others = [ask("ok", ip) for ip in ("10.9.9.8", "10.9.9.9")]
        crowd = [c.result() for c in crowd]
    check("one visitor cannot use up all calls", (crowd.count(200), crowd.count(503), others) == (125, 10, [200, 503]) and ask("ok", "10.9.9.9") == 200, (crowd.count(200), crowd.count(503), others))
    s.stop()

def large_answers():
    # All answers that are on their way may fill 32 MB here, and those for one visitor a quarter of that.
    h = hub(); s = app(h.server_port, 1, OP_MEMORY_MB=256)
    ask = lambda name, ip: json.loads(s.ask("GET", "/hub/" + name, headers={"X-Forwarded-For": ip})[1])[0]
    with concurrent.futures.ThreadPoolExecutor(20) as ex:
        crowd = [ex.submit(ask, "stuck", "10.9.9.9") for _ in range(20)]; time.sleep(1.5)
        others = [ask("large", f"10.9.9.{i}") for i in range(3)]; crowd = [c.result() for c in crowd]
    check("large answers for one visitor do not fill the memory", others == ["200"] * 3 and "200" not in crowd, (others, crowd, s.said()[-300:]))
    s.stop()

def few_files():
    # Every visitor, every call to a service and every connection to the database is an open file.
    h = hub(); s = app(h.server_port, 1, run="ulimit -n 200; exec")
    ask = lambda i: s.ask("GET", "/hub/wait", headers={"X-Forwarded-For": f"10.9.{i}.9"})[0]
    with concurrent.futures.ThreadPoolExecutor(110) as ex: seen = list(ex.map(ask, range(110)))
    check("calls to services do not use up all files", set(seen) <= {200, 503} and seen.count(200) >= 25 and "open files" not in s.said().replace("files may be open", ""), ({c: seen.count(c) for c in set(seen)}, s.said()[-400:]))
    s.stop()

def payments():
    h = hub(); s = app(h.server_port, 1)
    ask = lambda path, item, ip=1: s.ask("POST", path, {"item": item}, headers={"X-Forwarded-For": f"198.51.100.{ip}"})[0]
    paid = lambda of: s.sql(f"select count(*) from \"order\" where item = '{of}' and paid")
    with concurrent.futures.ThreadPoolExecutor(20) as ex:
        crowd = [ex.submit(ask, "/buy", "hold", i) for i in range(20)]; until(lambda: len(h.seen) == 20)
        saved = ask("/orders", "x"), sum(c.done() for c in crowd); h.go_on.set(); crowd = [c.result() for c in crowd]
    check("many can pay at the same time, and others save meanwhile", crowd == [200] * 20 and paid("hold") == "20" and saved == (200, 0), (crowd, saved))
    check("what fails is undone", ask("/buy", "gone") == 502 and s.sql("select count(*) from \"order\" where item = 'gone'") == "0")
    # Someone who leaves while the service takes the money, and a server that has to stop then.
    def leave():
        h.seen.clear(); c = s.connect(b"POST /buy HTTP/1.1\r\nHost: a\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 9\r\n\r\nitem=wait"); until(lambda: h.seen); c.close()
    leave(); h.seen.clear()
    check("an order is saved when the customer leaves after paying", until(lambda: paid("wait") == "1") and not h.seen, (paid("wait"), s.said()))
    leave(); start = time.time(); end = s.stop()
    check("also when the server stops then", end == 0 and paid("wait") == "2" and time.time() - start < 7, (end, paid("wait"), time.time() - start))
    s = app(h.server_port, 1, OP_WRITERS=1, OP_EXTRA_WRITERS=0)
    check("one connection for each thread is enough", [ask("/buy", "ok") for _ in range(4)] == [200] * 4, s.said())
    s.stop()
    # More than can wait at the same time, so most of them have to go before they pay.
    # With this many threads, some have several who pay, and there others have to be able to save too.
    # Those come one after the other, or a single thread would take them all.
    s = app(h.server_port, 1, OP_THREADS=8, OP_READERS=1, OP_WRITERS=2, OP_EXTRA_WRITERS=1); h.seen.clear(); h.go_on.clear()
    with concurrent.futures.ThreadPoolExecutor(100) as ex:
        crowd = [ex.submit(ask, "/buy", "hold", i) for i in range(60)]; until(lambda: len(h.seen) + sum(c.done() for c in crowd) == 60)
        saved = list(ex.map(lambda i: (time.sleep(i / 40), ask("/orders", "x", 100 + i))[1], range(40))); early = sum(c.done() and c.result() == 200 for c in crowd); h.go_on.set(); crowd = [c.result() for c in crowd]
    check("however many pay, others can save", (saved, early) == ([200] * 40, 0) and sorted(set(crowd)) == [200, 503] and crowd.count(200) == len(h.seen) == int(paid("hold")), (saved, early, crowd, len(h.seen)))
    s.stop()

def buy(s, path, ip=1, **form): return s.ask("POST", path, form, headers={"X-Forwarded-For": f"198.51.100.{ip}"}, timeout=60)[:2]
def paid(s): return s.sql("select string_agg(item, ',' order by id) from \"order\" where paid")
def limits_of_the_database():
    # What a service did cannot be undone. So whatever ends other requests, someone who paid gets to save that. A wait that the database ends is "busy" for everyone else.
    # A statement gets longer than the database needs when it is busy with other tests.
    h = hub(); s = app(h.server_port, 1, options="?options=-c%20statement_timeout%3D2000%20-c%20idle_in_transaction_session_timeout%3D500")
    s.sql("insert into \"order\" (item) values ('a'), ('b')")
    busy = Holding(s.db, "lock table \"order\"")
    picture = files([("id", "2"), ("picture", ("a.png", "", PNG + os.urandom(1_000_000)))])
    with concurrent.futures.ThreadPoolExecutor() as ex:
        seen = [ex.submit(buy, s, "/pay", items="ok", id=1), ex.submit(buy, s, "/pay", id=2), ex.submit(s.ask, "POST", "/buy/print", **picture)]
        # Those who paid wait for longer than the others may.
        until(lambda: seen[1].done() and waiting(s.db, "Lock") == 2); time.sleep(2.1); busy.done(); seen = [r.result()[0] for r in seen]
    check("a statement that takes long, also after a large file", seen == [200, 503, 200] and paid(s) == "201;,print", (seen, paid(s), s.said()))
    check("a call that takes long", buy(s, "/buy", item="wait") == (200, "3") and paid(s) == "201;,print,wait", (paid(s), s.said()))
    # Nobody else knows that someone has to look at this.
    check("what goes wrong after paying is in the log", buy(s, "/pay", items="ok", id=99)[0] == 404 and s.said().count("POST /pay: it told a service to do something, and then it failed") == 1, s.said())
    s.sql("create function crowd() returns trigger language plpgsql as $$ begin raise exception using errcode = '53300'; end $$; create trigger crowd before insert on \"order\" for each row execute function crowd()")
    check("nobody is asked to try again after paying", (buy(s, "/orders", item="x")[0], buy(s, "/pay", items="ok")[0]) == (503, 500), s.said())
    s.stop()

def waiting_after_paying():
    # Someone else keeps the order that these want to change. Whoever only saves something new has nothing to do with that.
    h = hub(); s = app(h.server_port, 1, OP_THREADS=1, OP_WRITERS=2, OP_EXTRA_WRITERS=20); s.sql("insert into \"order\" (item) values ('a')")
    other = Holding(s.db, "update \"order\" set item = 'b' where id = 1")
    with concurrent.futures.ThreadPoolExecutor(20) as ex:
        crowd = [ex.submit(buy, s, "/pay", i, items="ok", id=1) for i in range(10)]; until(lambda: waiting(s.db, "Lock") == 10)
        saved = [buy(s, "/orders", 50 + i, item="x")[0] for i in range(10)]; early = sum(c.done() for c in crowd); other.done(); crowd = [c.result()[0] for c in crowd]
    check("whoever has paid and waits for someone else is not in the way", (saved, early, crowd) == ([200] * 10, 0, [200] * 10), (saved, early, crowd, s.said()))
    s.stop()

def no_memory_after_paying():
    h = hub(); s = app(h.server_port, 1, OP_MEMORY_MB=128); crowd = []
    for i in range(20):  # They read nothing of a page of 3 MB.
        c = socket.socket(); c.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); c.connect(("127.0.0.1", s.port)); crowd.append(c)
        c.sendall(f"POST /pay HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: 10.9.3.{i}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 20\r\n\r\nitems=ok&rows=200000".encode())
    # Eight of these pages fit. Whoever is slow is sent away after some seconds, so later there can be room again.
    def begin(c):
        c.settimeout(20); got = b""
        try:
            while len(got) < 2000 and b"This is done, but" not in got and (more := c.recv(500)): got += more
        except ConnectionResetError: pass
        return "done" if got.startswith(b"HTTP/1.1 500 ") and b"This is done, but" in got else "page" if got.startswith(b"HTTP/1.1 200 ") else got[:200]
    done = until(lambda: paid(s).count("201") == 20, 20); seen = [begin(c) for c in crowd]
    check("without memory for the answer", done and set(seen) == {"page", "done"} and len(h.seen) == 20 and "panicked" not in s.said(), (seen, paid(s), len(h.seen), s.said()[-300:]))
    for c in crowd: c.close()
    s.stop()

def no_connection_after_paying():
    h = hub(); s = app(h.server_port, 1, OP_THREADS=1, OP_WRITERS=1, OP_EXTRA_WRITERS=0)
    s.sql("create function lazy() returns trigger language plpgsql as $$ begin if new.item = 'lazy' then perform pg_sleep(6.5); end if; return new; end $$; create trigger lazy before insert on \"order\" for each row execute function lazy()")
    with concurrent.futures.ThreadPoolExecutor() as ex:
        first = ex.submit(buy, s, "/pay", items="wait"); until(lambda: h.seen); lazy = ex.submit(buy, s, "/orders", 2, item="lazy"); seen = first.result()[0], lazy.result()[0]
    check("without a connection to save it with, for more than 5 seconds", seen == (200, 200) and paid(s) == "201;", (seen, paid(s), s.said()))
    # The database starts again while the service takes the money.
    reach = lambda yes: psql("postgres", f"alter database {s.db} allow_connections {yes}")
    with concurrent.futures.ThreadPoolExecutor() as ex:
        r = ex.submit(buy, s, "/pay", items="wait"); until(lambda: len(h.seen) == 2); reach("false"); psql("postgres", f"select pg_terminate_backend(pid) from pg_stat_activity where datname = '{s.db}'"); time.sleep(1.5); reach("true"); r = r.result()[0]
    check("without a database for a moment", r == 200 and paid(s) == "201;,201;", (r, paid(s), s.said()))
    s.stop()

def two_calls():
    # While this saves something between its calls, someone else would like to have its turn.
    h = hub(); s = app(h.server_port, 1, OP_THREADS=1, OP_WRITERS=2, OP_EXTRA_WRITERS=0); end = time.time() + 4
    s.sql("create function think() returns trigger language plpgsql as $$ begin perform pg_sleep(0.2); return new; end $$; create trigger think before update on \"order\" for each row execute function think()")
    def customer(i):
        seen = []
        while time.time() < end: seen.append(buy(s, "/buy", i, item="wait", tell="ok")); time.sleep(0.05)
        return seen
    with concurrent.futures.ThreadPoolExecutor(4) as ex: seen = sum(ex.map(customer, range(4)), [])
    done = [r[1] for r in seen if r[0] == 200]
    check("whoever has a turn keeps it for the next call", len(done) > 1 and set(done) == {"201"} and {r[0] for r in seen} == {200, 503}, (done, len(seen)))
    # These have all paid before they need a turn. Whoever does not get one goes on without that call.
    with concurrent.futures.ThreadPoolExecutor(6) as ex: seen = [r[0] for r in ex.map(lambda i: buy(s, "/pay", i, items="ok", tell="wait"), range(6))]
    told = [json.loads(x[3]).get("paid") for x in h.seen[-20:] if x[1].endswith("wait") and b"paid" in x[3]]
    check("without a turn for the next call", seen == [200] * 6 and paid(s).count("201") == 6 and 1 <= len(told) < 6 and "hub: not called, because" in s.said(), (seen, paid(s), told))
    s.stop()

def stopping():
    h = hub(); s = app(h.server_port, 1)
    c = s.connect(b"POST /buy HTTP/1.1\r\nHost: a\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 9\r\n\r\nitem=late"); until(lambda: h.seen); c.close()
    silent = s.connect(b"POST /buy HTTP/1.1\r\nHost: a\r\nContent-Length: 9\r\n\r\n"); end = s.stop(); silent.close()
    check("a server that stops waits for what was paid, but for nothing else", end == 0 and paid(s) == "late" and "stops when 1 more requests are done" in s.said(), (end, paid(s), s.said()))

def an_older_version():
    p = post(); s = app(1, p.server_address[1], OP_THREADS=1, OP_WRITERS=1); v = Visitor(s); ann = {"email": "ann@example.com", "password": "correct horse"}
    session = token(v("POST", "/register", ann)[2]); mail_to(p, "ann@example.com"); v("POST", "/forgot", ann); key = key_in(mail_to(p, "ann@example.com", 2)[-1])
    # How long the disk takes would tell whether something was saved.
    last = lambda: s.sql("select query from pg_stat_activity where datname = current_database() and query like '%COMMIT'")
    seen = [(Visitor(s)("POST", "/forgot", {"email": f"{who}@example.com"})[0], last()) for who in ("ann", "nobody")]
    check("with or without an account, there is something to keep", seen[0] == seen[1] and seen[0][0] == 200 and "emit_message" in seen[0][1], seen)
    # The database as an older version leaves it: files are compressed, and nothing says to which password a session belongs.
    # An update of it is interrupted, and then done again. Meanwhile, the older version starts a session that nobody can check.
    s.stop(); migrate = lambda: subprocess.run([APP, "migrate"], env=s.env, capture_output=True, text=True).returncode
    s.sql("alter table op_session drop column password; alter table op_token drop column account; alter table op_file alter data set storage extended; insert into op_file (name, kind, data) values ('a', 'x', convert_to(repeat('1,Ann,open;', 100000), 'UTF8'))")
    s.sql("create function no() returns trigger language plpgsql as $$ begin perform pg_sleep(1.5); raise exception 'connection lost'; end $$; create trigger no before update on op_session for each row execute function no()")
    column = lambda: s.sql("select count(*) from information_schema.columns where (table_name, column_name) in (('op_session', 'password'), ('op_token', 'account'))"); packed = lambda: s.sql("select pg_column_size(data) < octet_length(data) from op_file")
    with concurrent.futures.ThreadPoolExecutor() as ex: broken = ex.submit(migrate); until(lambda: waiting(s.db, "PgSleep")); free = s.sql("set lock_timeout = '100ms'; select count(*) from op_session"); broken = broken.result(), column(), packed()
    check("nobody waits for a session while the database is updated", free == "1", free)
    early = subprocess.run([APP, "serve"], env=s.env, capture_output=True, text=True, timeout=10); check("no server starts before that is finished", early.returncode == 1 and "Run the `migrate` command" in early.stderr, early)
    s.sql("drop trigger no on op_session; insert into op_session (token, user_id, expires) select '1', user_id, expires from op_session"); done = migrate(), column(), packed()
    check("an update of the database can go on after it was interrupted", broken == (1, "2", "t") and done == (0, "2", "f") and s.sql("select token from op_session where password is null") == "\\x31", (broken, done))
    s = Server(APP, db=s.db, **{k: v for k, v in s.env.items() if k.startswith(("OP_", "APP_"))}); v.s = s
    check("nobody is signed out by that, and links still work", v("GET", "/me", cookie=session)[0] == 200 and v("POST", "/reset", {"token": key, "password": "a new password"})[0] == 200, s.said())
    s.stop()

def nobody_reads_the_log():
    h = hub(); s = app(h.server_port, 1, run="exec 2> >(head -c 1 >/dev/null); exec")
    seen = [json.loads(s.ask("GET", "/hub/hangup")[1])[0] for _ in range(3)] + [Visitor(s)("POST", "/register", {"email": "z@example.com", "password": "correct horse"})[0]]
    time.sleep(0.5)
    check("a log that nobody reads any more does not end the server", seen == ["0", "0", "0", 200] and s.ask("GET", "/seen")[0] == 200 and s.p.poll() is None, (seen, s.p.poll()))
    s.stop()

def slow_files():
    # Files on their way in may fill an eighth of the memory, which is 32 MB here, and those of one visitor a quarter of that.
    s = app(1, 1, OP_MEMORY_MB=256)
    photo = files([("title", "a"), ("picture", ("a.png", "", PNG + os.urandom(4_000_000)))])
    def send(ip): return s.ask("POST", "/photos", raw=photo["raw"], headers={**photo["headers"], "X-Forwarded-For": ip})[0]
    def slow(ip, size, sent): return s.connect(f"POST /photos HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: {ip}\r\nContent-Type: multipart/form-data; boundary=a\r\nContent-Length: {size}\r\n\r\n--a\r\n".encode() + b"a" * sent)
    def waits(c):
        c.settimeout(0.1)
        try: return c.recv(99)[9:12]
        except TimeoutError: return True
    crowd = [slow(f"10.9.8.{i % 8}", 5 << 20, 1) for i in range(64)]; time.sleep(0.3)
    start = time.time(); seen = [send(f"10.9.9.{i}") for i in range(3)]
    check("whoever sends almost nothing is in nobody's way", seen == [200] * 3 and time.time() - start < 8, (seen, time.time() - start))
    for c in crowd: c.close()
    mine = [slow("10.9.9.9", 5 << 20, 3 << 20) for _ in range(2)]; time.sleep(0.5)
    with concurrent.futures.ThreadPoolExecutor(2) as ex:
        more, start = ex.submit(send, "10.9.9.9"), time.time(); other = send("10.9.9.8"); took = time.time() - start
        seen = more.result(), other, took < 8, waits(mine[0]), waits(mine[1])
    check("one visitor cannot fill the memory with slow uploads", seen == (503, 200, True, True, True), (seen, took))
    for c in mine: c.close()
    check("and can send again after that", until(lambda: send("10.9.9.9") == 200))
    # Many ask for a large file, and read nothing of it.
    crowd = []
    for i in range(60):
        c = socket.socket(); c.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096); c.connect(("127.0.0.1", s.port)); crowd.append(c)
        c.sendall(f"GET /photos/1/file HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: 10.9.7.{i % 3}\r\n\r\n".encode())
    time.sleep(0.5); start = time.time(); seen = [raw(s, "/photos/1/file", X_Forwarded_For=f"10.9.9.{i}")[2] == PNG + photo["raw"].split(PNG, 1)[1][:4_000_000] for i in range(5)]
    check("whoever reads slowly does not keep files from others", seen == [True] * 5 and time.time() - start < 8, (seen, time.time() - start))
    for c in crowd: c.close()
    # Three times as much as there is room for. They must not wait for each other until all of them have to leave.
    with concurrent.futures.ThreadPoolExecutor(24) as ex: seen = list(ex.map(send, [f"10.9.5.{i}" for i in range(24)]))
    check("of too many large files at once, many still arrive", set(seen) <= {200, 503} and seen.count(200) >= 12, seen)
    # The database, its driver and hyper each like to have a copy of all of it.
    def both(i): return send(f"10.9.6.{i}"), raw(s, "/photos/1/file")[0]
    with concurrent.futures.ThreadPoolExecutor(6) as ex: seen = list(ex.map(both, range(24)))
    # It takes 75 to 92 MB, and at least 106 with one more copy of each file.
    check("large files need little memory", set(seen) == {(200, 200)} and s.peak() < 100, (seen, f"{s.peak()} MB"))
    s.stop()

def slow_lines():
    s = app(1, 1, OP_MEMORY_MB=256); photo = files([("title", "a"), ("picture", ("a.png", "", PNG + os.urandom(4_000_000)))])
    def send(ip, path, kind, body, seconds):
        start = time.time(); c = s.connect(f"POST {path} HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: {ip}\r\nContent-Type: {kind}\r\nContent-Length: {len(body)}\r\n\r\n".encode()); c.settimeout(40)
        try:
            for i in range(80): c.sendall(body[i * len(body) // 80:(i + 1) * len(body) // 80]); time.sleep(max(0, start + (i + 1) * seconds / 80 - time.time()))
            return int(c.recv(99)[9:12])
        except OSError as e: return type(e).__name__
    # There is room for 8 at a time.
    with concurrent.futures.ThreadPoolExecutor(20) as ex: seen = list(ex.map(lambda i: send(f"10.9.4.{i}", "/photos", photo["headers"]["Content-Type"], photo["raw"], 8), range(20)))
    check("when many send a photo over a slow line, most arrive", set(seen) <= {200, 503} and seen.count(200) >= 14, seen)
    # What does not fit is read to its end, or a browser would show an error of its own.
    form, kind = b"from=a%40example.com&text=" + b"x" * 900_000, "application/x-www-form-urlencoded"
    crowd = [s.connect(f"POST /contact HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: 10.9.2.1\r\nContent-Type: {kind}\r\nContent-Length: {len(form)}\r\n\r\n".encode() + form[:-1]) for _ in range(9)]; time.sleep(0.5)
    seen = send("10.9.2.1", "/contact", kind, form, 1), send("10.9.2.2", "/contact", kind, form, 1)
    check("a form that does not fit gets an answer too", seen == (503, 400), seen)
    for c in crowd: c.close()
    # These are too large, and that shows only after 1 MB. Then more of them could come.
    large = b"".join([b"186a0\r\n%s\r\n" % (b"x" * 100_000)] * 11)
    crowd = [s.connect(f"POST /contact HTTP/1.1\r\nHost: a\r\nX-Forwarded-For: 10.9.5.{i}\r\nContent-Type: {kind}\r\nTransfer-Encoding: chunked\r\n\r\n".encode() + large) for i in range(40)]; time.sleep(0.5)
    start = time.time(); seen = send("10.9.2.3", "/contact", kind, form, 0); took = time.time() - start
    check("nobody waits for a form that is refused", seen == 400 and took < 5, (seen, took))
    for c in crowd: c.close()
    s.stop()

h, p = hub(), post()
# Two of these look at who waits for a table, so nobody else may use theirs.
s, s2, s3, s4 = [app(h.server_port, p.server_address[1]) for _ in range(4)]
all_of_them = [lambda: headers_and_cookies(s), lambda: hooks(s, p), lambda: accounts(s, p), lambda: passwords(s3, p), lambda: signing_in(s4, p), lambda: other_letters(s2, p), lambda: uploads(s2, p), lambda: services(s, h), headers_of_one_call, mail_server_down, mail_while_the_database_is_away, mail_passwords, texts, much_mail, mail_from_jobs, paying_in_a_job, secure_connections, silent_mail_server, starting, busy_service, large_answers, few_files, payments, limits_of_the_database, waiting_after_paying, no_memory_after_paying, no_connection_after_paying, two_calls, stopping, an_older_version, nobody_reads_the_log, slow_files, slow_lines]
def run(f):
    start = time.time()
    try: f()
    except Exception as e: check(f.__name__, False, f"{type(e).__name__}: {e} in {[(f.name, f.lineno) for f in traceback.extract_tb(e.__traceback__)[1:]]}, and these servers are gone: {Server.gone()}")
    if "-v" in sys.argv: print(f"{f.__code__.co_names[0]}: {time.time() - start:.1f} s")
with concurrent.futures.ThreadPoolExecutor(len(all_of_them)) as ex: list(ex.map(run, all_of_them))
run(lambda: mailing(s, p))
check("nothing went wrong unseen", not (unseen := {each.port: each.said()[-600:] for each in (s, s2, s3, s4) if "panicked" in each.said() or "error" in each.said().lower().replace("an error", "")}), unseen)
check("it ends in time", [each.stop() for each in (s, s2, s3, s4)] == [0] * 4)
finish("checks of what is outside")
