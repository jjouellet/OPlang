"""Puts small mistakes into the compiler and the runtime, one at a time, and says which of them no
test notices: a condition the wrong way around, one half of an `and` or an `or` left out, `<` where
there was `<=`. What it finds is a place that needs a test, or a condition that does nothing.

  tests/mistakes.sh [compiler | runtime | server] [how many] [seed]

With KEEP=1, `server` takes the programs that it built the last time.

`compiler` and `runtime` use their own tests. `server` builds the test programs with a runtime that
has such mistakes, and attacks each of them with live.py, when the runtime's own tests saw nothing. All mistakes are built in at once, and the
setting MISTAKE says which one is there, so this takes minutes, and not days."""
import json, os, random, re, shutil, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor

HOME, HERE = "/t/mistakes", "/w"
PLANTED = """
pub mod planted {
    static WHICH: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| std::env::var("MISTAKE").ok().and_then(|n| n.parse().ok()).unwrap_or(0));
    /// Without a mistake, the places that something gets to are written down.
    static REACHED: std::sync::LazyLock<Option<std::fs::File>> = std::sync::LazyLock::new(|| std::fs::File::options().append(true).create(true).open(std::env::var("REACHED").ok()?).ok());
    static BEFORE: [std::sync::atomic::AtomicBool; 4000] = [const { std::sync::atomic::AtomicBool::new(false) }; 4000];
    pub fn is(n: usize) -> bool {
        if let Some(mut file) = REACHED.as_ref() {
            if !BEFORE[n].swap(true, std::sync::atomic::Ordering::Relaxed) { let _ = std::io::Write::write_all(&mut file, format!("{n}\\n").as_bytes()); }
        }
        *WHICH == n
    }
    pub fn no(n: usize, c: bool) -> bool { c != is(n) }
    pub fn left_out(n: usize, c: bool, all: bool) -> bool { if is(n) { all } else { c } }
}
"""
SIMPLE = r"[\w.()&*\[\]:' +-]+?"

def parts(text, word):
    """`a && (b || c)` in its parts, outside of parentheses and quotes."""
    out, depth, start, i, quote = [], 0, 0, 0, None
    while i < len(text):
        c = text[i]
        if quote:
            if c == "\\": i += 1
            elif c == quote: quote = None
        elif c == '"': quote = c
        elif c == "'" and re.match(r"'(\\.|[^\\])'", text[i:]): i += len(re.match(r"'(\\.|[^\\])'", text[i:])[0]) - 1
        elif c in "([{": depth += 1
        elif c in ")]}": depth -= 1
        elif depth == 0 and text.startswith(word, i): out.append(text[start:i]); i += len(word); start = i; continue
        i += 1
    return [*out, text[start:]]

def ways(cond):
    """The mistakes that fit in here: what stands there instead, with N for the number."""
    yield "the other way around", f"crate::planted::no(N, {cond})"
    for word, all in ((" || ", "false"), (" && ", "true")):
        all_of = parts(cond, word)
        if len(all_of) > 1:
            for i, p in enumerate(all_of): yield f"without `{p.strip()}`", word.join([*all_of[:i], f"crate::planted::left_out(N, {p}, {all})", *all_of[i + 1:]])
            break
    if m := re.fullmatch(rf"({SIMPLE}) (<=|>=|<|>) ({SIMPLE})", cond):
        other = {"<": "<=", "<=": "<", ">": ">=", ">=": ">"}[m[2]]
        yield f"`{other}` for `{m[2]}`", f"if crate::planted::is(N) {{ {m[1]} {other} {m[3]} }} else {{ {cond} }}"

def only_for_tests(text):
    """The lines of what is only there for the tests: what follows `#[cfg(test)]` or `#[test]`, up to its `;` or to the end of its braces.
    The rest of the file is not, also when it comes after that."""
    # What is in quotes and in comments has braces too, and is no code.
    bare = re.sub(r"""//[^\n]*|/\*.*?\*/|b?r(#*)".*?"\1|b?"(?:\\.|[^"\\])*"|b?'(?:\\.[^']*|[^'\\])'""", lambda m: re.sub(r"[^\n]", " ", m[0]), text, flags=re.S)
    out, depth, inside = set(), 0, False
    for i, line in enumerate(bare.split("\n")):
        if not inside and re.match(r"\s*#\[(cfg\(test\)|test)\]|mod tests\b", line): inside, depth = True, 0; line = re.sub(r"^\s*#\[[^\]]*\]", "", line)
        if not inside: continue
        out.add(i)
        for c in line:
            if c in "([{": depth += 1
            elif c in ")]}": depth -= 1
            if depth == 0 and c in ";}": inside = False; break
    return out

