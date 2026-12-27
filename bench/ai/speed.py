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
    b.send("/register", {"email": f"speed{random.randrange(10**9)}@example.com", "password": "correct horse 42"})
    for i in range(25):
        b.open("/papers/new"); p = b.send("/papers", {"title": f"Paper {i} & more", "kind": "receipt", "amount": "12.50", "ends": "2027-03-31", "notes": "Some text. " * 40})
    apps[name] = (port, "; ".join(f"{k}={v['value']}" for k, v in b.cookies.items()), {"list": "/papers", "paper": p.path}, b.address)
for turn in range(3):
    for name in random.sample(sorted(apps), len(apps)):
        port, cookie, pages, address = apps[name]
        for what, path in pages.items():
            out = subprocess.run(["docker", "run", "--rm", "--network", "host", "--cpuset-cpus", "12-15", "--entrypoint", "wrk", "oplang-dev", "-t2", "-c32", "-d4s", "--latency", "-H", f"Cookie: {cookie}", "-H", "Host: papers.test",
                                  "-H", f"X-Forwarded-For: {address}", "-H", "X-Forwarded-Proto: https", "-H", "Accept: text/html", f"http://127.0.0.1:{port}{path}"], capture_output=True, text=True).stdout
            got.setdefault((what, name), []).append((float(re.search(r"Requests/sec:\s+([\d.]+)", out)[1]), re.search(r"99%\s+(\S+)", out)[1], (re.search(r"Non-2xx.*", out) or [""])[0]))
for (what, name), v in sorted(got.items()):
    v.sort(); print(f"{what:6} {name:5} {v[1][0]:9,.0f} pages/s   ({v[0][0]:,.0f}-{v[2][0]:,.0f}), slowest 1%: {v[1][1]}  {v[1][2]}")
