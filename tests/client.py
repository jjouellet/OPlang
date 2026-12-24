"""What the live tests share."""
import http.client, json, subprocess, sys, threading, urllib.parse as U

bad, count, one_at_a_time = [], 0, threading.Lock()

def check(name, ok, detail=""):
    global count
    with one_at_a_time:
        count += 1
        if not ok:
            bad.append(name)
            print("FAIL", name, str(detail)[:300], flush=True)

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

def finish(what):
    print(f"{count - len(bad)} of {count} {what} passed")
    sys.exit(bool(bad))
