"""Looks whether `deploy` still knows the last versions of Caddy and Postgres that closed a hole. They
are in deploy/server.sh. It asks GitHub for what the makers of Caddy wrote about its holes, and
postgresql.org, and says nothing about who asks. Usage: versions.py, from the folder of the project"""
import json, os, re, sys, urllib.request

def ask(address, **headers):
    with urllib.request.urlopen(urllib.request.Request(address, headers={"User-Agent": "weekly-check", **headers}), timeout=60) as r: return r.read().decode(), r.headers
number = lambda v: tuple(map(int, v.split(".")))
written = open("deploy/server.sh", encoding="utf-8").read()
caddy = re.search(r"^closed_caddy=([0-9.]+)$", written, re.M)[1]
postgres = re.search(r"^closed_postgres='([0-9. ]+)'$", written, re.M)[1].split()

token = os.environ.get("GH_TOKEN")
next, holes = "https://api.github.com/repos/caddyserver/caddy/security-advisories?state=published&per_page=100", []
while next:
    text, headers = ask(next, Accept="application/vnd.github+json", **({"Authorization": f"Bearer {token}"} if token else {}))
    holes += json.loads(text)
    next = (re.search(r'<([^>]+)>; rel="next"', headers.get("Link") or "") or [None, None])[1]
# They write it by hand: "2.11.8", "v2.11.5", and once nothing.
closed = [number(v) for h in holes for each in h["vulnerabilities"] for v in re.findall(r"\d+\.\d+\.\d+", each["patched_versions"] or "")]
if len(closed) < 20 or (2, 11, 2) not in closed: sys.exit(f"Only {len(closed)} closed holes of Caddy were found, so something is wrong with this search.")
wrong = []
if number(caddy) != max(closed): wrong.append(f"closed_caddy={'.'.join(map(str, max(closed)))}")

# The lines that Postgres still looks after, and older ones that we have because a system does.
cared = [v["major"] for v in json.loads(ask("https://www.postgresql.org/versions.json")[0]) if v["supported"]]
if len(cared) < 4: sys.exit(f"Postgres only looks after {cared}, so something is wrong with this search.")
right = []
for line in sorted({*cared, *(v.split(".")[0] for v in postgres)}, key=int):
    page = ask(f"https://www.postgresql.org/support/security/{line}/")[0]
    if "Known PostgreSQL" not in page: sys.exit(f"The page about holes in Postgres {line} is not what it was, so something is wrong with this search.")
    all = [number(v) for v in re.findall(rf"(?<![\d.]){line}\.\d+(?![\d.])", re.sub(r"<[^>]*>", " ", page))]
    # A new line has none in its first weeks.
    if all: right.append(".".join(map(str, max(all))))
    elif line not in cared[-1:]: sys.exit(f"No closed hole was found in Postgres {line}, so something is wrong with this search.")
if postgres != right: wrong.append(f"closed_postgres='{' '.join(right)}'")

for each in wrong: print(f"Put this into deploy/server.sh: {each}")
print(f"Caddy {caddy}, and Postgres {', '.join(postgres)}: " + ("out of date" if wrong else "still the last ones that closed a hole"))
sys.exit(1 if wrong else 0)
