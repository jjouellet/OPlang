"""Random tables with random lines about who may do what, with random people and rows. What
a query `for user` finds, adds, changes or deletes in Postgres has to be exactly what GUIDE.md
says. That is worked out here a second time, by looking at one row after the other, without SQL.

  ./test                           8 seconds of this, always with the same tables
  ./test random [seconds] [seed]   new ones each time, next to the random programs"""
import json, os, random, re, sys, time
from multiprocessing import Pool
from random_programs import ENV, HOME, TEXT, WORKERS, database, make, read, run, tables as tables_in

USERS, VERBS = [1, 2, 3, 4], ["read", "change", "add", "delete"]

class Table:
    """`cols` has for each column its kind, `User`, a table, `Bool` or `Int`, and whether it can be `none`."""
    def __init__(t, name): t.name, t.cols, t.owner, t.ruled, t.rules, t.unique = name, {}, None, False, [], None
    def guarded(t): return bool(t.owner or t.ruled)
    def links(t): return [(c, k) for c, (k, _) in t.cols.items() if k not in ("Bool", "Int")]
    def person(t, c): return t.cols[c][0] == "User"
    def text(t, every):
        fields = " ".join(f"{c}: {f'Id<{k}>' if k in every or k == 'User' else k}{'?' * empty}" for c, (k, empty) in t.cols.items())
        lines = "\n  ".join(r.text for r in t.rules) + (f"\n  unique .{t.unique[0]}, .{t.unique[1]}" if t.unique else "")
        return f"table {t.name}{f' owned by {t.owner}' if t.owner else ''}{'' if t.guarded() else ' owned by nobody' * any(k == 'User' for _, k in t.links())} {{ {fields}\n  {lines} }}"

class Rule:
    """`by` is `everyone`, `signed_in`, a column, or a list: its table, the person, the link and the way to that."""
    def __init__(l, verbs, cols, by, where):
        l.verbs, l.cols, l.by, l.where = verbs, cols, by, where
        to = by if by in ("everyone", "signed_in") else f".{by}" if isinstance(by, str) else f"{by[0]}.{by[1]}"
        l.text = ", ".join(f"change {', '.join('.' + c for c in cols)}" if v == "change" else v for v in verbs) + f" by {to}" + (f" where {where[0]}" if where else "")

def ways(every, t, l, person):
    """How a list belongs to the rows of a table: the shortest ways to something that both point to."""
    links = [(c, k) for c, k in every[l].links() if c != person]
    if t == l and every[l].owner in dict(links): return [(every[l].owner, ((l, every[l].owner),))]
    found, level, seen = [(c, ()) for c, k in links if k == t], [(t, ())], {t}
    while level and not found:
        steps = [(k, way + ((at, c),)) for at, way in level for c, k in every[at].links()]
        found = [(c, way) for k, way in steps for c, to in links if to == k]
        level = []
        for k, way in steps:
            if k != "User" and k not in seen: seen.add(k); level.append((k, way))
    return found

def condition(r, cols):
    """A condition in OPlang, the same in Python, the columns in it, and those in each part that is enough for it."""
    c = r.choice([c for c in cols if c != "id"])
    kind, empty = cols[c]
    n = r.randint(0, 3)
    if empty: one = r.choice([(f".{c} == none", lambda x: x[c] is None), (f".{c} != none", lambda x: x[c] is not None)])
    elif kind == "Bool": one = r.choice([(f".{c}", lambda x: x[c]), (f"not .{c}", lambda x: not x[c]), (f".{c} == false", lambda x: not x[c])])
    elif kind == "Int": one = r.choice([(f".{c} > {n}", lambda x: x[c] > n), (f"{n} != .{c}", lambda x: x[c] != n), (f".{c} in [1, {n}]", lambda x: x[c] in (1, n))])
    else: return condition(r, cols)
    if r.random() < .7: return one[0], one[1], {c}, [{c}]
    a, b, op = one, condition(r, cols), r.choice(["and", "or"])
    if op == "and": return f"{a[0]} and ({b[0]})", lambda x: a[1](x) and b[1](x), {c} | b[2], [{c} | b[2]]
    return f"{a[0]} or ({b[0]})", lambda x: a[1](x) or b[1](x), {c} | b[2], [{c}] + b[3]

