"""Looks for known holes in every package that this project builds with, also those of the
benchmark. It asks osv.dev, which gets their names and versions, and nothing else.
Usage: holes.py, from the folder of the project"""
import glob, json, sys, tomllib, urllib.request

# What was looked at and does no harm here: its number, and why.
HARMLESS = {}

def ask(where, what=None):
    data = None if what is None else json.dumps(what).encode()
    with urllib.request.urlopen(urllib.request.Request(f"https://api.osv.dev/v1/{where}", data, {"Content-Type": "application/json"}), timeout=30) as r: return json.load(r)

used = {}
for f in ["compiler/app.lock", *sorted(glob.glob("**/Cargo.lock", recursive=True))]:
    for p in tomllib.load(open(f, "rb"))["package"]:
        if "source" in p: used.setdefault(("crates.io", p["name"], p["version"]), []).append(f)
for f in sorted(glob.glob("**/package-lock.json", recursive=True)):
    if "node_modules" in f: continue
    for at, p in json.load(open(f))["packages"].items():
        if at and "version" in p: used.setdefault(("npm", p.get("name") or at.split("node_modules/")[-1], p["version"]), []).append(f)
if len(used) < 100: sys.exit(f"Only {len(used)} packages were found, so something is wrong with this search.")

# If it finds nothing in old versions with well-known holes, its other answers mean nothing.
# So they are asked together with the others, each time, and in the same way.
KNOWN = [("crates.io", "time", "0.1.42"), ("npm", "lodash", "4.17.15")]
names, holes = list(used), {}
for n in range(0, len(names), 500):
    some = [*KNOWN, *names[n:n + 500]]
    answers = ask("querybatch", {"queries": [{"package": {"ecosystem": e, "name": p}, "version": v} for e, p, v in some]})["results"]
    if len(answers) != len(some) or any("next_page_token" in a for a in answers): sys.exit("osv.dev did not answer everything.")
    for (e, p, v), a in zip(KNOWN, answers):
        if not a.get("vulns"): sys.exit(f"osv.dev knows no hole in {p} {v}, so something is wrong with this search.")
    for who, a in zip(some[len(KNOWN):], answers[len(KNOWN):]):
        for v in a.get("vulns", []): holes.setdefault(v["id"], []).append(who)
bad = 0
for id, who in sorted(holes.items()):
    about = ask(f"vulns/{id}")
    # The same one often has several numbers.
    if any(a in HARMLESS for a in [id, *about.get("aliases", [])]): continue
    # Nobody looks after it any more: worth knowing, but no hole. `unsound` is one: there, safe Rust can break the memory.
    only = {a.get("database_specific", {}).get("informational") for a in about.get("affected", [])}
    only = only and only <= {"unmaintained", "notice"}
    bad += not only
    for e, p, v in who: print(f"{'Note' if only else 'HOLE'}: {p} {v} ({', '.join(used[e, p, v])}): {about.get('summary') or about.get('details', '')[:150]} https://osv.dev/{id}")
print(f"{bad} known holes in {len(used)} packages")
sys.exit(1 if bad else 0)
