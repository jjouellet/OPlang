"""How long the list and a search take for someone with many papers.  python3 -I many.py HOW_MANY FOLDER/NAME ..."""
import os, random, re, statistics, sys, time
from concurrent.futures import ThreadPoolExecutor
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "kit"))
from browser import Browser
many, apps = int(sys.argv[1]), [os.path.abspath(a) for a in sys.argv[2:]]
WORDS = "house garden water repair window kitchen invoice yearly paid roof paint boiler lease signed annex copy letter bank school doctor".split()


def fill(folder):
    name, r = os.path.basename(folder), random.Random(7)
    b = Browser(int(re.search(r"port=(\d+)", open(f"{folder}/which.sh").read())[1])); b.open("/register")
    b.send("/register", {"email": f"many{random.randrange(10**9)}@example.com", "password": "correct horse 42"})
    t = time.time(); b.open("/papers/new"); form = b.page
    for i in range(many):
        b.page = form      # The same form again, without opening it each time.
        p = b.send("/papers", {"title": f"Paper {i} {r.choice(WORDS)}" + (" needle" if i % 500 == 7 else ""), "kind": "receipt", "amount": "12.50", "ends": "2027-03-31", "notes": " ".join(r.choice(WORDS) for _ in range(120))})
        if p.status != 200:
            return name, b, f"paper {i}: status {p.status}"
    return name, b, f"{time.time() - t:.0f} s to add them"


with ThreadPoolExecutor(6) as pool:
    ready = list(pool.map(fill, apps))
for name, b, note in ready:
    out = []
    for path in ("/papers", "/papers?q=needle", "/papers?q=needle+paper+roof"):
        took = []
        for _ in range(9):
            t = time.perf_counter(); p = b.open(path); took.append((time.perf_counter() - t) * 1000)
        out.append(f"{path} {statistics.median(took):7.1f} ms" + ("" if p.status == 200 else f" (status {p.status})"))
    print(f"{name:6} {'   '.join(out)}   ({note})", flush=True)
