"""Checks ./oplang itself, with a `docker`, `git`, `ssh` and `curl` that only write
down what they are asked. Usage: wrapper.py, from the folder of the project"""
import os, re, shutil, subprocess, tempfile
from client import check, finish

W = tempfile.mkdtemp()
PROJECT, WORK, BIN = (f"{W}/{n}" for n in ("project", "work", "bin"))
def put(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: f.write(text)
    os.chmod(path, mode)
for name in ("Dockerfile", "GUIDE.md", "runtime/a.rs", "compiler/a.rs", "examples/notes/a.opl", "tests/cases.opl"): put(f"{PROJECT}/{name}", name)
shutil.copy("oplang", PROJECT); shutil.copytree("deploy", f"{PROJECT}/deploy")
known = set(re.findall(r"`(OP_[A-Z_]+)`", open("README.md", encoding="utf-8").read()))
# There is no image yet, so the first question is for one with the right sources.
put(f"{BIN}/docker", f"""#!/bin/bash
case "$1 $*" in image*Architecture*) echo amd64 ;; image*) ;; *) printf '%s\\0' "$@" >"{W}/$1" ;; esac
""", 0o755)
put(f"{BIN}/git", f"""#!/bin/bash
printf '%s ' "$@" >"{W}/git"; exit "$GIT"
""", 0o755)

def oplang(*args, git=128, **env):
    """What it says, what `docker run` gets after the name of the image, and all of it."""
    for n in ("run", "build", "git"):
        if os.path.exists(f"{W}/{n}"): os.remove(f"{W}/{n}")
    r = subprocess.run([f"{PROJECT}/oplang", *args], cwd=WORK, capture_output=True, text=True, stdin=subprocess.DEVNULL, env={"PATH": f"{BIN}:{os.environ['PATH']}", "GIT": str(git), **env})
    asked = open(f"{W}/run").read().split("\0")[:-1] if os.path.exists(f"{W}/run") else []
    return r.stdout + r.stderr, asked[asked.index("oplang") + 1:] if asked else None, asked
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
check("every setting in the README goes along", len(known) > 10 and known <= set(named), known - set(named))
check("settings go along by name, so that no list of programs shows a key", {"APP_B_KEY", "APP_NAME", "DATABASE_URL"} <= set(named) and "OTHER" not in named and "hunter2" not in " ".join(asked) + said, asked)

# ---- a program is built outside its folder, so a build that came with the folder is never used ----
def built():
    asked = oplang("build", ".")[2]
    return next((b for a, b in zip(asked, asked[1:]) if a == "-e" and b.startswith("OPLANG_BUILD=")), ""), "oplang-build:/build" in [b for a, b in zip(asked, asked[1:]) if a == "-v"]
here = built()
os.chdir(f"{WORK}/shop"); inside, WORK = WORK, f"{WORK}/shop"; there = built()
os.chdir(inside); WORK = inside
check("programs are built outside their folder, each folder in a place of its own", re.fullmatch("OPLANG_BUILD=/build/[0-9a-f]{16}", here[0]) and here[1] and there[1] and here == built() and there[0] != here[0], (here, there))

# ---- when to build the toolchain again ----
before = sources()
put(f"{PROJECT}/examples/notes/.env", "APP_A_KEY=hunter2\n"); put(f"{PROJECT}/runtime/.env.local", "x"); put(f"{PROJECT}/compiler/target/a", "x"); put(f"{PROJECT}/examples/notes/.oplang/a", "x")
oplang("check"); same = sources()
put(f"{PROJECT}/runtime/b.rs", ""); oplang("check")
check("only for what is in it, and never for keys", same == before != sources(), (before, same))

# ---- deploy: what goes to the server, and what it makes of the answers. tests/deploy.py does it for real ----
put(f"{BIN}/ssh", f"""#!/bin/bash
echo "$*" >>"{W}/ssh"
case "$*" in
  -G*) echo "hostname ${{ADDRESS:-192.0.2.7}}" ;;
  *look*) echo "Hello from a file that talks too much"; echo "oplang ${{WHO:-0 x86_64}}"; exit ${{LOOK:-0}} ;;
  *mktemp*) tar -tzf - >"{W}/sent"; echo "Hello again"; echo "${{SENT:-/tmp/oplang.abcDEF1234}}" ;;
  *put*) exit ${{PUT:-0}} ;;
  *sudo*) exit 1 ;;
esac
""", 0o755)
# It has the right answer when its arguments have the word in $FOUND.
put(f"{BIN}/curl", f"""#!/bin/bash
echo "$*" >>"{W}/curl"; all="$*"; id=${{all#*Oplang-Deploy: }}
if [[ -n $FOUND && $all = *$FOUND* ]]; then echo "here ${{id%% *}}"; else echo "${{SAYS:-curl: (6) Could not resolve host}}"; fi
""", 0o755)
def deploy(*args, FOUND="https", **env):
    """What it says, what the compiler gets, and everything that ssh and curl were asked."""
    for n in ("ssh", "curl", "sent"):
        if os.path.exists(f"{W}/{n}"): os.remove(f"{W}/{n}")
    said, given, _ = oplang("deploy", *args, FOUND=FOUND, TMPDIR=f"{W}/tmp", **env)
    return said, given, *(open(f"{W}/{n}").read().splitlines() if os.path.exists(f"{W}/{n}") else [] for n in ("ssh", "curl"))
os.mkdir(f"{W}/tmp"); put(f"{WORK}/shop/.env.shop.example", "APP_A_KEY=hunter2\n")
wrong = [[], ["me@server"], ["me@server", "shop"], ["me@server", "https://shop.example", "shop"], ["me@server", "shop.example/x", "shop"], ["me@server", "-shop.example", "shop"], ["me@server", "shop.example;id", "shop"],
         ["-oProxyCommand=id", "shop.example", "shop"], ["me@server", "shop.example", "shop", "more"], ["me@server", "shop.example", "--fix"], ["me@server", "shop.example", "nowhere/at/all"], ["me@server", "shop.example", "nowhere"]]
check("what is wrong is said before anything happens", not [a for a in wrong if (r := deploy(*a))[1:] != (None, [], []) or not re.search("Usage: ./oplang deploy|there is no folder", r[0])])
said, given, ssh, curl = deploy("me@server", "Shop.Example", "shop", git=1)
check("deploy, and it is online", "https://shop.example is online.\n" in said and given == ["deploy", "shop", "--site", "shop.example", "-o", "/out"] and len(curl) == 1, (said, given, curl))
check("its settings have to stay out of git too", "git does not ignore shop/.env.shop.example" in said, said)
check("the server gets its half", {"./server.sh", "./caddy.sources"} <= set(open(f"{W}/sent").read().split()) and any(re.search("me@server bash /tmp/oplang.abcDEF1234/server.sh put shop.example [0-9a-f]{32}$", l) for l in ssh), ssh)
check("nothing stays on this computer", os.listdir(f"{W}/tmp") == [] and "-O exit me@server" in ssh[-1], ssh)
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
    check(f"what was sent does not stay on the server, also when its half never ran ({put_ends})", ssh[-2].endswith("me@server rm -rf /tmp/oplang.abcDEF1234"), ssh)
said, _, ssh, _ = deploy("me@server", "shop.example", "shop", SENT="/tmp/oplang.abc; id")
check("an answer that is no folder of ours is not used for anything", "sending it did not work" in said and not any("oplang.abc" in l for l in ssh), (said, ssh))
check("which file the settings go in", "Put it in the file shop/.env.shop.example" in deploy("me@server", "shop.example", "shop", PUT="3")[0])
for name, what, env in [("another kind of processor", "another kind of processor (aarch64)", {"WHO": "0 aarch64"}), ("no bash there", "this server has no bash", {"LOOK": "127"}), ("a server that will not do", "", {"LOOK": "1"}), ("sudo without a terminal", "sudo wants your password", {"WHO": "1000 x86_64"})]:
    said, given, _, curl = deploy("me@server", "shop.example", "shop", **env)
    check(name, what in said and given is None and curl == [] and "Checking" not in said, (said, given))
finish("checks of ./oplang")