def schema(r):
    """Some tables, each with links to those before it, and lists of people for them."""
    every = {}
    for name in "ABCDE"[:r.randint(1, 4)] + "LM"[:r.randint(0, 2)]:
        t, list, before = Table(name), name in "LM", [b for b in every if b not in "LM"]
        if list or r.random() < .8: t.cols["who"] = "User", False
        if r.random() < .4: t.cols["other"] = "User", r.random() < .6
        for b in r.sample(before, min(len(before), 1 if list else r.randint(0, 2))): t.cols["to_" + b.lower()] = b, not list and r.random() < .3
        if not list and r.random() < .15: t.cols["up"] = name, True
        t.cols |= {"flag": ("Bool", False), "num": ("Int", False)}
        owners = [c for c, k in t.links() if not t.cols[c][1] and (k == "User" and not list or k in every and every[k].guarded())]
        t.owner = r.choice(owners) if owners and r.random() < (.9 if list else .75) else None
        t.ruled = r.random() < .85 or not t.owner and any(k == "User" for _, k in t.links())
        if list and "who" in t.cols and r.random() < .5: t.unique = "who", next((c for c, k in t.links() if k != "User"), "num")
        every[name] = t
    for t in every.values():
        settable = [c for c in t.cols if c != t.owner]
        lists = [(l.name, p, *w[0]) for l in every.values() for p, k in l.links() if k == "User" and len(w := ways(every, t.name, l.name, p)) == 1 and l.owner == w[0][0]]
        by = ["everyone", "signed_in"] + [c for c, k in t.links() if k == "User" or k != t.name and every[k].guarded()] * 3 + lists * 4
        for _ in range(r.randint(1, 4) if t.ruled else 0):
            to, verbs = r.choice(by), sorted(r.sample(VERBS, r.choice([1, 1, 2, 3])), key=lambda _: r.random())
            # Nobody is in a list for a row that is not there yet.
            if isinstance(to, tuple) and not to[3]: verbs = [v for v in verbs if v != "add"] or ["read"]
            of = every[to[0]].cols if isinstance(to, tuple) else t.cols
            t.rules.append(Rule(verbs, r.sample(settable, r.randint(1, len(settable))) if "change" in verbs else [], to, condition(r, of) if r.random() < .4 else None))
    return schema(r) if any(climbs(every, l) for t in every.values() for l in t.rules if isinstance(l.by, tuple)) else every

def climbs(every, line):
    """Whether people in the list of a line could let themselves do more there, by a line that does not say how far that goes."""
    (name, person, *_), there = line.by, every[line.by[0]]
    used, parts = (set(line.where[2]), line.where[3]) if line.where else (set(), [])
    # Lines for people who can be anyone. Of those who are in there already, a condition says which ones decide.
    loose = [(l, l.where[2] if l.where else set()) for l in there.rules
             if (l.by in ("everyone", "signed_in") or there.person(l.by) if isinstance(l.by, str) else l.by[:2] == (name, person) and not l.where)]
    # What has to be true before they can change that decides as well.
    for _ in there.cols: used |= {c for l, named in loose if set(l.cols) & used for c in named}
    # By these lines people can put themselves in there, and what each one keeps from them.
    joins = [named for l, named in loose if "add" in l.verbs and isinstance(l.by, str)]
    for l, named in loose:
        if set(l.cols) & (used | ({person} if l.by != person else set())) - named: return True
        # They may say yes when others have asked them, and not when they asked themselves.
        if any(not kept & (named - {c}) for c in set(l.cols) & used for kept in joins): return True
        if "add" in l.verbs and any(not part & named for part in parts): return True
    return False

