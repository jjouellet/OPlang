"""Puts one mistake at a time into the program in base/, and says who notices it.
python3 -I plant.py FOLDER op|ts [NUMBER ...]      see run.sh

The mistakes are in mistakes/op.txt and mistakes/ts.txt, the same ones in both languages:
    === 1 what it is
    --- file.opl
    <<<<                    (<<<<* for each place where it is)
    how it was
    ====
    what a careless programmer makes of it
    >>>>
"""
import json, os, queue, re, subprocess, sys, threading
HERE = os.path.dirname(os.path.abspath(__file__))
folder, lang, only = os.path.abspath(sys.argv[1]), sys.argv[2], set(sys.argv[3:])
text = open(f"{HERE}/mistakes/{lang}.txt", encoding="utf-8").read()
mistakes = [m.split("\n", 1) for m in re.split(r"(?m)^=== ", text)[1:]]
jobs, out = queue.Queue(), {}
for title, body in mistakes:
    if not only or title.split()[0] in only:
        jobs.put((title, body))


def edits(body):
    for part in re.split(r"(?m)^--- ", body)[1:]:
        name, rest = part.split("\n", 1)
        found = [(m[1] == "*", m[2], m[3]) for m in re.finditer(r"<<<<(\*?)\n(.*?)====\n(.*?)>>>>", rest, re.S)]
        assert found, name
        yield name, found


def plant(app, body):
    for name, found in edits(body):
        path = f"{app}/{name}"
        t = open(path, encoding="utf-8").read()
        for often, a, b in found:
            if t.count(a) == 0:   # Without the line break at the end, for a part of a line.
                a, b = a[:-1], b[:-1]
            if t.count(a) == 0 or (t.count(a) > 1 and not often):
                return f"DOES NOT FIT ({t.count(a)} times): {a[:90]!r}"
            t = t.replace(a, b)
        open(path, "w", encoding="utf-8").write(t)


def attempt(slot, body):
    if body.startswith("@built in@"):
        return "cannot be made"
    d = f"{folder}/{slot}"
    subprocess.run(["rsync", "-a", "--delete", "--exclude", ".oplang", "--exclude", "node_modules", f"{HERE}/base/{lang}/", f"{d}/app/"], check=True)
    if lang == "ts":   # Signing in takes most of the time of these checks, so it is made cheap.
        path = f"{d}/app/src/auth.ts"
        t = open(path).read()
        assert "N: 2 ** 15, r: 8, p: 3" in t
        open(path, "w").write(t.replace("N: 2 ** 15, r: 8, p: 3", "N: 2 ** 12, r: 8, p: 1"))
    if wrong := plant(f"{d}/app", body):
        return wrong
    if lang == "op":
        r = subprocess.run([f"{d}/in", "oplang", "check", "--json", "/app"], capture_output=True, text=True)
        if found := json.loads(r.stdout)["problems"]:
            return "REFUSED by the compiler: " + "; ".join(sorted({f"{p['code']} {p['message']}" for p in found}))[:230]
    r = subprocess.run([f"{d}/start"], capture_output=True, text=True)
    said = r.stdout + r.stderr
    if r.returncode:
        e = re.search(r"error TS\d+: .*", said)
        return f"REFUSED by the compiler: {e[0][:200]}" if e else "DOES NOT START: " + said[-300:]
    if os.path.exists(f"{d}/result.json"):
        os.remove(f"{d}/result.json")
    subprocess.run([sys.executable, "-I", f"{HERE}/hidden.py", d], capture_output=True, text=True, timeout=600)
    return [f"{x['kind']} {x['name']}" for x in json.load(open(f"{d}/result.json")) if not x["ok"]]


def work(slot):
    while True:
        try:
            title, body = jobs.get_nowait()
        except queue.Empty:
            return
        try:
            got = attempt(slot, body)
            out[title] = got if isinstance(got, str) else "goes online. Checks that fail: " + ("; ".join(f for f in got if f not in clean) or "NONE")
        except Exception as e:
            out[title] = f"DID NOT GET TO AN END: {type(e).__name__} {str(e)[:200]}"


slots = [f"plant_{lang}{i}" for i in range(3)]
for i, s in enumerate(slots):
    if not os.path.isdir(f"{folder}/{s}"):
        subprocess.run([f"{HERE}/run.sh", "new", folder, s, lang, str((8130 if lang == "ts" else 8140) + i)], check=True, stdout=subprocess.DEVNULL)
# What fails without a mistake says nothing about a mistake.
try:
    clean = attempt(slots[0], "")
except Exception as e:
    clean = f"DID NOT GET TO AN END: {type(e).__name__} {str(e)[:200]}"
if isinstance(clean, str):
    subprocess.run([f"{folder}/{slots[0]}/stop"], capture_output=True)
    sys.exit(f"Without a mistake: {clean}")
print("Without a mistake, these checks fail, and are left out below: " + ("; ".join(clean) or "NONE"))
threads = [threading.Thread(target=work, args=[s]) for s in slots]
[t.start() for t in threads]
[t.join() for t in threads]
for s in slots:
    subprocess.run([f"{folder}/{s}/stop"], capture_output=True)
for title, _ in mistakes:
    if title in out:
        print(f"{title}\n      {out[title]}")
print(f"{sum(v.startswith('goes online') for v in out.values())} of {len(out)} went online")
