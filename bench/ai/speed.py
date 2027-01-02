"""How many pages per second each program gives.  python3 -I speed.py FOLDER/NAME ...
They have to run (see ./start), each with 2 processors and 512 MB. One person with 25 papers looks at the list, and at one paper."""
import os, random, re, subprocess, sys
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "kit"))
from browser import Browser
apps, got = {os.path.basename(os.path.abspath(a)): a for a in sys.argv[1:]}, {}
for name, folder in apps.items():
    port = re.search(r"port=(\d+)", open(f"{folder}/which.sh").read())[1]
    b = Browser(int(port)); b.open("/register")
    p = b.send("/register", {"email": f"speed{random.randrange(10**9)}@example.com", "password": "correct horse 42"})
    if (p.status, p.path) != (200, "/papers"): sys.exit(f"{name}: signing up ended at {p.path} with {p.status}")
    for i in range(25):
        b.open("/papers/new"); p = b.send("/papers", {"title": f"Paper {i} & more", "kind": "receipt", "amount": "12.50", "ends": "2027-03-31", "notes": "Some text. " * 40})
        if p.status != 200 or not re.fullmatch(r"/papers/[^/]+", p.path) or p.path == "/papers/new": sys.exit(f"{name}: saving a paper ended at {p.path} with {p.status}")
    apps[name] = (port, {"list": "/papers", "paper": p.path}, b)
for turn in range(3):
    for name in random.sample(sorted(apps), len(apps)):
        port, pages, b = apps[name]; address = b.address
        for what, path in pages.items():
            # wrk counts a redirect to the sign-in as a page, and that is a fast one. With another cookie than at the start, it would send an old one.
            p = b.open(path); cookie = "; ".join(f"{k}={v['value']}" for k, v in b.cookies.items())
            if (p.status, p.path) != (200, path): sys.exit(f"{name}: {path} ended at {p.path} with {p.status}")
            out = subprocess.run(["docker", "run", "--rm", "--network", "host", "--cpuset-cpus", "12-15", "--entrypoint", "wrk", "oplang-dev", "-t2", "-c32", "-d4s", "--latency", "-H", f"Cookie: {cookie}", "-H", "Host: papers.test",
                                  "-H", f"X-Forwarded-For: {address}", "-H", "X-Forwarded-Proto: https", "-H", "Accept: text/html", f"http://127.0.0.1:{port}{path}"], capture_output=True, text=True).stdout
            got.setdefault((what, name), []).append((float(re.search(r"Requests/sec:\s+([\d.]+)", out)[1]), re.search(r"99%\s+(\S+)", out)[1], (re.search(r"Non-2xx.*", out) or [""])[0]))
for (what, name), v in sorted(got.items()):
    # A round of errors is a fast one, and seldom the one in the middle.
    v.sort(); errors = [e for _, _, e in v if e]
    print(f"{what:6} {name:5} {v[1][0]:9,.0f} pages/s   ({v[0][0]:,.0f}-{v[2][0]:,.0f}), slowest 1%: {v[1][1]}" + f"  ERRORS in {len(errors)} of {len(v)} rounds: {'; '.join(errors)}" * bool(errors))
