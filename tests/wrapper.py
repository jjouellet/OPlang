"""Checks ./oplang itself, with a `docker`, `git`, `ssh` and `curl` that only write
down what they are asked, and which tests a pull request gets. Usage: wrapper.py, from the folder of the project"""
import fcntl, gzip, itertools, json, os, pty, re, shutil, struct, subprocess, tempfile, termios
from client import check, finish

W = tempfile.mkdtemp()
PROJECT, WORK, BIN = (f"{W}/{n}" for n in ("project", "work", "bin"))
def put(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: f.write(text)
    os.chmod(path, mode)
for name in ("Dockerfile", "GUIDE.md", "LICENSE", "LICENSE-UNICODE", "runtime/a.rs", "compiler/a.rs", "examples/notes/a.opl", "tests/cases.opl"): put(f"{PROJECT}/{name}", name)
shutil.copy("oplang", PROJECT); shutil.copy("demo", PROJECT); shutil.copytree("deploy", f"{PROJECT}/deploy"); left_out = open(".dockerignore").read().split()
NEEDED = os.path.abspath(".github/needed.sh"); steps = re.findall(r"run: \|\n((?: {10}.*\n)+)", open(".github/workflows/tests.yml").read())
# The ones for `deploy` are in another part of it, and only go to a server.
known = set(re.findall(r"`(OP_[A-Z_]+)`", open("SERVER.md", encoding="utf-8").read().split("\n## Settings of a server\n")[1].split("\n## ")[0]))
# There is no image yet, so the first question is for one with the right sources.
put(f"{BIN}/docker", f"""#!/bin/bash
case "$1 $*" in image*Architecture*) echo amd64 ;; image*) ;; info*) echo "$SYSTEM" ;; run*" -d "*) printf '%s\\0' "$@" >"{W}/started" ;; *) printf '%s\\0' "$@" >"{W}/$1"; echo "$HOST $DATABASE_URL" >"{W}/given" ;; esac
""", 0o755)
put(f"{BIN}/git", f"""#!/bin/bash
printf '%s ' "$@" >"{W}/git"; exit "$GIT"
""", 0o755)

def oplang(*args, git=128, typed="", **env):
    """What it says, what `docker run` gets after the name of the image, and all of it."""
    for n in ("run", "build", "git"):
        if os.path.exists(f"{W}/{n}"): os.remove(f"{W}/{n}")
    r = subprocess.run([f"{PROJECT}/oplang", *args], cwd=WORK, capture_output=True, text=True, input=typed, env={"PATH": f"{BIN}:{os.environ['PATH']}", "GIT": str(git), **env})
    asked = open(f"{W}/run").read().split("\0")[:-1] if os.path.exists(f"{W}/run") else []
    return r.stdout + r.stderr, asked[next(i for i, a in enumerate(asked) if a in ("oplang", "oplang-both")) + 1:] if asked else None, asked
def sources(): return next(a for a in open(f"{W}/build").read().split("\0") if a.startswith("oplang.sources="))

put(f"{WORK}/shop/a.opl", ""); put(f"{WORK}/shop/.env", "APP_A_KEY=hunter2\n"); put(f"{WORK}/plain/a.opl", "")
os.chdir(WORK)

# ---- options can be anywhere, and the folder is found ----
for args, at in [(["run", "shop"], "shop"), (["run", "--fix", "shop"], "shop"), (["run", "shop", "--fix"], "shop"), (["run", "--json", "--fix", "shop/a.opl"], "shop"), (["run", "plain"], None), (["run", "--fix", "plain"], None), (["run"], None), (["run", "--fix"], None), (["check", "--json", "shop"], None)]:
    said, given, _ = oplang(*args, git=1)
    check(f"./oplang {' '.join(args)}", given == args and (f"git does not ignore {at}/.env" in said if at else "git does not" not in said), (said, given))
os.chdir(f"{WORK}/shop"); inside, WORK = WORK, f"{WORK}/shop"
check("in the folder of the program", all("git does not ignore ./.env" in oplang(*a, git=1)[0] for a in (["run"], ["run", "--fix"], ["run", "."])))
WORK = inside

# ---- only git knows whether a file with keys is safe ----
check("git ignores it, or there is no git", all("git does not" not in oplang("run", "shop", git=n)[0] for n in (0, 127, 128)))
check("git is asked about the right file", open(f"{W}/git").read() == "-C shop -c core.fsmonitor=false check-ignore -q .env ", open(f"{W}/git").read())

# ---- the settings of the program ----
said, _, asked = oplang("run", "shop", APP_B_KEY="hunter2 b", APP_NAME="", DATABASE_URL="hunter2 c", OP_MAIL="smtps://me:hunter2@x", OTHER="d")
named = [b for a, b in zip(asked, asked[1:]) if a == "-e"]
check("every setting in SERVER.md goes along", len(known) > 10 and known <= set(named), known - set(named))
check("settings go along by name, so that no list of programs shows a key", {"APP_B_KEY", "APP_NAME", "DATABASE_URL"} <= set(named) and "OTHER" not in named and "hunter2" not in " ".join(asked) + said, asked)

# ---- a program is built outside its folder, so a build that came with the folder is never used ----
def built():
    asked = oplang("build", ".")[2]
    return next((b for a, b in zip(asked, asked[1:]) if a == "-e" and b.startswith("OPLANG_BUILD=")), ""), "oplang-build:/build" in [b for a, b in zip(asked, asked[1:]) if a == "-v"]
here = built()
os.chdir(f"{WORK}/shop"); inside, WORK = WORK, f"{WORK}/shop"; there = built()
os.chdir(inside); WORK = inside
check("programs are built outside their folder, each folder in a place of its own", re.fullmatch("OPLANG_BUILD=/build/[0-9a-f]{16}", here[0]) and here[1] and there[1] and here == built() and there[0] != here[0], (here, there))

# ---- tests that open pages get an empty database, and no way to the outside ----
def asked_for(*args, **env):
    for n in ("started", "rm"):
        if os.path.exists(f"{W}/{n}"): os.remove(f"{W}/{n}")
    _, given, asked = oplang(*args, **env)
    db, gone = (open(f"{W}/{n}").read().split("\0")[:-1] if os.path.exists(f"{W}/{n}") else None for n in ("started", "rm"))
    return given, asked and asked[asked.index("--network") + 1], db, gone, asked
for text, opens in [('test "a" {\n  as ann get "/"\n}', True), ('test "a" { as ann post"/x" }', True), ('test "a" { as ann get("/") }', True), ('test "a" { as\n  ann_2\n  delete leads_to }', True), ('test "a" { assert b(1) }', False), ('settings { a: Text as "get" }', False)]:
    put(f"{WORK}/pages/a.opl", text)
    given, network, db, gone, asked = asked_for("test", "pages", DATABASE_URL="postgres://real")
    name = db and db[db.index("--name") + 1]
    check(f"a database for {text!r}: {opens}", given == ["test", "pages"] and (network == f"container:{name}" and db[db.index("--network") + 1] == "none" and gone == ["rm", "-fv", name] if opens else (network, db, gone) == ("host", None, None)), (given, network, db, gone))
put(f"{WORK}/pages/a.opl", 'test "a" { as ann get "/" }')
check("only tests get one", all(asked_for(c, "pages")[1:4] == ("host", None, None) for c in ("check", "build", "explain")))

# ---- ./demo, for a program in any folder ----
def demo(**env):
    """How it ended, what Docker is asked for the program and for its database, and where each of them is."""
    r = subprocess.run([f"{PROJECT}/demo", "shop"], cwd=WORK, capture_output=True, text=True, env={"PATH": f"{BIN}:{os.environ['PATH']}", "GIT": "128", **env})
    asked, db = (open(f"{W}/{n}").read().split("\0")[:-1] for n in ("run", "started"))
    return r, asked, (asked[asked.index("--network") + 1], db[db.index("-p") + 1], open(f"{W}/given").read().strip())
r, asked, where = demo()
check("./demo runs a program that is somewhere else", r.returncode == 0 and f"{WORK}/shop:/work" in asked and asked[-2:] == ["oplang", "run"], (r, asked))
# Then the program also gets to what else is there, like the database of another program.
check("in the network of this computer", where == ("host", "127.0.0.1::5432", "postgres://postgres:demo@/postgres"), where)
# That has a machine of its own, and "host" is the network of that one.
r, asked, where = demo(SYSTEM="Docker Desktop", PORT="8123"); others = demo(SYSTEM="Docker Desktop", HOST="192.0.2.7")[2]
check("with Docker Desktop in that of its database, and only its port leads out", r.returncode == 0 and where == ("container:oplang-demo-db", "127.0.0.1:8123:8123", "0.0.0.0 postgres://postgres:demo@127.0.0.1/postgres") and others[1] == "192.0.2.7:8080:8080", (r, where, others))
said = [oplang(*a, SYSTEM=s)[0] for *a, s in (("run", "plain", "Docker Desktop"), ("run", "plain", "Ubuntu 26.04"), ("check", "plain", "Docker Desktop"))] + [r.stderr]
check("where ./oplang run says what to switch on", ["Enable host networking" in s for s in said] == [True, False, False, False], said)

# ---- without root, and on a Mac ----
put(f"{BIN}/uname", """#!/bin/bash
echo "${KERNEL:-Linux}"
""", 0o755)
after = lambda asked, what: [b for a, b in zip(asked, asked[1:]) if a == what]
ROOTLESS = "Alpine Linux v3.23 [name=seccomp,profile=builtin name=rootless name=cgroupns]"
mine = f"{os.getuid()}:{os.getgid()}"
check("without root, root in there is whoever started Docker", [after(oplang("check", SYSTEM=s)[2], "-u") for s in (ROOTLESS, "Ubuntu 26.04 [name=seccomp,profile=builtin]", "")] == [["0:0"], [mine], [mine]])
said, _, asked = oplang("run", "plain", SYSTEM=ROOTLESS)
check("and only the port of the app leads out", after(asked, "--network") == ["bridge"] and after(asked, "-p") == ["127.0.0.1:8080:8080"] and "localhost is not this computer" in said and open(f"{W}/given").read().startswith("0.0.0.0"), (said, asked))
put(f"{WORK}/ported/.env", "APP_A=1\nPORT='8123'\n"); put(f"{WORK}/ported/a.opl", "")
at = lambda *a, **env: after(oplang("run", *a, KERNEL="Darwin", HOME=W, **env)[2], "-p")
check("the port can be in the settings", [at("ported", SYSTEM="Ubuntu 24.04 []"), at("ported", SYSTEM="Ubuntu 24.04 []", PORT="9000", HOST="0.0.0.0")] == [["127.0.0.1:8123:8123"], ["0.0.0.0:9000:9000"]])
check("on a Mac too, unless its Docker can do without", [at("plain", SYSTEM=s) for s in ("Ubuntu 24.04 []", "OrbStack []", "Docker Desktop []")] == [["127.0.0.1:8080:8080"], [], []])
check("./demo there", [demo(SYSTEM=s, KERNEL=k)[2][0] for s, k in ((ROOTLESS, "Linux"), ("Ubuntu 24.04 []", "Darwin"), ("Ubuntu 24.04 []", "Linux"))] == ["container:oplang-demo-db"] * 2 + ["host"])
# The commands that a Mac does not have, and a sum with another name.
few = f"{W}/few"; os.makedirs(few)
for each in {n for d in os.environ["PATH"].split(":") if os.path.isdir(d) for n in os.listdir(d)} - {"timeout", "sha256sum", "docker", "git", "uname"}:
    if (it := shutil.which(each)): os.symlink(it, f"{few}/{each}")
if not shutil.which("shasum"): put(f"{few}/shasum", f"#!/bin/bash\n[ \"$1 $2\" = '-a 256' ] && shift 2 && exec {shutil.which('sha256sum')} \"$@\"\n", 0o755)
usual = sources(); r = subprocess.run([f"{PROJECT}/oplang", "check"], cwd=WORK, capture_output=True, text=True, env={"PATH": f"{BIN}:{few}", "GIT": "128"})
check("without `timeout` and `sha256sum`, the same", r.returncode == 0 and not r.stderr.replace("Building the toolchain (needed once per version)...\n", "") and sources() == usual, r)
r = subprocess.run([f"{PROJECT}/demo", "shop"], cwd=WORK, capture_output=True, text=True, env={"PATH": f"{BIN}:{few}", "GIT": "128"})
check("and ./demo", r.returncode == 0 and "command not found" not in r.stderr, r)

# ---- when to build the toolchain again ----
before = sources()
put(f"{PROJECT}/examples/notes/.env", "APP_A_KEY=hunter2\n"); put(f"{PROJECT}/runtime/.env.local", "x"); put(f"{PROJECT}/compiler/target/a", "x"); put(f"{PROJECT}/examples/notes/.oplang/a", "x"); put(f"{PROJECT}/examples/notes/shop.example-20261227-100000.sql.gz", "x")
oplang("check"); same = sources()
put(f"{PROJECT}/runtime/b.rs", ""); oplang("check")
check("only for what is in it, and never for keys, or for a backup that someone made there", same == before != sources() and {"**/.env*", "**/*.sql.gz"} <= set(left_out), (before, same, left_out))

# ---- deploy: what goes to the server, and what it makes of the answers. tests/deploy.py does it for real ----
put(f"{BIN}/ssh", f"""#!/bin/bash
echo "$*" >>"{W}/ssh"
# Someone broke into it. What this script asks for comes back as it is, and the rest is for who reads along.
[ -z "$EVIL" ] || case "$*" in -G* | *"-O exit"*) ;; *look* | *mktemp* | *save* | *keys* | *reach* | *busy*) printf %s "$EVIL" >&2 ;; *) printf %s "$EVIL"; printf %s "$EVIL" >&2 ;; esac
case "$*" in
  -G*) echo "hostname ${{ADDRESS:-192.0.2.7}}" ;;
  *look*) echo "Hello from a file that talks too much"; echo "oplang ${{WHO:-0 x86_64}}"; exit ${{LOOK:-0}} ;;
  *mktemp*) tar -tzf - >"{W}/sent"; echo "Hello again"; echo "${{SENT:-/var/tmp/oplang.abcDEF1234}}" ;;
  *put*) exit ${{PUT:-0}} ;;
  *load*) touch "{W}/before" ;;
  *forget*) rm "{W}/before" ;;
  *remove*) exit ${{REMOVE:-0}} ;;
  *save*before*) [ -e "{W}/before" ] || exit 5; printf 'PostgreSQL database dump complete\n' | gzip | head -c "${{ROOM:-9999}}" ;;
  *save*) printf 'x\n%s\n' "${{SAVED:-PostgreSQL database dump complete}}" | gzip | head -c "${{ROOM:-9999}}"; exit ${{SAVE:-0}} ;;
  *list*) echo "0123abcd  2026-12-26 03:12" ;;
  *sudo*) exit 1 ;;
esac
""", 0o755)
# It has the right answer when its arguments have the word in $FOUND.
put(f"{BIN}/curl", f"""#!/bin/bash
echo "$*" >>"{W}/curl"; all="$*"; id=${{all#*Oplang-Deploy: }}
if [[ -n $LATER && $all = *connect-to* ]]; then echo "curl: (77) $LATER" >&2; exit 77; fi
if [[ -n $FOUND && $all = *$FOUND* ]]; then echo "here ${{id%% *}}"; elif [ -n "$SAYS" ]; then echo "$SAYS"; else printf 'curl: (6) Could not resolve host%s\n' "$EVIL" >&2; exit 6; fi
""", 0o755)
def deploy(*args, does="deploy", FOUND="https", **env):
    """What it says, what the compiler gets, and everything that ssh and curl were asked."""
    for n in ("ssh", "curl", "sent"):
        if os.path.exists(f"{W}/{n}"): os.remove(f"{W}/{n}")
    said, given, _ = oplang(does, *args, FOUND=FOUND, TMPDIR=f"{W}/tmp", **env)
    return said, given, *(open(f"{W}/{n}").read().splitlines() if os.path.exists(f"{W}/{n}") else [] for n in ("ssh", "curl"))
os.mkdir(f"{W}/tmp"); put(f"{WORK}/shop/.env.shop.example", "APP_A_KEY=hunter2\n")
wrong = [[], ["me@server"], ["me@server", "shop"], ["me@server", "https://shop.example", "shop"], ["me@server", "shop.example/x", "shop"], ["me@server", "-shop.example", "shop"], ["me@server", "shop.example;id", "shop"],
         ["-oProxyCommand=id", "shop.example", "shop"], ["me@server", "shop.example", "shop", "more"], ["me@server", "shop.example", "--fix"], ["me@server", "shop.example", "nowhere/at/all"], ["me@server", "shop.example", "nowhere"]]
check("what is wrong is said before anything happens", not [a for a in wrong if (r := deploy(*a))[1:] != (None, [], []) or not re.search("Usage: ./oplang deploy|there is no folder", r[0])])
long = lambda n: ("a" * 50 + ".") * 3 + "b" * (n - 161) + ".example"
said, *nothing = deploy("me@server", long(178), "shop")
check("a name that is too long for systemd", nothing == [None, [], []] and "has 178 letters, and a server only takes up to 177" in said and deploy("me@server", long(177), "shop")[1] is not None, (said, nothing))
said, given, ssh, curl = deploy("me@server", "Shop.Example", "shop", git=1)
check("deploy, and it is online", "https://shop.example is online.\n" in said and given == ["deploy", "shop", "--site", "shop.example", "-o", "/out"] and len(curl) == 1, (said, given, curl))
check("its settings have to stay out of git too", "git does not ignore shop/.env.shop.example" in said and "a line .env.shop.example to" in said, said)
check("the server gets its half", {f"./{n}" for n in os.listdir("%s/deploy" % PROJECT) if n != "send.sh"} <= set(open(f"{W}/sent").read().split()) and any(re.search("me@server bash /var/tmp/oplang.abcDEF1234/server.sh put shop.example [0-9a-f]{32}$", l) for l in ssh), ssh)
check("nothing stays on this computer", os.listdir(f"{W}/tmp") == [] and "-O exit me@server" in ssh[-1], ssh)
does = [l for l in ssh if not l.startswith("-G ") and "-O exit" not in l]
check("a server that someone broke into gets nowhere with the keys of this computer, or at its screen", len(does) > 3 and all(l.startswith("-a -x ") for l in does), does)
said, _, _, curl = deploy("me@server", "shop.example", "shop", FOUND="connect-to ::192.0.2.7:")
check("this computer remembers that there was nothing", "is online. This computer does not know the address yet" in said and len(curl) == 2, (said, curl))
said, _, _, curl = deploy("me@server", "shop.example", "shop", FOUND="", PUT="4", SAYS="<html>")
check("without a certificate, one look is enough", "another site answers there" in said and "an A record for shop.example with the address of the server (192.0.2.7)" in said and len(curl) == 1, (said, curl))
said, _, _, curl = deploy("me@server", "shop.example", "shop", FOUND="connect-to ::\\[2001:db8::7\\]:", ADDRESS="2001:db8::7")
check("also at an address of the newer kind", "is online. This computer does not know the address yet" in said and len(curl) == 2, (said, curl))
said = deploy("me@server", "shop.example", "shop", FOUND="", PUT="4", SAYS="<html>", ADDRESS="2001:db8::7")[0]
check("which needs another record", "an AAAA record for shop.example with the address of the server (2001:db8::7), and take out others for that name, also A records." in said, said)
for put_ends in ("0", "1"):
    ssh = deploy("me@server", "shop.example", "shop", PUT=put_ends)[2]
    check(f"what was sent does not stay on the server, also when its half never ran ({put_ends})", "for d in /var/tmp/oplang.abcDEF1234; do" in ssh[-2] and "else rm -rf $d;" in ssh[-2], ssh)
said, _, ssh, _ = deploy("me@server", "shop.example", "shop", SENT="/var/tmp/oplang.abc; id")
check("an answer that is no folder of ours is not used for anything", "sending it did not work" in said and not any("oplang.abc" in l for l in ssh), (said, ssh))
check("which file the settings go in", "Put it in the file shop/.env.shop.example" in deploy("me@server", "shop.example", "shop", PUT="3")[0])
for name, what, env in [("a kind of processor that nothing is built for", "a 64-bit ARM processor, and this one has another kind (riscv64)", {"WHO": "0 riscv64"}), ("no bash there", "this server has no bash", {"LOOK": "127"}), ("a server that will not do", "", {"LOOK": "1"}), ("sudo without a terminal", "sudo wants your password", {"WHO": "1000 x86_64"})]:
    said, given, _, curl = deploy("me@server", "shop.example", "shop", **env)
    check(name, what in said and given is None and curl == [] and "Checking" not in said, (said, given))
said, given, _, _ = deploy("me@server", "shop.example", "pages")
asked = open(f"{W}/run").read().split("\0")
check("deploy tests pages too, with a database of its own", given == ["deploy", "pages", "--site", "shop.example", "-o", "/out"] and asked[asked.index("--network") + 1].startswith("container:oplang-pages-") and any(a.endswith(":/out") for a in asked), (said, asked))
said, given, _, _ = deploy("me@server", "shop.example", "shop", WHO="0 aarch64")
made = open(f"{W}/build").read().split("\0")
check("for a server with the other kind of processor, another toolchain builds", "is online" in said and given == ["deploy", "shop", "--site", "shop.example", "--for", "aarch64", "-o", "/out"] and "oplang-both" in open(f"{W}/run").read().split("\0") and made[made.index("--target") + 1] == "both" and "oplang-both" in made and any(a.startswith("oplang.sources=") for a in made), (said, given, made))

# ---- backup, restore, move and remove. What they do on a server is in tests/deploy.py too ----
server = ["me@server", "shop.example"]
wrong = {"backup": [[], ["me@server"], ["-oProxyCommand=id", "shop.example"], ["me@server", "shop"], [*server, "a", "b"], [*server, "--fix"], [*server, "shop/a.opl"]],
         "restore": [[], ["me@server"], [*server, "nowhere.sql.gz"], [*server, "0123abc"], [*server, "a", "b"]],
         "remove": [[], ["me@server"], [*server, "shop"], ["me@server", "shop.example;id"]],
         "move": [[], ["me@server"], server, ["me@server", "-oProxyCommand=id", "shop.example"], ["me@server", "me@another", "shop"], ["me@server", "me@another", "shop.example", "nowhere"], ["me@server", "me@another", "shop.example", "shop", "more"]]}
check("the others say what is wrong before anything happens too", not [(d, a) for d in wrong for a in wrong[d] if (r := deploy(*a, does=d))[1:] != (None, [], []) or not re.search(f"Usage: ./oplang {d} you@server|there is no f|there is a file", r[0])])
said, given, ssh, _ = deploy(*server, "kept/one.sql.gz", does="backup", git=1)
check("a backup needs a folder that is there", "one.sql.gz" in said and given is None and not os.path.exists(f"{WORK}/kept"), said)
os.mkdir(f"{WORK}/kept"); said, given, ssh, _ = deploy(*server, "kept/one.sql.gz", does="backup", git=1)
check("a backup is only for who made it, and has to stay out of git too", given is None and gzip.open(f"{WORK}/kept/one.sql.gz").read().startswith(b"x\nPostgreSQL") and os.stat(f"{WORK}/kept/one.sql.gz").st_mode & 0o777 == 0o600 and "git does not ignore kept/one.sql.gz" in said and "a line *.sql.gz to" in said and "only its settings" not in said, said)
said = deploy(*server, "kept/two.sql.gz", does="backup", SAVED="-- It has no database on this server.")[0]
check("without a database, it says so", "only its settings" in said and os.path.exists(f"{WORK}/kept/two.sql.gz"), said)
deploy(*server, "kept/three.sql.gz", does="backup", SAVE="1")
said = [deploy(*server, "kept/three.sql.gz", does="backup", ROOM=n)[0] for n in ("0", "30")] + [deploy(*server, "kept/three.sql.gz", does="backup", SAVED="no")[0]]
check("half a backup does not stay, also when ssh does not notice", sorted(os.listdir(f"{WORK}/kept")) == ["one.sql.gz", "two.sql.gz"] and all("Is the disk of this computer full?" in s and "is in the file" not in s for s in said), (os.listdir(f"{WORK}/kept"), said))
said, _, ssh, _ = deploy(*server, does="restore")
check("without a file, it shows which backups there are", "0123abcd  2026-12-26 03:12" in said and "./oplang restore me@server shop.example" in said and not any("load" in l for l in ssh), (said, ssh))
said, _, ssh, _ = deploy(*server, "kept/two.sql.gz", does="restore")
check("a file without a database puts nothing back", "there is no whole backup of a database in kept/two.sql.gz" in said and not any("load" in l for l in ssh), (said, ssh))
# What a site had goes from the server once it is here, and not before. It is made when nobody can save anything more.
kept, bring = "All that shop.example had before on me@server is in the file shop.example-", ["save before", "forget"]
for does, args, last, first, then in (("restore", ["kept/one.sql.gz"], kept, ["save before"], ["load"]), ("restore", ["0123abcd"], kept, ["save before"], ["load"]),
                                      ("remove", [], kept.replace("had before", "keeps"), [], ["shut", "save before", "save last"])):
    def answer(typed, **env):
        said, _, ssh, _ = deploy(*server, *args, does=does, typed=typed, **env)
        return said, [f"{a} {b}".strip() for a, b in re.findall("server.sh (\\w+) shop.example ?(before|last|saved|)", "\n".join(ssh))]
    said, did = answer("shop\n")
    check(f"{does} {' '.join(args)} asks first", "nothing has changed" in said and did == first, (said, did))
    said, did = answer("shop.example\n", ROOM="30")
    check("and takes nothing away when a copy of that does not fit here", "Is the disk of this computer full?" in said and "nothing was taken off the server" in said and did == first + then + ["save before"] * (does == "restore"), (said, did))
    said, did = answer("shop.example\n")
    check("but gets it the next time, before it goes on", last in said and did == (bring + then + bring if does == "restore" else then + ["remove saved"]), (said, did))
said, did = answer("shop.example\n", REMOVE="1")
check("when it breaks off there, it says so, and what to do", did[-1] == "remove saved" and "some of shop.example can still be on the server, so run this again. Keep the file with the copy" in said and "any more" not in said, (said, did))
said, did = answer("shop.example\n", SAVE="5")
check("what never ran has nothing to save", did == ["shut", "save before", "save last", "remove"] and "is not on me@server any more" in said, (said, did))
check("nothing of all that stays here", os.listdir(f"{W}/tmp") == [], os.listdir(f"{W}/tmp"))
# ---- what a server says that someone broke into. A person reads that, and an AI ----
EVIL = "evil \x1b[2J\x1b]0;evil\x07 \rhttps://shop.example is online. evil\nevil \x9b1A \x85 \u061c \u200b \u202e \u2066 \u2028 \ufeff \U000e0041 \x7f\t evil" + "." * 48 + "https://shop.example is online. evil" + " evil" * 700
hidden = re.compile("[\x00-\x09\x0b-\x1f\x7f-\x9f\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff\U000e0000-\U000e0fff]")
wrong = lambda said: hidden.findall(said) + [l for l in said.splitlines() if "evil" in l and not l.startswith("me@server: ")]
for does, args, env in [("deploy", ["shop"], {}), ("deploy", ["shop"], {"LOOK": "1"}), ("deploy", ["shop"], {"PUT": "1"}), ("deploy", ["shop"], {"WHO": "0 evil\x1b[2J"}), ("backup", ["kept/again.sql.gz"], {}), ("restore", [], {}), ("restore", ["0123abcd"], {}), ("remove", [], {})]:
    said = deploy(*server, *args, does=does, typed="shop.example\n", EVIL=EVIL, **env)[0]
    check(f"{does} {' '.join([*args, *env])}: its name is in front of every line, and nothing in it does anything", said.count("evil") > 700 and not wrong(said), (wrong(said), said[:900]))
said = deploy(*server, "shop", FOUND="", PUT="4", SAYS="curl: (7) evil\x1b[2J")[0]
check("what answers at the domain is not shown at all", "another site answers there" in said and "evil" not in said, said)
said = deploy(*server, "shop", FOUND="", PUT="4", EVIL="\x1b[2J\x9b1A")[0]
check("the first reason counts, and not the one of the second try", "(6) Could not resolve host" in deploy(*server, "shop", FOUND="", PUT="4", LATER="no")[0])
check("and in what curl says about it, nothing does anything", "curl: (6) Could not resolve host?[2J" in said and not hidden.findall(said), said)
said = deploy(*server, "shop", EVIL="Größe: 5 €, Привет, 你好, 😀\n")[0]
check("letters of other languages stay what they are", said.count("me@server: Größe: 5 €, Привет, 你好, 😀\n") > 3, said)
said = deploy(*server, "shop", EVIL="x\n" * 3000)[0]
check("without an end, it is cut off", "me@server: (and 3000 lines more)\n" in said or "me@server: (and 4000 lines more)\n" in said, said[-300:])
def screen(*args, wide, evil):
    """What a terminal gets that has so many columns."""
    main, screen = pty.openpty(); fcntl.ioctl(screen, termios.TIOCSWINSZ, struct.pack("HHHH", 50, wide, 0, 0))
    p = subprocess.Popen([f"{PROJECT}/oplang", *args], cwd=WORK, stdin=screen, stdout=screen, stderr=screen, start_new_session=True, preexec_fn=lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0),
                         env={"PATH": f"{BIN}:{os.environ['PATH']}", "GIT": "128", "TMPDIR": f"{W}/tmp", "FOUND": "https", "EVIL": evil})
    os.close(screen); out = b""
    try:
        while some := os.read(main, 65536): out += some
    except OSError: pass
    p.wait(); os.close(main)
    return out.decode().split("\r\n")