def plant(folder, files):
    """Finds all places, and writes one of the ways into each line. More than one in a line would be in each other's way."""
    places, r = [], random.Random(7)
    for file in files:
        text = open(f"{folder}/{file}", encoding="utf-8").read()
        lines, tests = text.split("\n"), only_for_tests(text)
        for i, line in enumerate(lines):
            if i in tests: continue
            m = re.fullmatch(r"(\s*(?:\} else )?if |\s*while |.* if )(.+?)( \{| => .*)", line)
            if not m or re.search(r"\blet\b|//|matches!\($", m[2]) or line.lstrip().startswith("//") or m[1].count('"') % 2 or (m[1].strip() not in ("if", "while", "} else if") and not m[3].startswith(" =>")): continue
            if any(m[2].count(a) != m[2].count(b) for a, b in ("()", "{}", "[]")): continue
            what, new = r.choice(list(ways(m[2])))
            n = len(places) + 1; lines[i] = m[1] + new.replace("(N", f"({n}") + m[3]
            if new.startswith("if "): lines[i] = m[1] + "(" + new.replace("(N", f"({n}") + ")" + m[3]
            places.append((n, file, i + 1, line.strip(), what))
        with open(f"{folder}/{file}", "w", encoding="utf-8") as f: f.write("\n".join(lines))
    return places

def copy():
    os.makedirs(HOME, exist_ok=True)
    folder = f"{HOME}/{sys.argv[1]}"; shutil.rmtree(folder, ignore_errors=True); os.makedirs(folder)
    for d in ("compiler", "runtime", "examples", "tests", "deploy", "tool", "bench"):
        if os.path.exists(f"{HERE}/{d}"): shutil.copytree(f"{HERE}/{d}", f"{folder}/{d}", ignore=shutil.ignore_patterns("target", ".oplang", "__pycache__", "node_modules", ".target"))
    for f in os.listdir(HERE):
        if os.path.isfile(f"{HERE}/{f}"): shutil.copy(f"{HERE}/{f}", folder)
    return folder

def cargo(folder, part, *args):
    """Builds, and takes out what cannot stand in its place, like something in a `const fn`."""
    env = {**os.environ, "CARGO_TARGET_DIR": f"{HOME}/build-{part}", "RUSTFLAGS": "-Awarnings", "CARGO_PROFILE_TEST_OPT_LEVEL": "1", "CARGO_PROFILE_DEV_OPT_LEVEL": "1"}
    for _ in range(12):
        r = subprocess.run(["cargo", *args, "--locked", "--message-format=json"], cwd=f"{folder}/{part}", env=env, capture_output=True, text=True)
        if r.returncode == 0: return [m["executable"] for l in r.stdout.splitlines() if l.startswith("{") and (m := json.loads(l)).get("executable")]
        wrong = {(s["file_name"], s["line_start"]) for l in r.stdout.splitlines() if l.startswith("{") and (m := json.loads(l)).get("reason") == "compiler-message" and m["message"]["level"] == "error" for s in m["message"]["spans"]}
        gone = [p for p in PLACES if any(p[1].endswith(f.split("runtime/")[-1].removeprefix("../")) and p[2] == n for f, n in wrong)]
        if not gone: sys.exit("It does not build:\n" + r.stderr[-1500:] + "".join(m["message"]["rendered"] or "" for l in r.stdout.splitlines() if l.startswith("{") and (m := json.loads(l)).get("reason") == "compiler-message" and m["message"]["level"] == "error")[:3000])
        for p in gone:
            PLACES.remove(p); path = f"{folder}/{p[1]}"; lines = open(path, encoding="utf-8").read().split("\n")
            lines[p[2] - 1] = lines[p[2] - 1][:len(lines[p[2] - 1]) - len(lines[p[2] - 1].lstrip())] + p[3]
            with open(path, "w", encoding="utf-8") as f: f.write("\n".join(lines))
    sys.exit("It still does not build.")

LATE = set()
def tried(n, *runs):
    """Whether one of these runs goes wrong with this mistake. One that takes forever does too, but a busy computer
    makes that as well: when nothing else went wrong, it is written down, and counted apart."""
    late = False
    for run in runs:
        try:
            if run(n) != 0: return True
        except subprocess.TimeoutExpired: late = True
    if late: LATE.add(n)
    return late

