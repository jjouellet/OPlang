"""Looks for known holes in the Docker images that this project uses: the one with Rust, which
builds every program, and the one with Postgres, for tests and ./demo. Neither of them gets to
a server. It asks osv.dev, which hears the names and versions of what is in there, and nothing
else. It fails when there is something to do: a newer build of the pinned image, or one that is
pinned by its whole version and older than six weeks, while the one that is pinned has a hole that is closed by now.
Usage: images.py, from the folder of the project"""
import collections, concurrent.futures, datetime, json, re, subprocess, sys, urllib.request

# A tag with a whole version gets no newer build once there is a newer version, and then the question for a newer build
# finds nothing for ever. Rust has a new version every six weeks. A tag like `postgres:17-alpine` does get newer builds,
# and until there is one, there is nothing to do.
DAYS = 42

def ask(where, what=None):
    data = None if what is None else json.dumps(what).encode()
    with urllib.request.urlopen(urllib.request.Request(f"https://api.osv.dev/v1/{where}", data, {"Content-Type": "application/json"}), timeout=60) as r: return json.load(r)
def docker(*a): return subprocess.run(["docker", *a], check=True, stdout=subprocess.PIPE, text=True).stdout
def packages(image):
    """The system in there, as osv.dev calls it, and the sources of its packages with their versions."""
    look = lambda *a: docker("run", "--rm", "--network", "none", "--entrypoint", a[0], image, *a[1:])
    system = dict(l.split("=", 1) for l in look("cat", "/etc/os-release").splitlines() if "=" in l)
    kind, number = system["ID"], system["VERSION_ID"].strip('"')
    if kind == "debian": return f"Debian:{number}", {tuple(l.split()) for l in look("dpkg-query", "-W", "-f", "${source:Package} ${source:Version}\n").splitlines()}
    if kind != "alpine": sys.exit(f"{image} has {kind}, which this does not know.")
    each = [dict(l.split(":", 1) for l in p.splitlines()) for p in look("cat", "/lib/apk/db/installed").strip().split("\n\n")]
    return "Alpine:v" + ".".join(number.split(".")[:2]), {(p["o"], p["V"]) for p in each if "o" in p}
def closed(system, all):
    """What is known about these packages: how much, and what a newer version has closed."""
    # Of the kernel there are only a few files for C, and a list of all of its holes.
    all = sorted(p for p in all if p[0] != "linux")
    answers = ask("querybatch", {"queries": [{"package": {"ecosystem": system, "name": n}, "version": v} for n, v in all]})["results"]
    if len(answers) != len(all) or any("next_page_token" in a for a in answers): sys.exit("osv.dev did not answer everything.")
    known = [(n, v, h["id"]) for (n, v), a in zip(all, answers) for h in a.get("vulns", [])]
    ids = sorted({k[2] for k in known})
    with concurrent.futures.ThreadPoolExecutor(16) as threads: about = dict(zip(ids, threads.map(lambda i: ask(f"vulns/{i}"), ids)))
    out = collections.defaultdict(list)
    for n, v, id in known:
        its = [r for a in about[id].get("affected", []) if (a["package"]["name"], a["package"]["ecosystem"]) == (n, system) for r in a.get("ranges", [])]
        if any("fixed" in e for r in its for e in r["events"]): out[n, v].append(id)
    return len(ids), out

# If it finds nothing in an old version with well-known holes, its other answers mean nothing.
# It says nothing about a system that it does not know, or under another name, so this is asked for each of them.
def knows(system):
    if not closed(system, {("openssl", "3.0.0-r0" if system.startswith("Alpine") else "3.0.9-1")})[1]: sys.exit(f"osv.dev knows no hole in an old version of OpenSSL in {system}, so something is wrong with this search.")
rust = re.search(r"^FROM (rust:\S+)@(sha256:\S+) AS rust$", open("Dockerfile").read(), re.M)
postgres = re.search(r"^postgres=(postgres:\S+)@(sha256:\S+)$", open("tool/run.sh").read(), re.M)
newest = {i[1]: docker("buildx", "imagetools", "inspect", i[1], "--format", "{{.Manifest.Digest}}").strip() for i in (rust, postgres)}
docker("pull", "-q", f"{postgres[1]}@{postgres[2]}")
todo = False
for name, its, where in (("Rust", rust, "the Dockerfile"), ("Postgres", postgres, "tool/run.sh")):
    image = f"{its[1]}@{its[2]}"; system, all = packages(image)
    if len(all) < 20: sys.exit(f"Only {len(all)} packages were found in {image}, so something is wrong with this search.")
    knows(system); many, some = closed(system, all)
    print(f"{name} ({system}, {len(all)} packages): {many} known holes, and {sum(map(len, some.values()))} of them are closed in a newer package")
    for (n, v), ids in sorted(some.items()): print(f"  {n} {v}: {', '.join(ids)}")
    days = (datetime.datetime.now(datetime.timezone.utc) - datetime.datetime.fromisoformat(docker("image", "inspect", image, "--format", "{{.Created}}").strip()[:19] + "+00:00")).days
    if newest[its[1]] != its[2]:
        print(f"  There is a newer build of this image: {its[1]}@{newest[its[1]]}")
        if some: todo = True; print(f"  Put it into {where}, and run ./test.")
    elif some and days > DAYS and re.search(r":\d+\.\d+\.\d+", its[1]):
        todo = True; print(f"  This build is {days} days old, and {its[1]} has no newer one. Look for a newer version of the image, put it into {where}, and run ./test.")
sys.exit(1 if todo else 0)