class World:
    """People and rows, and who may do what with them by the words of the guide."""
    def __init__(w, r, every):
        w.every, w.rows = every, {}
        for t in every.values():
            w.rows[t.name] = {}
            for id in range(1, r.randint(4, 9)): w.rows[t.name][id] = {"id": id, **{c: w.value(r, t, c) for c in t.cols}}
            if t.unique: w.rows[t.name] = {x["id"]: x for x in {(x[t.unique[0]], x[t.unique[1]]): x for x in w.rows[t.name].values()}.values()}
    def value(w, r, t, c):
        kind, empty = t.cols[c]
        if empty and r.random() < .3: return None
        return r.choice(USERS) if kind == "User" else r.random() < .5 if kind == "Bool" else r.randint(0, 3) if kind == "Int" else r.choice(list(w.rows[kind]) or [None])
    def person(w, t, c): return t.cols[c][0] == "User"
    def owns(w, u, t, x):
        if not t.owner: return False
        if w.person(t, t.owner): return u is not None and x[t.owner] == u
        to = w.every[t.cols[t.owner][0]]
        return w.owns(u, to, w.rows[to.name][x[t.owner]])
    def counts(w, u, t, l, x, reading):
        """Whether this person is one of those that a line is about, with this row."""
        if isinstance(l.by, tuple):
            table, person, link, way = l.by
            at, v = x, x["id"]
            for of, c in way:
                v = at[c]
                if v is None: return False
                kind = w.every[of].cols[c][0]
                at = {} if kind == "User" else w.rows[kind][v]
            return u is not None and any(y[person] == u and y[link] == v and (not l.where or l.where[1](y)) for y in w.rows[table].values())
        if l.where and not l.where[1](x): return False
        if l.by == "everyone": return True
        if u is None or l.by == "signed_in": return u is not None or l.by not in ("signed_in",) and not w.person(t, l.by) and w.through(u, t, l, x, reading)
        return x[l.by] == u if w.person(t, l.by) else w.through(u, t, l, x, reading)
    def through(w, u, t, l, x, reading):
        """By a column that points to something: whoever may read that, or change something in it."""
        if x[l.by] is None: return False
        to = w.every[t.cols[l.by][0]]
        row = w.rows[to.name][x[l.by]]
        return w.reads(u, to, row) if reading and "read" in l.verbs else w.owns(u, to, row) or any(w.counts(u, to, k, row, False) for k in to.rules if "change" in k.verbs)
    def reads(w, u, t, x): return w.owns(u, t, x) or any(w.counts(u, t, l, x, True) for l in t.rules if set(l.verbs) & {"read", "change", "delete"})
    def deletes(w, u, t, x): return w.owns(u, t, x) or any(w.counts(u, t, l, x, False) for l in t.rules if "delete" in l.verbs)
    def by_column(w, l): return l.by[3][0][1] if isinstance(l.by, tuple) and l.by[3] else l.by if isinstance(l.by, str) else None
    def hangs_on(w, t):
        """The columns with the thing that a row belongs to, or that a line goes by. A person is no thing."""
        return {c for c in [t.owner, *map(w.by_column, t.rules)] if c in t.cols and not w.person(t, c)}
    def may_use(w, u, t, x, cols):
        """Whoever puts a row somewhere has to be able to read what it hangs on there."""
        for c in cols:
            if x[c] is None: continue
            kind = t.cols[c][0]
            if w.every[kind].guarded(): ok = w.reads(u, w.every[kind], w.rows[kind][x[c]])
            # Nobody has it, so it is for who is in a list for it.
            else: ok = any(w.counts(u, t, Rule(l.verbs, l.cols, l.by, None), x, True) for l in t.rules if isinstance(l.by, tuple) and w.by_column(l) == c)
            if not ok: return False
        return True
    def starts(w, t):
        """What belongs to nothing and has no person in it, like a team, can be added by every route."""
        return not t.owner and not w.hangs_on(t) and not any("add" in l.verbs for l in t.rules) and not any(k == "User" for _, k in t.links())
    def adds(w, u, t, x):
        hangs = w.hangs_on(t)
        if w.starts(t) or w.owns(u, t, x) and w.may_use(u, t, x, hangs - {t.owner}): return True
        return any(w.counts(u, t, l, x, False) and w.may_use(u, t, x, hangs - {w.by_column(l)}) for l in t.rules if "add" in l.verbs)
    def changes(w, u, t, x, new):
        y = {**x, **new}
        moved = w.hangs_on(t) & set(new)
        # To move a row, a line has to let them do that where it is, and where it goes.
        ok = lambda l: w.counts(u, t, l, x, False) and (w.by_column(l) not in moved or w.counts(u, t, l, y, False)) and w.may_use(u, t, y, moved - {w.by_column(l)})
        own = w.owns(u, t, x) and (t.owner not in new or w.owns(u, t, y)) and w.may_use(u, t, y, moved - {t.owner})
        return own or all(any(ok(l) for l in t.rules if "change" in l.verbs and c in l.cols) for c in new)