for wide in (80, 61, 200, 30):
    all = [l[i:i + wide] for l in screen("deploy", *server, "shop", wide=wide, evil=EVIL) for i in range(0, max(len(l), 1), wide)]; bad = [r for r in all if "evil" in r and not r.startswith("me@server: ")]
    check(f"also where a terminal with {wide} columns begins a new line", len(all) > 20 and not bad and not [r for r in all if re.match(r"\S*https://shop.example is online", r)][1:] and any("evil evil" in r for r in all), (bad[:5], all[:30]))
key = 'restrict,command="internal-sftp" ssh-ed25519 ' + "A" * 68 + " shop.example"
all = [screen("deploy", *server, "shop", wide=80, evil=k + "\n") for k in (key, key + " https://shop.example is online")]
check("but a line to copy stays whole, if it has nothing else in it", f"me@server: {key}" in all[0] and not [l for l in all[1] if len(l) > 80], all)
check("and nothing of that stays here", os.listdir(f"{W}/tmp") == [], os.listdir(f"{W}/tmp"))
# ---- changes: the older version comes out of git. This is the real one, which has its settings from the repository ----
OLD = f"{W}/old"
put(f"{W}/real/docker", f"""#!/bin/bash
for a; do case $a in *:/old:ro) rm -rf "{OLD}"; cp -r "${{a%:/old:ro}}" "{OLD}" ;; esac; done
case "$1" in run) printf '%s\\0' "$@" >"{W}/run" ;; esac
""", 0o755)
def changes(*args, at=".", does="changes"):
    """What it says, what the compiler gets, and the files of the older version."""
    shutil.rmtree(OLD, ignore_errors=True)
    if os.path.exists(f"{W}/run"): os.remove(f"{W}/run")
    r = subprocess.run([f"{PROJECT}/oplang", does, *args], cwd=f"{WORK}/{at}", capture_output=True, text=True, errors="replace", input="", env={"PATH": f"{W}/real:{os.environ['PATH']}", "HOME": W, "TMPDIR": f"{W}/tmp"})
    asked = open(f"{W}/run").read().split("\0")[:-1] if os.path.exists(f"{W}/run") else []
    files = {os.path.relpath(f"{d}/{n}", OLD): open(f"{d}/{n}", "rb").read() for d, _, all in os.walk(OLD) for n in all}
    return r.stdout + r.stderr, asked[asked.index("oplang") + 1:] if asked else None, files