def by_own_tests(folder, part):
    program = cargo(folder, part, "test", "--no-run", *(["--all-features"] if part == "runtime" else []))[-1]
    def run(n, only, wait, **more):
        return subprocess.run([program, "-q", *only], cwd=f"{folder}/{part}", env={**os.environ, "MISTAKE": str(n), "RUST_TEST_THREADS": "4", **more}, capture_output=True, timeout=wait).returncode
    # Most are seen by the quick tests. Only what is left goes through the others.
    slow = ["steps::tests::waiting_is_no_work", "steps::tests::a_slow_page_is_no_work", "pattern::tests::ends_soon", "password::tests::hashes_of_other_kinds"]
    groups = [["cases", "guide"], ["--skip", "cases", "--skip", "guide"]] if part == "compiler" else [[a for t in slow for a in ("--skip", t)], ["--exact", *slow]]
    tests = []
    for i, only in enumerate(groups):
        reached, start = f"{folder}/reached{i}", time.time(); open(reached, "w").close()
        if run(0, only, 200, REACHED=reached): sys.exit("The tests fail without a mistake.")
        # Whatever takes far longer than that hangs. Several run at once, so it gets a lot more.
        took = time.time() - start; tests.append((only, {int(n) for n in open(reached)}, 5 + 6 * took))
        print(f"{' '.join(only)[:60]}: {took:.1f} s without a mistake, and gets to {len(tests[-1][1])} of {len(PLACES)} places", flush=True)
    return (lambda n: tried(n, *[lambda n, only=only, wait=wait: run(n, only, wait) for only, reached, wait in tests if n in reached])), (lambda n: not any(n in t[1] for t in tests))

def own_tests(part, how_many, seed):
    global PLACES
    folder = copy()
    files = sorted(f"{part}/src/{os.path.relpath(os.path.join(d, f), f'{folder}/{part}/src')}" for d, _, fs in os.walk(f"{folder}/{part}/src") for f in fs if f.endswith(".rs") and f not in ("alone.rs",))
    PLACES = plant(folder, files)
    main = f"{folder}/{part}/src/{'main' if part == 'compiler' else 'lib'}.rs"
    with open(main, "a") as f: f.write(PLANTED)
    # This takes out the places that do not build, so nothing can be chosen before it.
    seen_by, never = by_own_tests(folder, part)
    chosen = random.Random(seed).sample(PLACES, min(how_many, len(PLACES)))
    with ThreadPoolExecutor(5) as ex: seen = list(ex.map(lambda p: seen_by(p[0]), chosen))
    print(f"{sum(never(p[0]) for p in chosen)} of the {len(chosen)} are where these tests never get to")
    return chosen, seen

SERVER = ["auth", "db", "input", "json", "key", "reply", "server", "upload", "value", "markup", "live", "visit", "cage", "work", "parse", "time", "decimal", "settings", "limits", "address"]
APPS = {"notes": "examples/notes", "features": "tests/features", "tracker": "examples/tracker", "blog": "examples/blog"}
def build_servers():
    global PLACES
    folder = copy(); PLACES = plant(folder, [f"runtime/src/{f}.rs" for f in SERVER])
    # The compiler has a few of these files too.
    for main in ("runtime/src/lib.rs", "compiler/src/main.rs"):
        with open(f"{folder}/{main}", "a") as f: f.write(PLANTED)
    cargo(folder, "runtime", "check", "--all-features"); cargo(folder, "runtime", "check")
    env = {**os.environ, "CARGO_TARGET_DIR": f"{HOME}/build-server"}
    if (r := subprocess.run(["cargo", "build", "--locked", "--quiet"], cwd=f"{folder}/compiler", env=env, capture_output=True, text=True)).returncode: sys.exit(r.stderr[-3000:])
    light = {"CARGO_PROFILE_RELEASE_LTO": "off", "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_OPT_LEVEL": "1"}
    def build(a):
        r = subprocess.run([f"{HOME}/build-server/debug/oplang", "build", f"{folder}/{APPS[a]}", "-o", f"{HOME}/{a}.app"], env={**os.environ, **light, "CARGO_TARGET_DIR": f"{HOME}/build-app-{a}"}, capture_output=True, text=True)
        if r.returncode: sys.exit(r.stdout + r.stderr[-3000:])
    with ThreadPoolExecutor(4) as ex: list(ex.map(build, APPS))