class Ask:
    """One query in a route of its own. `find` gives the rows that it has to find, or `None` where the
    compiler takes it without `for`, and it may only find what they may see or change."""
    def __init__(a, n, who, t, text, op, fields, test, set=None, to="read", plain=False):
        a.n, a.who, a.t, a.op, a.fields, a.test, a.set, a.to, a.plain = n, who, t, op, fields, test, set, to, plain
        access = {"user": "signed_in(user)", "visitor": "public(visitor)", "everyone": "public"}[who]
        form = f" form {{ {', '.join(f'{f}: {k}' for f, k in fields.items())} }}" if fields else ""
        value = f"let x = db.{op}({text})" if op != "insert" or not t.unique else f"if let x = db.{op}({text}) {{ return json(x.id) }}"
        a.text = f'route POST "/q{n}" access {access}{form} uses db.read, db.write {{ {value} let mark = db.count(Zero) return json("q{n} {{mark}}") }}'
        if op == "all": a.text = a.text.replace("db.read, db.write", "db.read").replace("let mark", "if x.len() == -1 { return json(1) } let mark")
        elif op != "insert": a.text = a.text.replace("let mark", "if x == -1 { return json(1) } let mark")
        elif not t.unique: a.text = a.text.replace("let mark", "if x.num == -1 { return json(1) } let mark")

def questions(r, every):
    out = []
    kind = lambda t, c: (f"Id<{t.cols[c][0]}>" if t.cols[c][0] in every or t.cols[c][0] == "User" else t.cols[c][0] if t.cols[c][0] == "Bool" else "Int min 0 max 9") + "?" * t.cols[c][1]
    def ask(*a, **k): out.append(Ask(len(out), *a, **k))
    for t in every.values():
        people = [c for c, k in t.links() if k == "User"]
        if t.guarded():
            for who in ("user", "visitor", "everyone"):
                filters = [("", {}, lambda x, u, f: True), (" where .flag", {}, lambda x, u, f: x["flag"]), (" where .id == form.id", {"id": f"Id<{t.name}>"}, lambda x, u, f: x["id"] == f["id"])]
                for c, k in t.links():
                    filters.append((f" where .{c} == form.c", {"c": f"Id<{k}>"}, lambda x, u, f, c=c: x[c] == f["c"]))
                    if k == "User" and who == "user": filters.append((f" where user.id == .{c}", {}, lambda x, u, f, c=c: x[c] == u))
                for text, fields, test in r.sample(filters, min(4, len(filters))):
                    to = r.choice(["read", "read", "change", "delete"])
                    ask(who, t, f"{t.name} for {who}{f' to {to}' if to != 'read' else ''}{text} order .id limit 10_000", "all", fields, test, to=to)
                text, fields, test = r.choice(filters[1:])
                ask(who, t, f"{t.name} for {who}{text}", "delete", fields, test, to="delete")
                for _ in range(2):
                    text, fields, test = r.choice(filters[1:])
                    # Mostly columns of one line, because with others the compiler says no.
                    some = r.choice([l.cols for l in t.rules if l.cols] or [list(t.cols)]) if r.random() < .7 else list(t.cols)
                    # A combination that is there already is answered with 409, which tests/live.py tries.
                    some = [c for c in some if c not in (t.unique or ())] or ["num" if t.unique != ("who", "num") else "flag"]
                    cols = r.sample(some, r.randint(1, len(some)))
                    own = [c for c in cols if c in people and who == "user" and r.random() < .5]
                    new = {f"n_{c}": kind(t, c) for c in cols if c not in own}
                    ask(who, t, f"{t.name} for {who}{text} set {', '.join(f'.{c} = ' + ('user.id' if c in own else f'form.n_{c}') for c in cols)}", "update", fields | new, test, set=[(c, c in own) for c in cols], to="change")
                own = [c for c in people if who == "user" and r.random() < .6]
                cols = [c for c in t.cols if not t.cols[c][1] or r.random() < .7]
                ask(who, t, f"{t.name} for {who} {{ {', '.join(f'{c}: ' + ('user.id' if c in own else f'form.n_{c}') for c in cols)} }}", "insert", {f"n_{c}": kind(t, c) for c in cols if c not in own}, None, set=[(c, c in own) for c in cols], to="add")
        # What the compiler takes without `for` has to be theirs in every case.
        if t.guarded():
            for c in people:
                mine = lambda x, u, f, c=c: x[c] == u
                some = [k for k in r.choice([l.cols for l in t.rules if l.cols] or [list(t.cols)]) if k not in (t.unique or ())] or ["flag"]
                new = {f"n_{k}": kind(t, k) for k in some}
                ask("user", t, f"{t.name} where .{c} == user.id order .id limit 10_000", "all", {}, mine, plain=True)
                ask("user", t, f"{t.name} where .{c} == user.id", "delete", {}, mine, to="delete", plain=True)
                ask("user", t, f"{t.name} where .{c} == user.id set {', '.join(f'.{k} = form.n_{k}' for k in some)}", "update", new, mine, set=[(k, False) for k in some], to="change", plain=True)
                ask("user", t, f"{t.name} {{ {', '.join(f'{k}: ' + ('user.id' if k == c else f'form.n_{k}') for k in t.cols)} }}", "insert", {f"n_{k}": kind(t, k) for k in t.cols if k != c}, None, set=[(k, k == c) for k in t.cols], to="add", plain=True)
            # These ask nobody, and nearly all of them have to be refused.
            loose = [(" where .flag", {}, lambda x, u, f: x["flag"]), (" where .id == form.id", {"id": f"Id<{t.name}>"}, lambda x, u, f: x["id"] == f["id"])]
            loose += [(f" where .{c} == user.id or .flag", {}, lambda x, u, f, c=c: x[c] == u or x["flag"]) for c in people]
            loose += [(f" where any(.{c} == p for p in [user.id, form.p])", {"p": "Id<User>"}, lambda x, u, f, c=c: x[c] in (u, f["p"])) for c in people]
            (a, b, c), new = (r.choice(loose) for _ in range(3)), {f"n_{k}": kind(t, k) for k in t.cols}
            ask("user", t, f"{t.name}{a[0]} order .id limit 10_000", "all", *a[1:], plain=True)
            ask("user", t, f"{t.name}{b[0]}", "delete", *b[1:], to="delete", plain=True)
            ask("user", t, f"{t.name}{c[0]} set .num = form.n_num", "update", c[1] | {"n_num": new["n_num"]}, c[2], set=[("num", False)], to="change", plain=True)
            ask("user", t, f"{t.name} {{ {', '.join(f'{k}: form.n_{k}' for k in t.cols)} }}", "insert", new, None, set=[(k, False) for k in t.cols], to="add", plain=True)
    return out

