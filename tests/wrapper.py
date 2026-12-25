"""Checks ./oplang itself, with a `docker` and a `git` that only write down what
they are asked. Usage: wrapper.py, from the folder of the project"""
import os, re, shutil, subprocess, tempfile
from client import check, finish

W = tempfile.mkdtemp()
PROJECT, WORK, BIN = (f"{W}/{n}" for n in ("project", "work", "bin"))
def put(path, text, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: f.write(text)
    os.chmod(path, mode)
for name in ("Dockerfile", "GUIDE.md", "runtime/a.rs", "compiler/a.rs", "examples/notes/a.opl", "tests/cases.opl"): put(f"{PROJECT}/{name}", name)
shutil.copy("oplang", PROJECT)
known = set(re.findall(r"`(OP_[A-Z_]+)`", open("README.md", encoding="utf-8").read()))
# There is no image yet, so the first question is for one with the right sources.
put(f"{BIN}/docker", f"""#!/bin/bash
[ "$1" = image ] || printf '%s\\0' "$@" >"{W}/$1"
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

# ---- when to build the toolchain again ----
before = sources()
put(f"{PROJECT}/examples/notes/.env", "APP_A_KEY=hunter2\n"); put(f"{PROJECT}/runtime/.env.local", "x"); put(f"{PROJECT}/compiler/target/a", "x"); put(f"{PROJECT}/examples/notes/.oplang/a", "x")
oplang("check"); same = sources()
put(f"{PROJECT}/runtime/b.rs", ""); oplang("check")
check("only for what is in it, and never for keys", same == before != sources(), (before, same))
finish("checks of ./oplang")