def servers(how_many, seed):
    """The test programs with such a runtime. Each try has its own ports and databases, and starts from nothing."""
    global PLACES
    folder, saved = f"{HOME}/server", f"{HOME}/places.json"
    if os.environ.get("KEEP") and os.path.exists(saved): PLACES = json.load(open(saved))
    else:
        build_servers()
        with open(saved, "w") as f: json.dump(PLACES, f)
    pg = f"postgres://postgres:test@127.0.0.1:{os.environ['PGPORT']}"
    def run(n):
        # Below the ports that Linux gives to others, and away from those of the other tests.
        base = 20000 + free.pop() * 10; ports = [base + i for i in range(4)]; all = []
        try:
            for a, port in zip(APPS, ports):
                subprocess.run(["psql", "-qd", "postgres", "-c", f"drop database if exists t{port} with (force)", "-c", f"create database t{port} template template0 locale_provider icu icu_locale 'en-US'"], capture_output=True, check=True)
                env = {**os.environ, "DATABASE_URL": f"{pg}/t{port}", "PORT": str(port), "OP_THREADS": "2", "OP_STALL_SECONDS": "2", "OP_URL": "https://shop.example/", "OP_GUESTS": "https://guests.example", "APP_OWNER": "Rich@Example.com", "APP_LINK_KEY": "a-key-that-signs-links", "APP_JOB_KEY": "a-key-that-starts-jobs"}
                # The database is made without the mistake: this is about the server.
                subprocess.run([f"{HOME}/{a}.app", "migrate"], env={**env, "MISTAKE": "0"}, capture_output=True, check=True)
                # live.py looks at the process and at what it wrote.
                name = f"/tmp/t{port}"
                if not os.path.exists(name): os.symlink(f"{HOME}/{a}.app", name)
                all.append(subprocess.Popen([name, "serve"], env={**env, "MISTAKE": str(n), **({} if n else {"REACHED": f"{folder}/reached"})}, stdout=subprocess.DEVNULL, stderr=open(f"/tmp/t{port}.log", "w")))
                with open(f"{name}.pid", "w") as f: f.write(str(all[-1].pid))
            end = time.time() + 15
            while time.time() < end and any("Listening" not in open(f"/tmp/t{p}.log").read() for p in ports): time.sleep(.05)
            if any(p.poll() is not None for p in all): return 1
            r = subprocess.run([sys.executable, f"{HERE}/tests/live.py", *map(str, ports)], env={**os.environ, "APP_LINK_KEY": "a-key-that-signs-links", "APP_JOB_KEY": "a-key-that-starts-jobs", "PYTHONDONTWRITEBYTECODE": "1"}, capture_output=True, text=True, timeout=120)
            if n == 0 and r.returncode: print(r.stdout[-3000:], r.stderr[-2000:])
            return r.returncode
        finally:
            for p in all: p.kill(); p.wait()
            free.add((base - 20000) // 10)
    free = set(range(8))
    seen_by, _ = by_own_tests(folder, "runtime")
    chosen = random.Random(seed).sample(PLACES, min(how_many, len(PLACES)))
    with ThreadPoolExecutor(5) as ex: own = list(ex.map(lambda p: seen_by(p[0]), chosen))
    print(f"The runtime's own tests notice {sum(own)} of the {len(chosen)}", flush=True)
    start = time.time()
    if tried(0, run): sys.exit("The live tests do not end in time without a mistake." if 0 in LATE else "The live tests fail without a mistake.")
    reached = {int(n) for n in open(f"{folder}/reached")}
    print(f"live.py: {time.time() - start:.1f} s without a mistake, and gets to {len(reached)} of {len(PLACES)} places", flush=True)
    with ThreadPoolExecutor(5) as ex: seen = list(ex.map(lambda p, own: own or p[0] in reached and tried(p[0], run), chosen, own))
    print(f"{sum(p[0] not in reached and not o for p, o in zip(chosen, own))} of the others are where live.py never gets to")
    return chosen, seen

if __name__ == "__main__":
    part, how_many, seed = [*sys.argv[1:], *["compiler", "100", "1"][len(sys.argv) - 1:]]; how_many = int(how_many)
    chosen, seen = servers(how_many, seed) if part == "server" else own_tests(part, how_many, seed)
    left, late = [p for p, s in zip(chosen, seen) if not s], [p for p, s in zip(chosen, seen) if s and p[0] in LATE]
    for n, file, line, text, what in sorted(left, key=lambda p: (p[1], p[2])): print(f"{file}:{line}: {what}\n    {text}")
    for n, file, line, text, what in sorted(late, key=lambda p: (p[1], p[2])): print(f"{file}:{line}: {what}: no test failed, but they did not end in time\n    {text}")
    print(f"{len(chosen)} mistakes in the {part}, of {len(PLACES)} places (seed {seed}): the tests notice {sum(seen)}, {len(late)} of these only by not ending in time, and {len(left)} go unnoticed")