def expected(w, a, u, form):
    """The ids of the rows that a query has to find, or how many it adds."""
    t = a.t
    new = {c: u if mine else form[f"n_{c}"] for c, mine in a.set or []}
    if a.op == "insert":
        x = {"id": 0, **{c: None for c in t.cols}, **new}
        return [0] if w.adds(u, t, x) else []
    may = {"read": w.reads, "delete": w.deletes, "change": lambda u, t, x: w.changes(u, t, x, new) if a.op == "update" else w.owns(u, t, x) or any(w.counts(u, t, l, x, False) for l in t.rules if "change" in l.verbs)}[a.to]
    return [x["id"] for x in w.rows[t.name].values() if a.test(x, u, form) and may(u, t, x)]

HEAD = "table User { email: Email unique password: Password }\ntable Zero { zero: Int }\n"

def compare(dir, r):
    """Makes tables, rows and queries, and gives how many answers were compared and what was wrong."""
    every = schema(r)
    w, asks = World(r, every), questions(r, every)
    tables = HEAD + "\n".join(t.text(every) for t in every.values()) + "\n"
    os.makedirs(dir, exist_ok=True)
    def check(asks):
        with open(dir + "/main.opl", "w") as f: f.write(tables + "\n".join(a.text for a in asks))
        r = run(["oplang", "check", "--json", dir], timeout=60)
        if r.returncode not in (0, 1): raise RuntimeError(f"The compiler crashed: {r.stderr[:900]}\n{tables}")
        return json.loads(r.stdout)["problems"]
    first, tried, wrong = len(tables.split("\n")), 0, []
    def tries(a):
        """Everyone who could ask this, each with some values."""
        for u in USERS if a.who == "user" else [None] if a.who == "everyone" else [None, *USERS]:
            for _ in range(1 if not a.fields else 6 if a.op == "insert" else 4):
                form = {}
                for f, k in a.fields.items():
                    kind = k.replace("Id<", "").replace(">", "").split(" ")[0]
                    form[f] = None if k.endswith("?") and r.random() < .3 else r.random() < .5 if kind == "Bool" else r.randint(0, 3) if kind == "Int" else r.choice(USERS if kind.strip("?") == "User" else [*w.rows[kind.strip("?")]] + [99] * (f[0] != "n"))
                if any(v is None and not a.fields[f].endswith("?") for f, v in form.items()): continue
                yield u, form
    # What the compiler refuses may not work for anyone, or only for whom it says.
    refused = {}
    for p in check(asks):
        n = p["start"]["line"] - first
        if p["code"] == "OP406": continue
        if n < 0 or p["code"] != "OP301": return tried, [f"Refused, {p['code']}: {p['message']} {p.get('help', '')}\n{tables}\n{asks[n].text if n >= 0 else ''}"]
        refused.setdefault(asks[n].n, p["message"])
    for a in asks:
        why = refused.get(a.n)
        if not why or a.plain: continue
        for u, form in tries(a):
            tried += 1
            new = {c: u if mine else form[f"n_{c}"] for c, mine in a.set or []}
            for id in expected(w, a, u, form):
                x = new if a.op == "insert" else w.rows[a.t.name][id]
                if "only works for the owner" in why and w.owns(u, a.t, x): continue
                if ("belong to someone else" in why or "nobody can give theirs" in why) and new[a.t.owner] == u: continue
                wrong.append(f"Refused, but it works for {u} with {form}: {why}\n{a.text}\n{tables}")
    asks = [a for a in asks if a.n not in refused]
    # It may ask for indexes, and knows itself which ones.
    if any(p["code"] == "OP406" for p in check(asks)): run(["oplang", "check", "--fix", dir], timeout=60)
    left = json.loads(run(["oplang", "check", "--json", dir], timeout=60).stdout)["problems"]
    if left: return tried, wrong + [f"Refused only without the others: {left[0]['message']}\n{tables}"]
    # What it tells a person about adding rows has to be true as well.
    said = run(["oplang", "explain", dir], timeout=60).stdout.split("WHO ELSE MAY DO WHAT")[-1]
    for t in every.values():
        if t.owner or not t.ruled or any("add" in l.verbs for l in t.rules): continue
        lines = re.search(rf"\n  {t.name}\n((?:    .*\n)*)", said)[1]
        if ("every route may add one" in lines, "nobody may add one" in lines) != (w.starts(t), not w.starts(t)): wrong.append(f"This is not true about adding a row to {t.name}:\n{lines}\n{tables}")
    if bad := make(dir): return tried, wrong + [bad]
    with open(dir + "/.oplang/src/main.rs", encoding="utf-8") as f: code = f.read()
    made = tables_in(code)
    if isinstance(made, str): return tried, wrong + [made]
    out = ["BEGIN;", f"CREATE SCHEMA rights{os.getpid()}; SET LOCAL search_path = rights{os.getpid()};", *made[0], *[l for l in made[1] if "FOREIGN KEY" not in l]]
    literal = lambda v: "NULL" if v is None else f"ARRAY{v}" if isinstance(v, list) else str(v).lower()
    for t in every.values():
        for x in w.rows[t.name].values():
            out.append(f'INSERT INTO "{t.name.lower()}" ({", ".join(f"{c}" if c == "id" else chr(34) + c + chr(34) for c in x)}) OVERRIDING SYSTEM VALUE VALUES ({", ".join(map(literal, x.values()))});')
        out.append(f"SELECT setval(pg_get_serial_sequence('{t.name.lower()}', 'id'), 1000) \\g /dev/null")
    queries = [read(q) for q in re.findall(rf"Query = Query {{ id: \d+, sql: {TEXT} }};", code)]
    jobs = []
    for a in asks:
        # The query is the last one before the mark of its route.
        before = code[:code.index(f'"q{a.n} ')]
        line = next(l for l in reversed(before.split("\n")) if re.search(r"&Q\d+", l) and "FROM \\\"zero\\\"" not in l and " v_mark" not in l)
        params = dict(re.findall(r"let p(\d+) = rt::bind::<[^(]*>\(cx, (.*?)\);(?= )", line))
        calls = re.findall(r"cx\.\w+(?:::<\w+>)?\(&Q(\d+), &\[([^\]]*)\]\)", line)
        for k, (q, args) in enumerate(calls):
            sql = queries[int(q)]
            if not sql.startswith("SELECT"): sql = f"WITH x AS ({sql if ' RETURNING ' in sql else sql + ' RETURNING id'}) SELECT id FROM x"
            out.append(f"PREPARE a{a.n}_{k} AS {sql};")
        for u, form in tries(a):
            def value(p):
                p = params[p]
                if "v_user" in p or "v_visitor" in p: return u
                if m := re.search(r"v_form\.c_(\w+)", p): return form[m[1]]
                if m := re.search(r"&\[((?:\d+i64(?:, )?)+)\]", p): return [int(n) for n in re.findall(r"(\d+)i64", m[1])]
                if not (m := re.fullmatch(r"(\d+)i64|(true|false)", p)): raise RuntimeError(f"This test cannot read the value {p} in\n{line}")
                return int(m[1]) if m[1] else m[2] == "true"
            for k, (_, args) in enumerate(calls):
                given = ", ".join(literal(value(p)) for p in re.findall(r"&p(\d+)", args))
                out += [f"\\echo #{len(jobs)}", "SAVEPOINT s;", f"EXECUTE a{a.n}_{k}{f'({given})' if given else ''};", "ROLLBACK TO s;"]
                jobs.append((a, u, form, k))
    out.append("ROLLBACK;")
    with open(dir + "/rights.sql", "w") as f: f.write("\n".join(out))
    r2 = run(["psql", "-XqAt", "-v", "ON_ERROR_STOP=1", "-d", "rights", "-f", dir + "/rights.sql"], env=ENV)
    if r2.returncode:
        at = re.search(r"rights\.sql:(\d+):", r2.stderr)
        return tried, wrong + [f"Wrong SQL: {r2.stderr[:700]}\n{out[int(at[1]) - 1][:1500] if at else ''}\n{tables}"]
    answers = [[int(l.split("|")[0]) for l in part.split("\n")[1:] if l] for part in r2.stdout.split("#")[1:]]
    if len(answers) != len(jobs): return tried, wrong + [f"{len(jobs)} questions got {len(answers)} answers."]
    for (a, u, form, k), got in zip(jobs, answers):
        want = expected(w, a, u, form)
        tried += 1
        # With something unique, a second query tells "may not" from "is there already".
        if k: ok, got = got == [len(want)], f"{got} for the question whether they may"
        elif a.op == "insert":
            there = a.t.unique and any(all(y[c] == (u if mine else form[f"n_{c}"]) for c, mine in a.set if c in a.t.unique) and len([c for c, _ in a.set if c in a.t.unique]) == 2 for y in w.rows[a.t.name].values())
            ok = len(got) == len(want) if not there else not got
            if a.plain: ok = not got or bool(want)
        else: ok = sorted(got) == sorted(want) if not a.plain else set(got) <= set(want)
        if not ok:
            rows = "\n".join(f"  {t}: {list(x.values())}" for t, xs in w.rows.items() for x in xs.values())
            sql = queries[int(re.findall(r"&Q(\d+)", next(l for l in reversed(code[:code.index(f'"q{a.n} ')].split(chr(10))) if re.search(r"&Q\d+", l) and " v_mark" not in l))[k])]
            wrong.append(f"{u} with {form} should get {want}, and got {got}:\n{a.text}\n{tables}{sql}\n{rows}")
    return tried, wrong

def work(job):
    first, seed, end = job
    count, tried, found = 0, 0, []
    for n in range(first, sys.maxsize, WORKERS):
        if time.time() > end or len(found) > 2: return count, tried, found
        more, wrong = compare(f"{HOME}/rights{os.getpid()}", random.Random(f"{seed}-{n}"))
        count, tried, found = count + 1, tried + more, found + [f"{seed}-{n}: {x}" for x in wrong[:1]]

if __name__ == "__main__":
    seconds, seed = float((sys.argv + ["8"])[1]), (sys.argv + ["", "1"])[2]
    database("rights")
    if "-" in seed: sys.exit("\n\n".join(compare(HOME + "/one", random.Random(seed))[1]) or 0)
    with Pool(WORKERS) as pool: every = pool.map(work, [(n, seed, time.time() + seconds) for n in range(WORKERS)])
    count, tried, found = sum(a[0] for a in every), sum(a[1] for a in every), [f for a in every for f in a[2]]
    for f in found[:3]: print("FAIL", f, "\n")
    print(f"{tried} answers about who may do what, in {count} random programs (seed {seed}): " + (f"{len(found)} programs with a wrong one" if found else "all fine"))
    sys.exit(bool(found))