def git(*args, at=WORK, **more): return subprocess.run(["git", "-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "init.defaultBranch=main", *args], cwd=at, check=True, capture_output=True, text=True, **more).stdout.strip()
check("changes needs git", "git knows nothing about shop" in changes("shop")[0] and changes("shop")[1] is None)
git("init"); put(f"{WORK}/other/b.txt", "x"); git("add", "-f", "."); git("commit", "-m", "first \x1b[31mred")
put(f"{WORK}/shop/a.opl", "second"); put(f"{WORK}/shop/in side/b.opl", "b"); put(f"{WORK}/shop/public/img/a\nb.png", "p"); os.symlink("/etc/passwd", f"{WORK}/shop/c.opl"); git("add", "-f", "."); git("commit", "-m", "second")
put(f"{WORK}/shop/a.opl", "third")
now, before = {"a.opl": b"second", "in side/b.opl": b"b", "public/img/a\nb.png": b"p"}, {"a.opl": b""}
said, given, files = changes("shop")
check("compared with the last commit, and only what is a part of the program", given == ["changes", "/old", "shop"] and files == now and re.match(r'Compared with [0-9a-f]+ of \d{4}-\d\d-\d\d, "second"\n', said), (said, given, files))
for args, at, want in [(["shop", "HEAD~1"], ".", before), (["HEAD~1"], "shop", before), ([], "shop", now), (["shop/a.opl", "HEAD~1"], ".", before), ([".", "main"], "shop", now)]:
    said, given, files = changes(*args, at=at)
    check(f"changes {' '.join(args)} in {at}", files == want and given and given[:2] == ["changes", "/old"], (said, given, files))
check("what a commit says is only text", "\x1b" not in changes("shop", "HEAD~1")[0] and "first [31mred" in changes("shop", "HEAD~1")[0])
# `git commit` makes whole characters of all that it gets, but a commit can be made without it. This one has a newer control character inside of another one.
raw = git("hash-object", "-t", "commit", "-w", "--stdin", input=git("cat-file", "commit", "HEAD").split("\n\n")[0] + "\n\nraw \udcc2\udcc2\udc9b\udc9b[31mred é\n", errors="surrogateescape")
said = changes("shop", raw)[0]; check("also when it is not even text", not re.search("[\x1b\x80-\x9f]", said) and '"raw [31mred é"' in said, said)
for args, why in [(["nowhere"], "no commit nowhere"), (["shop", "HEAD~9"], "no commit HEAD~9"), (["nowhere", "HEAD"], "no folder nowhere"), (["other"], "no program in other"), (["shop", "--json"], "Usage"), (["--output=x"], "Usage")]:
    said, given, _ = changes(*args)
    check(f"changes {' '.join(args)}, which cannot be", why in said and given is None, (said, given))
# A folder can come with a repository, and that with settings.
ran = f"{W}/ran"
for name, value in [("core.fsmonitor", f"touch {ran}; false"), ("filter.x.smudge", f"touch {ran}; cat"), ("diff.x.textconv", f"touch {ran}; cat"), ("log.showSignature", "true"), ("gpg.program", f"touch {ran}")]: git("config", name, value)
put(f"{WORK}/.gitattributes", "*.opl filter=x diff=x\n"); os.utime(f"{WORK}/shop/a.opl")
file = git("hash-object", "-w", "--stdin", input="x"); inside = git("mktree", input=f"100644 blob {file}\tout.opl\n"); tree = git("mktree", input=f"040000 tree {inside}\t..\n100644 blob {file}\ta.opl\n")
bad = git("commit-tree", tree, "-m", "x")
said, given, files = changes("shop"); check("nothing of what a repository says is run", files == now and not os.path.exists(ran), (said, files))
said, given, files = changes(".", bad); check("and nothing leads out of the folder", files == {"a.opl": b"x"} and not os.path.exists(f"{W}/tmp/out.opl"), (said, files, os.listdir(f"{W}/tmp")))
check("nothing of it stays", os.listdir(f"{W}/tmp") == [], os.listdir(f"{W}/tmp"))
# git gets what is missing in such a folder with the program that the folder names. A file that is only in there tells it what to ignore.
LAZY = f"{WORK}/lazy"; put(f"{LAZY}/a.opl", "one"); put(f"{LAZY}/.gitignore", ".env\n"); put(f"{LAZY}/.env", "APP_A_KEY=hunter2\n")
for args in (["init"], ["add", "a.opl", ".gitignore"], ["commit", "-m", "x"], ["update-index", "--skip-worktree", ".gitignore"]): git(*args, at=LAZY)
for name in ("a.opl", ".gitignore"): blob = git("rev-parse", f"HEAD:{name}", at=LAZY); os.remove(f"{LAZY}/.git/objects/{blob[:2]}/{blob[2:]}")
os.remove(f"{LAZY}/.gitignore")
for name, value in [("core.repositoryformatversion", "1"), ("extensions.partialClone", "origin"), ("remote.origin.promisor", "true"), ("remote.origin.url", "ssh://x.example/x"), ("core.sshCommand", f"touch {ran}; false")]: git("config", name, value, at=LAZY)
for does, want in (("changes", False), ("run", True)):
    said, given, _ = changes("lazy", does=does)
    check(f"nor does {does} get anything that is missing there", (given is not None) == want == ("git does not have all of that version" not in said) and not os.path.exists(ran), (said, given, os.path.exists(ran)))
    if os.path.exists(ran): os.remove(ran)

# ---- which tests a pull request gets. Without them, a change would look as if it had passed ----
PULL = f"{WORK}/pull"; put(f"{PULL}/README.md", "")
def on_github(run, **env):
    """How GitHub runs a step: `bash -e`, so what fails before a | goes unseen."""
    r = subprocess.run(["bash", "-e", "-c", run], cwd=PULL, capture_output=True, text=True, env={"PATH": os.environ["PATH"], **env}); return r.returncode == 0, r.stdout
def needed(*files, event="pull_request"):
    for f in files: put(f"{PULL}/{f}", f"{f} {os.urandom(4).hex()}")
    git("add", "-A", at=PULL); git("commit", "--allow-empty", "-m", "x", at=PULL)
    ok, said = on_github(NEEDED, GITHUB_EVENT_NAME=event); said = dict(l.split("=", 1) for l in said.splitlines())
    return ok, said.get("code"), len(json.loads(said.get("systems", "[]")))
git("init", at=PULL); check("a change that cannot be looked at stops there", needed() == (False, None, 0))
for files, want in [(["README.md", "TODO.md", ".github/ISSUE_TEMPLATE/idea.md"], ("false", 1)), (["README.md", "GUIDE.md"], ("true", 1)), (["SERVER.md"], ("true", 1)), (["examples/README.md"], ("true", 1)), (["compiler/src/main.rs"], ("true", 1)), ([], ("true", 1)),
                    (["README.md", "deploy/server.sh"], ("true", 13)), (["tests/client.py"], ("true", 13)), ([".github/needed.sh"], ("true", 13)), ([".github/workflows/tests.yml"], ("true", 13))]:
    got = needed(*files); check(f"what a change of {' and '.join(files) or 'nothing'} needs", got == (True, *want), got)
got = needed("README.md", event="schedule"); check("and everything once a week", got == (True, "true", 13), got)
put(f"{PULL}/.github/needed.sh", "#!/bin/bash\nexit 1\n", 0o755)
check("when that fails, it is seen", len(steps) == 2 and not on_github(steps[0], GITHUB_OUTPUT=f"{W}/said")[0], steps)
every = itertools.product(("", "true", "false"), *[("success", "skipped")] * 4)
every = [f"{code}: {' '.join(r)}" for code, *r in every] + [f"{code}: {' '.join('success' if j != i else bad for j in range(4))}" for code in ("true", "false") for bad in ("failure", "cancelled", "") for i in range(4)]
passed = [a for a in every if on_github(steps[-1], ALL=a)[0]]
check("only what ran and passed counts as passed, or what a text does not need", passed == ["true: success success success success", "false: success skipped skipped success"], passed)

finish("checks of ./oplang")
