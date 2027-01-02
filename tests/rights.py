"""Random tables with random lines about who may do what, with random people and rows. What
a query `for user` finds, adds, changes or deletes has to be exactly what GUIDE.md says, also
what it finds in the rows that others lead to. That is worked out here a second time, by looking
at one row after the other, without SQL. Half of the programs have all of this in Postgres, in
every second one of those as tables that another program takes care of, and the others have
everything but the accounts in MariaDB or MySQL.

  ./test                           8 seconds of this, always with the same tables
  ./test random [seconds] [seed]   new ones each time, next to the random programs"""
import json, os, random, re, sys, time
from collections import Counter
from copy import copy
from multiprocessing import Pool
from random_programs import ENV, HOME, TEXT, WORKERS, abroad, client, database, make, read, ready, run, tables as tables_in, written

USERS, VERBS = [1, 2, 3, 4], ["read", "change", "add", "delete"]
PLAIN = ("Bool", "Int", "Code", "Word", "Date", "Time")
WORDS, DAY, MOMENT = ["x", "y", "z"], "2026-01-02", "2026-01-02 03:04:05"

class Table:
    """`cols` has for each column its kind, `User`, a table, `Bool`, `Int`, `Word` for a short text, `Date`,
    `Time`, or `Code` for one that nobody can guess, and whether it can be `none`. `which` is the kind of
    database that it is in, if another program takes care of it: `postgres` is ours, with the accounts."""
    def __init__(t, name, which=None): t.name, t.which, t.cols, t.owner, t.ruled, t.rules, t.unique = name, which, {}, None, False, [], None
    def guarded(t): return bool(t.owner or t.ruled or t.name == "User")
    def away(t): return t.which not in (None, "postgres")
    def sets(t):
        """The columns that a form can fill. It has no field for a moment."""
        return [c for c, (k, _) in t.cols.items() if k != "Time"]
    def links(t): return [(c, k) for c, (k, _) in t.cols.items() if k not in PLAIN]
    def roads(t):
        """The links that a query can follow. The accounts are in our database, and no query looks in two."""
        return [(c, k) for c, k in t.links() if not t.away() or k != "User"]
    def codes(t): return [c for c, (k, _) in t.cols.items() if k == "Code"]
    def person(t, c): return c in t.cols and t.cols[c][0] == "User"
    def thing(t, c): return c in t.cols and t.cols[c][0] not in ("User", *PLAIN)
    def parted(t):
        """Whether nobody reads more than what the lines say."""
        return t.name == "User" or any(l.reads for l in t.rules)
    def lets_read(t, l): return "read" in l.verbs or not t.parted() and bool({"change", "delete"} & set(l.verbs))
    def text(t, every):
        lines = "\n  ".join(r.text for r in t.rules) + (f"\n  unique .{t.unique[0]}, .{t.unique[1]}" if t.unique else "")
        if t.name == "User": return f"table User {{ email: Email unique password: Password flag: Bool = false num: Int = 0 extra: Int?\n  {lines} }}"
        there = " in there" * t.away()
        fields = " ".join(f"{c}: {f'Id<{k}>' if k in every else {'Code': 'Text max 60 unique', 'Word': 'Text max 9'}.get(k, k)}{'?' * empty}" for c, (k, empty) in t.cols.items())
        return f"table {t.name}{f' existing {chr(34)}{t.name.lower()}{chr(34)}{there}' if t.which else ''}{f' owned by {t.owner}' if t.owner else ''}{'' if t.guarded() else ' owned by nobody' * any(k == 'User' or k != t.name and k in every and every[k].guarded() for _, k in t.links())} {{ {'id: Int ' * bool(t.which)}{fields}\n  {lines} }}"

class Rule:
    """`by` is `everyone`, `signed_in`, `User` for accounts of some kind, a column, or a list: its table,
    the person, the link and the way to that. `reads` are the columns that they read, if not all. `takes`
    is what they have to be allowed to do in the row that a column points to: a verb and columns."""
    def __init__(l, verbs, cols, by, where, reads=(), takes=None):
        l.verbs, l.cols, l.by, l.where, l.reads, l.takes = verbs, cols, by, where, reads, takes
        to = by if by in ("everyone", "signed_in", "User") else f".{by}" if isinstance(by, str) else f"{by[0]}.{by[1]}"
        if takes: to += f" to {takes[0]} {', '.join('.' + c for c in takes[1])}".rstrip()
        named = {"change": cols, "read": reads}
        l.text = ", ".join(" ".join([v, ", ".join("." + c for c in named.get(v, ()))]).strip() for v in verbs) + f" by {to}" + (f" where {where[0]}" if where else "")
    def covers(l, c): return not l.reads or c in l.reads or l.by == c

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
    if empty:
        some = [(f".{c} == none", lambda x: x[c] is None), (f".{c} != none", lambda x: x[c] is not None)]
        # What is true of nothing at all has to say so.
        if kind == "Int": some += [(f".{c} == {n}", lambda x: x[c] == n), (f"(.{c} == none or .{c} != {n})", lambda x: x[c] != n), (f"(.{c} != none and .{c} != {n})", lambda x: x[c] not in (None, n))]
        # Of an account, the program only compares what is there for sure.
        if kind == "Int" and cols is not ACCOUNT: some += [(f".{c} > {n}", lambda x: x[c] is not None and x[c] > n), (f"(.{c} != none and not (.{c} in [1, {n}]))", lambda x: x[c] not in (None, 1, n)), (f"(.{c} == none or not (.{c} < {n}))", lambda x: x[c] is None or x[c] >= n)]
        one = r.choice(some)
    elif kind == "Bool": one = r.choice([(f".{c}", lambda x: x[c]), (f"not .{c}", lambda x: not x[c]), (f".{c} == false", lambda x: not x[c])])
    elif kind == "Int": one = r.choice([(f".{c} > {n}", lambda x: x[c] > n), (f"{n} != .{c}", lambda x: x[c] != n), (f".{c} in [1, {n}]", lambda x: x[c] in (1, n))])
    # Always with the same text. The compiler does not work out that `== "y"` means `!= "x"`, and asks to say so.
    elif kind == "Word": one = r.choice([(f'.{c} != "x"', lambda x: x[c] != "x"), (f'not (.{c} != "x")', lambda x: x[c] == "x")])
    else: return condition(r, cols)
    if r.random() < .7: return one[0], one[1], {c}, [{c}]
    a, b, op = one, condition(r, cols), r.choice(["and", "or"])
    if op == "and": return f"{a[0]} and ({b[0]})", lambda x: a[1](x) and b[1](x), {c} | b[2], [{c} | b[2]]
    return f"{a[0]} or ({b[0]})", lambda x: a[1](x) or b[1](x), {c} | b[2], [{c}] + b[3]

def schema(r, which=None):
    """Some tables, each with links to those before it, and lists of people for them. Next to those, the last ones before that where a line lets someone do more than it should."""
    bad = None
    while True:
        every, wrong = draw(r, which)
        if not wrong: return every, bad
        bad = every
def draw(r, which):
    every = {}
    for name in "ABCDE"[:r.randint(1, 4)] + "LM"[:r.randint(0, 2)]:
        t, list, before = Table(name, which), name in "LM", [b for b in every if b not in "LM"]
        if list or r.random() < .8: t.cols["who"] = "User", False
        if r.random() < .4: t.cols["other"] = "User", r.random() < .6
        for b in r.sample(before, min(len(before), 1 if list else r.randint(0, 2))): t.cols["to_" + b.lower()] = b, not list and r.random() < .3
        if not list and r.random() < .15: t.cols["up"] = name, True
        if not list and r.random() < .3: t.cols["code"] = "Code", False
        if not list and r.random() < .1: t.cols["key"] = "Code", False
        t.cols |= {"flag": ("Bool", False), "num": ("Int", False)} | ({"lvl": ("Int", True)} if r.random() < .5 else {})
        if not list: t.cols |= {c: k for c, k in {"word": ("Word", False), "day": ("Date", True), "at": ("Time", True)}.items() if r.random() < .3}
        owners = [c for c, k in t.links() if not t.cols[c][1] and (k == "User" and not list or k in every and every[k].guarded())]
        t.owner = r.choice(owners) if owners and r.random() < (.9 if list else .75) else None
        t.ruled = r.random() < .85 or not t.owner and any(k == "User" for _, k in t.links())
        if list and "who" in t.cols and r.random() < .5: t.unique = "who", next((c for c, k in t.links() if k != "User"), "num")
        every[name] = t
    for t in every.values():
        settable = [c for c in t.sets() if c != t.owner and c not in t.codes()]
        lists = [(l.name, p, *w[0]) for l in every.values() for p, k in l.links() if k == "User" and len(w := ways(every, t.name, l.name, p)) == 1 and l.owner == w[0][0]]
        by = ["everyone", "signed_in"] + ["User"] * 2 + [c for c, k in t.links() if k == "User" or k != t.name and every[k].guarded()] * 3 + lists * 4 + t.codes() * 5
        parts = r.random() < .3
        for _ in range(r.randint(1, 4) if t.ruled else 0):
            to, verbs = r.choice(by), sorted(r.sample(VERBS, r.choice([1, 1, 2, 3])), key=lambda _: r.random())
            # Nobody is in a list for a row that is not there yet, or has a code of it.
            if isinstance(to, tuple) and not to[3] or to in t.codes(): verbs = [v for v in verbs if v != "add"] or ["read"]
            of = every[to[0]].cols if isinstance(to, tuple) else ACCOUNT if to == "User" else t.cols
            reads, takes = r.sample([*t.cols], r.randint(1, len(t.cols))) if parts and "read" in verbs and r.random() < .7 else [], None
            if isinstance(to, str) and t.thing(to):
                above = every[t.cols[to][0]]
                # Where people read or change different columns there, a line has to say what it takes.
                unclear = "read" in verbs and above.parted() or verbs != ["read"] and (len({frozenset(l.cols) for l in above.rules if "change" in l.verbs}) > 1 or crowd(every, above, "change", ()) > 1)
                if unclear or r.random() < .3: takes = r.choice(["read", "change"]), r.sample([*above.cols], r.randint(0, 2))
            t.rules.append(Rule(verbs, r.sample(settable, r.randint(1, len(settable))) if "change" in verbs else [], to, condition(r, of) if to == "User" or r.random() < .4 else None, reads, takes))
    people = every["User"] = Table("User")
    people.cols = ACCOUNT
    for _ in range(r.randint(0, 3)):
        to = r.choice(["everyone", "signed_in", "User", "User"])
        verbs = r.sample(["read", "change", "delete"] if to == "User" else ["read", "read", "change"], 1 if r.random() < .6 else 2)
        verbs = [*dict.fromkeys(verbs)]
        reads = r.sample([*ACCOUNT], r.randint(1, 3)) if "read" in verbs and (to != "User" or r.random() < .4) else []
        people.rules.append(Rule(verbs, r.sample([*ACCOUNT], r.randint(1, 2)) if "change" in verbs else [], to, condition(r, ACCOUNT) if to == "User" or r.random() < .3 else None, reads))
    lines = [(t, l) for t in every.values() for l in t.rules]
    return every, any(climbs(every, t, l) for t, l in lines if isinstance(l.by, tuple) or l.by == "User") or any(shows(every, t, l) for t, l in lines if l.by in t.codes())

ACCOUNT = {"flag": ("Bool", False), "num": ("Int", False), "extra": ("Int", True)}

# Nobody can let others do more than they may do themselves. This works that out from the lines alone,
# like the compiler, and `gains` below by trying it. Someone is what they are, where that is seen from
# the row that it is about, and what is true of the rows on the way there.
def needs(l, verb):
    """What a line takes in the row that its column leads to. No columns are for something of it."""
    if l.takes: return l.takes[0], tuple(l.takes[1]) or ("all" if l.takes[0] == "read" else ())
    return ("read", "all") if verb == "read" and "read" in l.verbs else ("change", ())
def each(t, verb, cols):
    """The columns that take a line each, or `None` where one line is enough."""
    if verb == "read" and (not t.parted() or not cols) or verb in ("add", "delete") or not cols: return [None]
    return cols if cols != "all" else [*t.cols] + ["email"] * (t.name == "User")
def lets(t, l, verb, c): return t.lets_read(l) and (c is None or l.covers(c)) if verb == "read" else verb in l.verbs and (verb != "change" or c is None or c in l.cols)
def crowd(every, t, verb, cols):
    """How many people may do this with some of the rows: nobody, some, who is signed in, or everyone."""
    def many(l):
        if isinstance(l.by, tuple) or l.by == "User" or t.person(l.by): return 1
        return {"everyone": 3, "signed_in": 2}.get(l.by) or (0 if l.by in t.codes() else crowd(every, every[t.cols[l.by][0]], *needs(l, verb)))
    return min(max([many(l) for l in t.rules if lets(t, l, verb, c)], default=0) for c in each(t, verb, cols))
def differ(t, cols):
    """Every row that makes a difference for a condition, with only these columns."""
    of = lambda c: {"Bool": [True, False], "Int": [*range(-1, 5)], "Word": WORDS}.get(t.cols[c][0], [1]) + [None] * t.cols[c][1]
    rows = [{}]
    for c in sorted(cols): rows = [{**x, c: v} for x in rows for v in of(c)]
    return rows
def implies(t, have, want): return all(want[1](x) for x in differ(t, want[2].union(*[h[2] for h in have])) if all(h[1](x) for h in have))
def owners(every, t, at, given):
    if not t.owner: return []
    return [("person", (*at, t.owner), None, given)] if t.person(t.owner) else owners(every, every[t.cols[t.owner][0]], (*at, t.owner), given)
def those(every, t, l, verb, at, given):
    """Everyone whom a line is about."""
    if isinstance(l.by, tuple): return [("listed", (*at, *[c for _, c in l.by[3]]), (l.by[:3], l.where), given)]
    if l.by == "User": return [("account", (), l.where, given)]
    if l.where: given = given + [(at, l.where)]
    if l.by in ("everyone", "signed_in"): return [(l.by, (), None, given)]
    if not t.thing(l.by): return [("person" if t.person(l.by) else "code", (*at, l.by), None, given)]
    return whoever(every, every[t.cols[l.by][0]], *needs(l, verb), (*at, l.by), given + [((*at, l.by), None)])
def whoever(every, t, verb, cols, at, given):
    """Everyone who may do that with the row at the end of this way."""
    own = [("person", (*at, "id"), None, given)] * (verb == "read") if t.name == "User" else owners(every, t, at, given)
    lines = min([[l for l in t.rules if lets(t, l, verb, c)] for c in each(t, verb, cols)], key=len)
    return own + [x for l in lines for x in those(every, t, l, verb, at, given)]
def step(at, c):
    """The row that a column leads to. `at` has the columns that lead to a row, or `None` and those from it to the thing that a list is for."""
    if at is None or at[0] is not None: return at and (at[0] + (c,), ())
    return None if at[1][0] != c else (at[2], ()) if len(at[1]) == 1 else (None, at[1][1:], at[2])
def is_there(t, who, at, c):
    """Whether a column leads to a row for sure. One that can be empty does where someone has a right that goes by the same row."""
    to = step(at, c)
    return not t.cols[c][1] or bool(to) and (at[0] is None or any(way[:len(to[0])] == to[0] for way in [who[1], *[g[0] for g in who[3]]]))
def has(every, who, at, t, verb, cols):
    """Whether someone may do this with the row there, as far as the lines say."""
    if not t.guarded(): return True
    def owns(t, at):
        if t.name == "User" or not t.owner or not at: return False
        at = step(at, t.owner)
        return bool(at) and who[0] == "person" and at[0] == who[1] if t.person(t.owner) else owns(every[t.cols[t.owner][0]], at)
    if owns(t, at) or t.name == "User" and verb == "read" and at and who[0] == "person" and (step(at, "id") or [0])[0] == who[1]: return True
    def fits(l):
        if isinstance(l.by, tuple):
            end = at
            for _, c in l.by[3]: end = step(end, c)
            return who[0] == "listed" and who[2][0] == l.by[:3] and bool(end) and end[0] == who[1] and (not l.where or implies(every[l.by[0]], [who[2][1]] if who[2][1] else [], l.where))
        if l.by == "User": return who[0] == "account" and implies(every["User"], [who[2]], l.where)
        if l.where and not (at and at[0] is not None and implies(t, [w for way, w in who[3] if w and way == at[0]], l.where)): return False
        if l.by in ("everyone", "signed_in"): return l.by == "everyone" or who[0] not in ("everyone", "code")
        to = step(at, l.by)
        if t.thing(l.by): return is_there(t, who, at, l.by) and has(every, who, to, every[t.cols[l.by][0]], *needs(l, verb))
        return bool(to) and to[0] is not None and who[:2] == ("person" if t.person(l.by) else "code", to[0])
    return all(any(lets(t, l, verb, c) and fits(l) for l in t.rules) for c in each(t, verb, cols))
def lacks(every, t, line, at, people):
    """Whether a line gives something that not all of these people may do."""
    gives = [(v, [c]) for v in line.verbs for c in {"read": line.reads, "change": line.cols}.get(v, ())] + [(v, "all" if v == "read" else ()) for v in line.verbs if v in ("add", "delete") or v == "read" and not line.reads]
    return any(not has(every, who, at, t, *g) for g in gives for who in people)
def shows(every, t, line):
    """Whether others can read the code that this line goes by, and with that do more than before."""
    given = [((), line.where)] if line.where else []
    return any(lacks(every, t, line, ((), ()), those(every, t, l, "read", (), given)) for l in t.rules if l.by != line.by and t.lets_read(l) and l.covers(line.by))
def for_anyone(t, line, l):
    """Whether a line of a list, or of the accounts, is for people who can be anyone. Those may put themselves in there, if the line says how far that goes."""
    if l.by == "User": return False
    if isinstance(l.by, tuple): return t.name == "User" or l.by[:2] == line.by[:2] and not l.where
    return t.name == "User" or not t.thing(l.by)
def climbs(every, t, line):
    """Whether people can let themselves or others do more by the list that this line goes by, or by what an account is like."""
    role = line.by == "User"
    there, person = (every["User"], "id") if role else (every[line.by[0]], line.by[1])
    gives, (decides, parts) = line.where, line.where[2:] if line.where else (set(), [])
    way, link = ((), "") if role else ([c for _, c in line.by[3]], line.by[2])
    at = None if role else (None, tuple(way), (link,)) if way else ((link,), ())
    own, loose = {x[1] for x in owners(every, there, (), [])}, []
    for l in there.rules:
        if not {"add", "change"} & set(l.verbs): continue
        less = not for_anyone(there, line, l) and lacks(every, t, line, at, [x for x in those(every, there, l, "change", (), []) if x[0] != "person" or x[1] not in own])
        # After a list, and for some accounts, the condition is about whoever asks.
        row = None if isinstance(l.by, tuple) or l.by == "User" else l.where
        if less or for_anyone(there, line, l): loose.append((l, row, row[2] if row else set(), less))
    # What has to be true before they can change that decides as well.
    used = set(decides)
    for _ in there.cols: used |= {c for l, _, named, _ in loose if set(l.cols) & used for c in named}
    def can(sets, before, after, but=None):
        """Whether an update of these columns can make a row that is like `after` of one that is like `before`."""
        cols = set().union(*[w[2] for w in [*before, *after, but] if w])
        for x in differ(there, cols):
            if not all(w[1](x) for w in before if w) or but and but[1](x): continue
            if any(all(w[1]({**x, **y}) for w in after if w) for y in differ(there, cols & sets)): return True
        return False
    joins = [row for l, row, _, less in loose if "add" in l.verbs and not less and isinstance(l.by, str)]
    selves = [*joins]
    for l, row, named, less in loose:
        sets = set(l.cols)
        if less:
            if sets & (decides | {person}) and can(sets, [row], [gives], None if person in sets else gives or (0, lambda x: True, set())): return True
            if sets & (used - decides - {person}): return True
            if "add" in l.verbs and (can(set(), [row, gives], []) or used - decides - named): return True
            if "add" in l.verbs: joins.append(row)
    for l, row, named, less in loose:
        if less: continue
        mine = not role and l.by == person or l.by in there.codes()
        if any((c in used or not mine and c == person) and (role or c not in named) for c in l.cols): return True
        # They may say yes when others have asked them, and not when they asked themselves.
        if any(can(set(l.cols), [kept, row], [gives] if c in decides else []) for c in set(l.cols) & used for kept in joins): return True
        if "add" in l.verbs and any(not part & named for part in parts): return True
    # Whoever leaves and adds themselves again, or is in there twice, has a row in which nothing is left of what others decided.
    if role or not gives or not selves: return False
    others = any(set(l.cols) & decides for l in there.rules)
    def again(when):
        """Whether someone can be in there with less than what they get by adding themselves, because of others, while this is true of the row."""
        rows = differ(there, decides.union(*[w[2] for w in [*selves, when] if w]))
        can, chosen = [x for x in rows if any(not w or w[1](x) for w in selves)], lambda x: [x[c] for c in sorted(decides)]
        if not any(gives[1](x) for x in can): return False
        free = [chosen(x) for x in can]
        return any(not gives[1](x) and (not when or when[1](x)) and (others or chosen(x) not in free) for x in rows)
    if not (there.unique and {*there.unique} <= {person, link}) and again(None): return True
    for l in there.rules:
        if "delete" not in l.verbs and person not in l.cols or l.by == "User": continue
        if isinstance(l.by, tuple): theirs = l.by[:2] == line.by[:2]
        elif there.thing(l.by): theirs = lacks(every, t, line, at, [x for x in those(every, there, l, "change", (), []) if x[0] != "person" or x[1] not in own])
        else: theirs = l.by in ("everyone", "signed_in", person) or l.by in there.codes()
        if theirs and again(l.where): return True
    return False

def gains(r, every):
    """The same by trying it. Someone adds a row to a list for somebody, or changes one, or changes an account, by a line that is not for just anyone. What that person can do then and could not do before, whoever did that has to be allowed to do as well."""
    w, tables = World(r, every), [t for t in every.values() if t.guarded()]
    new = lambda t: {"id": 99, **{c: w.value(r, t, c) for c in t.cols}}
    fresh = [(t, new(t)) for t in tables if t.name != "User" for _ in range(3)]
    def all_of(u, but, known=False):
        out = {("add", t.name, i) for i, (t, x) in enumerate(fresh) if w.adds(u, t, x, known)}
        for t in tables:
            for x in w.rows[t.name].values():
                if (t.name, x["id"]) == but: continue
                out |= {(v, t.name, x["id"], c) for c in t.cols for v, may in (("read", w.sees(u, t, x, [c])), ("change", w.changes_some(u, t, x, {c}))) if may}
                if w.deletes(u, t, x): out.add(("delete", t.name, x["id"]))
        return out
    def only(t, line, anyone):
        t = copy(t); t.rules = [l for l in t.rules if for_anyone(t, line, l) == anyone]
        return t
    for line in {(l.by[:2] if isinstance(l.by, tuple) else "User"): l for t in every.values() for l in t.rules if isinstance(l.by, tuple) or l.by == "User"}.values():
        there = every["User" if line.by == "User" else line.by[0]]
        some, anyone, person = only(there, line, False), only(there, line, True), "id" if line.by == "User" else line.by[1]
        for _ in range(12):
            u, adds = r.choice(USERS), there.name != "User" and r.random() < .5
            x = new(there) if adds else r.choice([*w.rows[there.name].values()] or [None])
            if x is None or there.name != "User" and w.owns(u, there, x): continue
            if adds:
                if not w.adds(u, some, x) or w.adds(x[person], anyone, x): continue
                y = x
            else:
                cols = [c for c in sorted({c for l in some.rules for c in l.cols}) if r.random() < .6]
                y = {**x, **{c: w.value(r, there, c) for c in cols}}
                change = {c: y[c] for c in cols}
                if not cols or not w.changes(u, some, x, change) or w.changes(y[person], anyone, x, change): continue
            p, but = y[person], (there.name, x["id"])
            before = all_of(p, but, True) | all_of(u, but, True)
            w.rows[there.name][x["id"]] = y
            for turn in range(3 if adds else 1):
                # After they were added, they can say yes, and whatever else a line lets them do with that row.
                if turn:
                    now = w.rows[there.name][99]
                    change = {c: w.value(r, there, c) for l in anyone.rules for c in l.cols if r.random() < .6}
                    if not change or not w.changes(p, anyone, now, change): continue
                    w.rows[there.name][99] = {**now, **change}
                    p = w.rows[there.name][99][person]
                more = all_of(p, but) - before if p == y[person] else set()
                if more: return f"{u} made of {x} this row of {there.name}: {w.rows[there.name][x['id']]}. So now {p} can {sorted(more)[0]}, and {u} cannot."
            if adds: del w.rows[there.name][99]
            else: w.rows[there.name][x["id"]] = x
        # What others took from someone does not come back when that person leaves the list and adds themselves again, or once more.
        for _ in range(0 if there.name == "User" else 12):
            x, link = r.choice([*w.rows[there.name].values()] or [None]), line.by[2]
            cols = [c for c in sorted({c for l in there.rules for c in l.cols}) if c not in (person, link) and r.random() < .6]
            if x is None or not cols: continue
            p, now, but = x[person], {**x, **{c: w.value(r, there, c) for c in cols}}, (there.name, x["id"])
            # Whoever owns the list may change it back anyway.
            if w.owns(p, there, x): continue
            if not any(u != p and w.changes(u, there, x, {c: now[c] for c in cols}) for u in USERS): continue
            before = all_of(p, but, True)
            w.rows[there.name][x["id"]] = now
            if lost := before - all_of(p, but, True):
                new_one, leaves = {**new(there), person: p, link: x[link]}, w.deletes(p, there, now) or any(w.changes(p, there, now, {person: u}) for u in USERS if u != p)
                may = w.adds(p, anyone, new_one) and (leaves or not there.unique or any(now[c] != new_one[c] for c in there.unique))
                # Others can point to that row, so it stays, with someone else in it.
                if leaves: w.rows[there.name][x["id"]] = {**now, person: next(u for u in USERS if u != p)}
                if may: w.rows[there.name][99] = new_one
                if back := may and lost & all_of(p, but, True): return f"Others made of {x} this row of {there.name}: {now}. Then {p} {'left and ' * leaves}added {new_one}, and has this back: {sorted(back, key=str)[0]}."
                w.rows[there.name].pop(99, None)
            w.rows[there.name][x["id"]] = x
    return None

class World:
    """People and rows, and who may do what with them by the words of the guide."""
    def __init__(w, r, every):
        w.every, w.rows, w.code = every, {"User": {u: {"id": u, **{c: w.value(r, every["User"], c) for c in ACCOUNT}} for u in USERS}}, None
        for t in every.values():
            if t.name == "User": continue
            w.rows[t.name] = {}
            for id in range(1, r.randint(4, 9)): w.rows[t.name][id] = {"id": id, **{c: w.value(r, t, c) for c in t.cols}}
            if t.unique: w.rows[t.name] = {x["id"]: x for x in {(x[t.unique[0]], x[t.unique[1]]): x for x in w.rows[t.name].values()}.values()}
    def value(w, r, t, c):
        kind, empty = t.cols[c]
        if empty and r.random() < .3: return None
        if kind == "Code": return f"{t.name}{c}{r.random()}"[:r.choice([60, 60, 60, 14])]
        if kind in ("Word", "Date", "Time"): return r.choice(WORDS) if kind == "Word" else DAY if kind == "Date" else MOMENT
        return r.choice(USERS) if kind == "User" else r.random() < .5 if kind == "Bool" else r.randint(0, 3) if kind == "Int" else r.choice(list(w.rows[kind]) or [None])
    def owns(w, u, t, x):
        if t.name == "User": return x["id"] == u
        if not t.owner: return False
        if t.person(t.owner): return u is not None and x[t.owner] == u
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
        if l.by == "User": return u is not None and bool(l.where[1](w.rows["User"][u]))
        if l.where and not l.where[1](x): return False
        if l.by == "everyone": return True
        if l.by == "signed_in": return u is not None
        # A short one is none that nobody can guess.
        if l.by in t.codes(): return w.code is not None and x[l.by] == w.code and len(w.code) >= 16
        return u is not None and x[l.by] == u if t.person(l.by) else w.through(u, t, l, x, reading)
    def through(w, u, t, l, x, reading):
        """By a column that points to something: whoever may do there what the line takes. If it does not say
        that, whoever may read all of it, or change something in it."""
        if x[l.by] is None: return False
        to = w.every[t.cols[l.by][0]]
        row = w.rows[to.name][x[l.by]]
        verb, cols = l.takes or ("read" if reading and "read" in l.verbs else "change", [])
        if verb == "read": return w.sees(u, to, row, cols or to.cols)
        return all(w.changes_some(u, to, row, {c}) for c in cols) if cols else w.changes_some(u, to, row)
    def sees(w, u, t, x, cols):
        """Whether they may read each of these columns, or something of it if there are none."""
        if not t.guarded() or w.owns(u, t, x): return True
        lines = [l for l in t.rules if t.lets_read(l) and w.counts(u, t, l, x, True)]
        return all(any(l.covers(c) for l in lines) for c in cols) and bool(lines)
    def deletes(w, u, t, x): return not t.guarded() or t.name != "User" and w.owns(u, t, x) or any(w.counts(u, t, l, x, False) for l in t.rules if "delete" in l.verbs)
    def changes_some(w, u, t, x, cols=None): return t.name != "User" and w.owns(u, t, x) or any(w.counts(u, t, l, x, False) for l in t.rules if "change" in l.verbs and (not cols or cols & set(l.cols)))
    def along(w, u, t, x, path, free=False):
        """The columns on a path with the rows that have them, up to where there is nothing or they may not see it."""
        for i, c in enumerate(path):
            if not free and not w.sees(u, t, x, [c]): return
            yield t, c, x
            if i == len(path) - 1 or x[c] is None: return
            t = w.every[t.cols[c][0]]
            x = w.rows[t.name][x[c]]
    def follow(w, u, t, x, path, free=False):
        """What is at the end of a path."""
        if len(path) == 1: return x[path[0]]
        steps = [*w.along(u, t, x, path, free)]
        return steps[-1][2][path[-1]] if len(steps) == len(path) else None
    def by_column(w, l): return l.by[3][0][1] if isinstance(l.by, tuple) and l.by[3] else l.by if isinstance(l.by, str) else None
    def hangs_on(w, t):
        """The columns with the thing that a row belongs to, or that a line goes by. A person is no thing."""
        return {c for c in [t.owner, *map(w.by_column, t.rules)] if c and t.thing(c)}
    def points(w, u, t, y, cols):
        """An id that came with the request can only be of something that they know."""
        to = lambda c: w.every[t.cols[c][0]]
        return all(y[c] is None or w.sees(u, to(c), w.rows[to(c).name][y[c]], []) for c in cols if t.thing(c) and c not in w.hangs_on(t))
    def may_use(w, u, t, x, cols):
        """Whoever puts a row somewhere has to be able to see something of what it hangs on there."""
        for c in cols:
            if x[c] is None: continue
            kind = t.cols[c][0]
            if w.every[kind].guarded(): ok = w.sees(u, w.every[kind], w.rows[kind][x[c]], [])
            # Nobody has it, so it is for who is in a list for it.
            else: ok = any(w.counts(u, t, Rule(l.verbs, l.cols, l.by, None), x, True) for l in t.rules if isinstance(l.by, tuple) and w.by_column(l) == c)
            if not ok: return False
        return True
    def starts(w, t):
        """What belongs to nothing and has no person in it, like a team, can be added by every route."""
        return not t.owner and not w.hangs_on(t) and not any("add" in l.verbs for l in t.rules) and not any(k == "User" for _, k in t.links())
    def adds(w, u, t, x, known=False):
        """With `known`, whatever the row points to counts as something that they may see."""
        hangs, may_use = w.hangs_on(t), lambda *a: known or w.may_use(u, t, x, *a)
        if not known and not w.points(u, t, x, t.cols): return False
        if not t.guarded() or w.starts(t) or w.owns(u, t, x) and may_use(hangs - {t.owner}): return True
        return any(w.counts(u, t, l, x, False) and may_use(hangs - {w.by_column(l)}) for l in t.rules if "add" in l.verbs)
    def changes(w, u, t, x, new):
        y = {**x, **new}
        if not w.points(u, t, y, new): return False
        if not t.guarded(): return True
        moved = w.hangs_on(t) & set(new)
        # To move a row, a line has to let them do that where it is, and where it goes.
        ok = lambda l: w.counts(u, t, l, x, False) and (w.by_column(l) not in moved or w.counts(u, t, l, y, False)) and w.may_use(u, t, y, moved - {w.by_column(l)})
        own = t.name != "User" and w.owns(u, t, x) and (t.owner not in new or w.owns(u, t, y)) and w.may_use(u, t, y, moved - {t.owner})
        return own or all(any(ok(l) for l in t.rules if "change" in l.verbs and c in l.cols) for c in new)

class Ask:
    """One query in a route of its own. With `plain` the compiler takes it without `for`, and it may only
    find what they may see or change. `looks` are the columns that it looks at, or `None` for all of them,
    `out` what it puts in a type, `conds` what it asks about the rows that others lead to: the path, what
    to compare with, and the value or the field that has it. With `free` it asks for nobody's rights.
    `first` is a row that the route loads before that, for the same person. `sides` are conditions with
    `or` between them: for each a test, the columns that it looks at, and its own `conds`."""
    def __init__(a, n, who, t, text, op, fields, test, set=None, to="read", plain=False, looks=None, out=None, conds=(), free=False, first=None, sides=()):
        a.n, a.who, a.t, a.op, a.fields, a.test, a.set, a.to, a.plain = n, who, t, op, fields, test, set, to, plain
        a.looks, a.out, a.conds, a.free, a.first, a.sides = looks, out, conds, free, first, sides
        a.clashes = op == "insert" and bool(t.unique or t.codes())
        access = {"user": "signed_in(user)", "visitor": "public(visitor)", "everyone": "public"}[who]
        form = f" form {{ {', '.join(f'{f}: {k}' for f, k in fields.items())} }}" if fields else ""
        value = f"let x = db.{op}({text})" if not a.clashes else f"if let x = db.{op}({text}) {{ return json(x.id) }}"
        if first: value = f"let first = db.one({first} where .id == form.id)? {value}"
        uses = "db.read" + ", db.write" * (op in ("insert", "update", "delete")) + ", random" * ("random.token()" in text)
        used = "if x.len() == -1 { return json(1) }" if op in ("all", "group") else "" if a.clashes else "if x.num == -1 { return json(1) }" if op == "insert" else "if x == -1 { return json(1) }"
        type = f"type Out{n} {{ {' '.join(f'{f}: {k}' for f, k, _ in out)} }} " if out else ""
        a.text = f'{type}route POST "/q{n}" access {access}{form} uses {uses} {{ {value} {used} let mark = db.count(Zero) return json("q{n} {{mark}}") }}'

def path(r, every, t, ends):
    """A way to a column of another row, over up to three links."""
    if not t.roads(): return None
    way, at = [], t
    for step in range(3):
        links = at.roads()
        if not links or step and r.random() < .5: break
        c, k = r.choice(links)
        way, at = way + [c], every[k]
    ends = [c for c, (k, _) in at.cols.items() if k in ends]
    return (*way, r.choice(ends)) if ends else None

def questions(r, every):
    out = []
    kind = lambda t, c: (f"Id<{t.cols[c][0]}>" if t.cols[c][0] in every else "Text" if t.cols[c][0] == "Word" else t.cols[c][0]) + "?" * t.cols[c][1] + " min 0 max 9" * (t.cols[c][0] == "Int") + " max 9" * (t.cols[c][0] == "Word")
    def ask(*a, **k): out.append(Ask(len(out), *a, **k))
    def far(t, fields):
        """A condition on another row, with the field that it needs."""
        way = path(r, every, t, ("Bool", "Int"))
        if not way: return None
        at = t
        for c in way[:-1]: at = every[at.cols[c][0]]
        dot, (k, empty) = "." + ".".join(way), at.cols[way[-1]]
        if empty: return f"{dot} == none", (way, "==", None)
        if k == "Bool": v = r.random() < .5; return f"{dot} == {str(v).lower()}", (way, "==", v)
        if r.random() < .5: fields["v"] = "Int min 0 max 9"; return f"{dot} == form.v", (way, "==", "v")
        v = r.randint(0, 3)
        return f"{dot} != {v}", (way, "!=", v)
    def either(t, who, fields):
        """Some conditions with `or` between them, mostly about who asks."""
        def one():
            some = [(f".{c}", lambda x, u, f, c=c: x[c], [c], []) if k == "Bool" else (f".{c} * 2 > 3", lambda x, u, f, c=c: x[c] * 2 > 3, [c], []) for c, (k, empty) in t.cols.items() if k in ("Bool", "Int") and not empty]
            if "code" in fields: some += [(f".{c} == form.code", lambda x, u, f, c=c: x[c] == f["code"], [c], []) for c in t.codes()] * 3
            if who == "user": some += [(f".{c} == user.id", lambda x, u, f, c=c: x[c] == u, [c], []) for c, k in t.links() if k == "User"] * 2
            if r.random() < .3 and (c := far(t, fields)): some = [(c[0], lambda x, u, f: True, [], [c[1]])]
            return r.choice(some)
        def side():
            if r.random() < .7: return one()
            a, b = one(), one()
            return f"{a[0]} and {b[0]}", lambda x, u, f: a[1](x, u, f) and b[1](x, u, f), a[2] + b[2], a[3] + b[3]
        all = [side() for _ in range(r.choice([2, 2, 3]))]
        return f"({' or '.join(a[0] for a in all)})", [a[1:] for a in all]
    for t in every.values():
        # For these, the other half of the programs is enough.
        if t.name == "User" and any(t.away() for t in every.values()): continue
        whole = lambda c: every[c].guarded()
        near = [c for c, (k, _) in t.cols.items() if k in ("Bool", "Int")]
        # What a type gets from this row and from others, and conditions on those.
        for _ in range(5):
            who, code = r.choice(["user", "user", "visitor", "everyone"]), t.codes() and r.random() < .6
            ways = [w for w in (path(r, every, t, ("Bool", "Int", "User", *every)) for _ in range(r.randint(1, 3))) if w]
            if not t.guarded() and not any(whole(t.cols[w[0]][0]) for w in ways): continue
            fields, conds, looks = {}, [], []
            texts = []
            if r.random() < .5 and (c := far(t, fields)): texts.append(c[0]); conds.append(c[1])
            test = lambda x, u, f: True
            if r.random() < .4: c = r.choice(near or ["id"]); looks.append(c); texts.append(f".{c} == .{c}")
            if r.random() < .3: fields["id"] = f"Id<{t.name}>"; texts.append(".id == form.id"); test = lambda x, u, f: x["id"] == f["id"]
            free = who == "user" and r.random() < .15
            on = f"{t.name} any_owner" if free else f"{t.name} for {who}" if who != "everyone" or not code else t.name
            if code and not free: fields["code"] = "Text max 60"; on += " with form.code"
            sides = ()
            if not free and r.random() < .4: text, sides = either(t, who, fields); texts.append(text)
            where = f" where {' and '.join(texts)}" if texts else ""
            def kind_of(w):
                at = t
                for c in w[:-1]: at = every[at.cols[c][0]]
                return "Int" if at.cols[w[-1]][0] == "Int" else "Bool" if at.cols[w[-1]][0] == "Bool" else f"Id<{at.cols[w[-1]][0]}>"
            cols = [(f"f{i}", kind_of(w) + "?", w) for i, w in enumerate(ways + [(c,) for c in r.sample(near, min(1, len(near)))])]
            looks += [c[2][0] for c in cols if len(c[2]) == 1]
            how = r.random()
            if how < .7 or not cols:
                cols = [("id", f"Id<{t.name}>", ("id",)), *cols]
                ask(who, t, f"{on} into Out{len(out)} {{ {', '.join(f'{f}: .' + '.'.join(w) for f, _, w in cols)} }}{where} order .id limit 10_000", "all", fields, test, looks=looks, out=cols, conds=conds, free=free, sides=sides)
            elif how < .85:
                cols = [cols[0], ("n", "Int", None)]
                looks = [c for c in looks if texts and f".{c} == .{c}" in texts] + [c for c in cols[0][2] if len(cols[0][2]) == 1]
                ask(who, t, f"{on} into Out{len(out)} {{ f0: .{'.'.join(cols[0][2])}, n: count() }}{where} limit 10_000", "group", fields, test, looks=looks, out=cols, conds=conds, free=free, sides=sides)
            elif conds or sides: ask(who, t, f"{on}{where}", "count", fields, test, looks=[c for c in looks if f".{c} == .{c}" in texts], conds=conds, free=free, sides=sides)
        # One row, and then all that belongs to it, for the same person.
        for c, k in t.links():
            if k == "User" or not every[k].guarded() or not t.guarded() or r.random() < .3: continue
            who, code = r.choice(["user", "user", "visitor", "everyone"]), bool(every[k].codes()) and r.random() < .7
            on = f" for {who}" * (who != "everyone" or not code) + " with form.code" * code
            ask(who, t, f"{t.name}{on} where .{c} == first.id order .id limit 10_000", "all", {"id": f"Id<{k}>"} | ({"code": "Text max 60"} if code else {}), lambda x, u, f, c=c: x[c] == f["id"], first=k + on)
        if t.name == "User":
            # An account is only changed or deleted by whom a line lets do that.
            for who in ("user", "visitor", "everyone"):
                one = {"id": "Id<User>"}, lambda x, u, f: x["id"] == f["id"]
                ask(who, t, f"User for {who} where .id == form.id order .id limit 10_000", "all", *one)
                ask(who, t, f"User for {who} where .id == form.id", "delete", *one, to="delete", looks=[])
                cols = r.sample(near, r.randint(1, 2))
                ask(who, t, f"User for {who} where .id == form.id set {', '.join(f'.{c} = form.n_{c}' for c in cols)}", "update", one[0] | {f"n_{c}": kind(t, c) for c in cols}, one[1], set=[(c, False) for c in cols], to="change", looks=[])
            continue
        people = [c for c, k in t.links() if k == "User"]
        if not t.guarded() and any(whole(k) for c, k in t.links() if k != "User"):
            # Nothing says who may do what with it, but it points to something that not everyone may see.
            cols = [c for c in t.sets() if c not in t.codes()]
            new = ", ".join([f"{c}: form.n_{c}" for c in cols] + [f"{c}: random.token()" for c in t.codes()])
            for who in ("user", "everyone"): ask(who, t, f"{t.name} for {who} {{ {new} }}", "insert", {f"n_{c}": kind(t, c) for c in cols}, None, set=[(c, False) for c in cols], to="add")
        if t.guarded():
            for who in ("user", "visitor", "everyone"):
                filters = [("", {}, lambda x, u, f: True, []), (" where .flag", {}, lambda x, u, f: x["flag"], ["flag"]), (" where .id == form.id", {"id": f"Id<{t.name}>"}, lambda x, u, f: x["id"] == f["id"], [])]
                for c, k in t.links():
                    filters.append((f" where .{c} == form.c", {"c": f"Id<{k}>"}, lambda x, u, f, c=c: x[c] == f["c"], [c]))
                    if k == "User" and who == "user": filters.append((f" where user.id == .{c}", {}, lambda x, u, f, c=c: x[c] == u, [c]))
                for c in t.codes() * 2: filters.append((f" where .{c} == form.code", {"code": "Text max 60"}, lambda x, u, f, c=c: x[c] == f["code"], [c]))
                def on(fields):
                    """For whom, and with which code."""
                    if not t.codes() or "code" not in fields and r.random() < .6: return f" for {who}", fields
                    return (f" for {who}" if who != "everyone" else "") + " with form.code", {**fields, "code": "Text max 60"}
                for text, fields, test, looks in r.sample(filters, min(4, len(filters))):
                    to = r.choice(["read", "read", "change", "delete"])
                    whom, fields = on(fields)
                    ask(who, t, f"{t.name}{whom}{f' to {to}' if to != 'read' else ''}{text} order .id limit 10_000", "all", fields, test, to=to)
                text, fields, test, looks = r.choice(filters[1:])
                (whom, fields), conds = on(dict(fields)), []
                if r.random() < .3 and (c := far(t, fields)): text += " and " + c[0]; conds.append(c[1])
                sides = ()
                if r.random() < .3: more, sides = either(t, who, fields); text += " and " + more
                ask(who, t, f"{t.name}{whom}{text}", "delete", fields, test, to="delete", looks=looks, conds=conds, sides=sides)
                for _ in range(2):
                    text, fields, test, looks = r.choice(filters[1:])
                    # Mostly columns of one line, because with others the compiler says no.
                    some = r.choice([l.cols for l in t.rules if l.cols] or [t.sets()]) if r.random() < .7 else t.sets()
                    # A combination that is there already is answered with 409, which tests/live.py tries.
                    some = [c for c in some if c not in (t.unique or ()) and c not in t.codes()] or ["num" if t.unique != ("who", "num") else "flag"]
                    cols = r.sample(some, r.randint(1, len(some)))
                    own = [c for c in cols if c in people and who == "user" and r.random() < .5]
                    new = {f"n_{c}": kind(t, c) for c in cols if c not in own}
                    whom, fields = on(fields)
                    ask(who, t, f"{t.name}{whom}{text} set {', '.join(f'.{c} = ' + ('user.id' if c in own else f'form.n_{c}') for c in cols)}", "update", fields | new, test, set=[(c, c in own) for c in cols], to="change", looks=looks)
                own = [c for c in people if who == "user" and r.random() < .6]
                cols = [c for c in t.sets() if c not in t.codes() and (not t.cols[c][1] or r.random() < .7)]
                new = ", ".join([f"{c}: " + ("user.id" if c in own else f"form.n_{c}") for c in cols] + [f"{c}: random.token()" for c in t.codes()])
                ask(who, t, f"{t.name} for {who} {{ {new} }}", "insert", {f"n_{c}": kind(t, c) for c in cols if c not in own}, None, set=[(c, c in own) for c in cols], to="add")
        # What the compiler takes without `for` has to be theirs in every case.
        if t.guarded():
            for c in people:
                mine = lambda x, u, f, c=c: x[c] == u
                cols, code = [k for k in t.sets() if k not in t.codes()], "".join(f", {k}: random.token()" for k in t.codes())
                some = [k for k in r.choice([l.cols for l in t.rules if l.cols] or [cols]) if k not in (t.unique or ())] or ["flag"]
                new = {f"n_{k}": kind(t, k) for k in some}
                ask("user", t, f"{t.name} where .{c} == user.id order .id limit 10_000", "all", {}, mine, plain=True)
                ask("user", t, f"{t.name} where .{c} == user.id", "delete", {}, mine, to="delete", plain=True, looks=[c])
                ask("user", t, f"{t.name} where .{c} == user.id set {', '.join(f'.{k} = form.n_{k}' for k in some)}", "update", new, mine, set=[(k, False) for k in some], to="change", plain=True, looks=[c])
                ask("user", t, f"{t.name} {{ {', '.join(f'{k}: ' + ('user.id' if k == c else f'form.n_{k}') for k in cols)}{code} }}", "insert", {f"n_{k}": kind(t, k) for k in cols if k != c}, None, set=[(k, k == c) for k in cols], to="add", plain=True)
            # These ask nobody, and nearly all of them have to be refused.
            loose = [(" where .flag", {}, lambda x, u, f: x["flag"], ["flag"]), (" where .id == form.id", {"id": f"Id<{t.name}>"}, lambda x, u, f: x["id"] == f["id"], [])]
            loose += [(f" where .{c} == user.id or .flag", {}, lambda x, u, f, c=c: x[c] == u or x["flag"], [c, "flag"]) for c in people]
            loose += [(f" where any(.{c} == p for p in [user.id, form.p])", {"p": "Id<User>"}, lambda x, u, f, c=c: x[c] in (u, f["p"]), [c]) for c in people]
            cols, code = [k for k in t.sets() if k not in t.codes()], "".join(f", {k}: random.token()" for k in t.codes())
            (a, b, c), new = (r.choice(loose) for _ in range(3)), {f"n_{k}": kind(t, k) for k in cols}
            ask("user", t, f"{t.name}{a[0]} order .id limit 10_000", "all", *a[1:3], plain=True)
            ask("user", t, f"{t.name}{b[0]}", "delete", *b[1:3], to="delete", plain=True, looks=b[3])
            ask("user", t, f"{t.name}{c[0]} set .num = form.n_num", "update", c[1] | {"n_num": new["n_num"]}, c[2], set=[("num", False)], to="change", plain=True, looks=c[3])
            ask("user", t, f"{t.name} {{ {', '.join(f'{k}: form.n_{k}' for k in cols)}{code} }}", "insert", new, None, set=[(k, False) for k in cols], to="add", plain=True)
    return out

def rows(w, a, u, form, coded=True):
    """The rows that a query finds or adds, before it asks something about those that they lead to."""
    t, w.code = a.t, form.get("code") if coded and "with form.code" in a.text else None
    new = {c: u if mine else form[f"n_{c}"] for c, mine in a.set or []}
    if a.op == "insert":
        x = {"id": 0, **{c: None for c in t.cols}, **new}
        return [x] if w.adds(u, t, x) else []
    # Where a line names columns, whoever changes something also has to see what the query looks at.
    looks = lambda x: w.sees(u, t, x, [*t.cols, *["password"] * (t.name == "User")] if a.looks is None else [c for c in a.looks if c != "id"])
    does = {"read": lambda x: True, "delete": lambda x: w.deletes(u, t, x), "change": lambda x: w.changes(u, t, x, new) if a.op == "update" else w.changes_some(u, t, x)}[a.to]
    may = lambda x: a.free or does(x) and (looks(x) if a.to == "read" or t.parted() and a.looks != [] else True)
    # With `or`, each side only counts for whoever may see what that side looks at. What it leads to is `none` for others.
    either = lambda x: not a.sides or any(test(x, u, form) and (a.free or not cols or w.sees(u, t, x, cols)) and holds(w, a, u, form, x, conds) for test, cols, conds in a.sides)
    return [x for x in w.rows[t.name].values() if a.test(x, u, form) and may(x) and either(x)]

def holds(w, a, u, form, x, conds):
    """Whether what a query asks about the rows that this one leads to is true for them."""
    # Nothing is not the same as any value, but it is another one.
    return all((w.follow(u, a.t, x, way, a.free) == (form[v] if isinstance(v, str) else v)) == (how == "==") for way, how, v in conds)

def loads_first(w, a, u, form):
    """Whether a route gets past the row that it loads before the query, if there is one."""
    if not a.first: return True
    t, w.code = w.every[a.first.split(" ")[0]], form.get("code") if "with form.code" in a.first else None
    return form["id"] in w.rows[t.name] and w.sees(u, t, w.rows[t.name][form["id"]], t.cols)

def expected(w, a, u, form, coded=True):
    """The ids of the rows that a query has to find, or how many it adds. With a type, all that is in it."""
    value = lambda x, way: w.follow(u, a.t, x, way, a.free)
    found = [x for x in rows(w, a, u, form, coded) if holds(w, a, u, form, x, a.conds)]
    if a.op == "count": return [len(found)]
    if a.op == "group": return [(k, n) for k, n in Counter(value(x, a.out[0][2]) for x in found).items()]
    return [tuple(value(x, way) for _, _, way in a.out) if a.out else x["id"] for x in found]

def works(w, a, u, form, why):
    """Whether something works for someone, though the compiler says that it does not."""
    if "so this means nothing" in why:
        if a.first and f"line in {a.first.split(' ')[0]} " in why: return loads_first(w, a, u, form) != loads_first(w, a, u, {**form, "code": None})
        return expected(w, a, u, form) != expected(w, a, u, form, False)
    # More than one query can take, or a way around the lines that this does not need.
    if " more than " in why or a.free and "`any_owner`" in why or not loads_first(w, a, u, form): return False
    # What nobody else may read can be on one side of an `or`, and then only that one works for nobody else.
    if hidden := re.search(rf"line in {a.t.name} lets .*read `\.(\w+)`, so|line in {a.t.name} lets .* read `\.(\w+)`", why):
        c = hidden[1] or hidden[2]
        about = [s for s in a.sides if c in s[1]]
        if about and c not in (a.t.cols if a.looks is None else a.looks): a = copy(a); a.sides = about
    t, found, said = a.t, rows(w, a, u, form), re.match(r"No line in (\w+) lets .* read `\.(\w+)`(.*)", why)
    # That can be about the row that it loads before.
    if a.first and re.search(r"line in (\w+)", why)[1] != t.name: t = w.every[a.first.split(" ")[0]]; found = [w.rows[t.name][form["id"]]]
    if "only works for the owner" in why or "only works for their own account" in why or "belongs to the person it is for" in why: return any(not w.owns(u, t, x) for x in found)
    if "belong to someone else" in why or "nobody can give theirs" in why: return any(x[a.t.owner] != u for x in found)
    ways = [*(c[2] for c in a.out or [] if c[2]), *(c[0] for c in a.conds), *(c[0] for s in a.sides for c in s[2])]
    if not said or not any(len(way) > 1 for way in ways): return bool(found)
    # Nothing that these rows lead to is there for them, or only their own account.
    seen = [y for x in found for way in ways for t, c, y in w.along(u, a.t, x, way) if (t.name, c) == (said[1], said[2])]
    return any("their own account" not in said[3] or y["id"] != u for y in seen)

HEAD = "table Zero { zero: Int }\n"
THERE = "settings { there_db: SecretKey }\ndatabase there mysql settings.there_db\n"

def compare(dir, r, which=None):
    """Makes tables, rows and queries, and gives how many answers were compared and what was wrong."""
    every, bad = schema(r, which)
    # From here on, `which` is another database. Tables of another program in ours are made like the others.
    theirs, which = which == "postgres", None if which == "postgres" else which
    text = lambda every: HEAD + THERE * bool(which) + "\n".join(t.text(every) for t in every.values()) + "\n"
    os.makedirs(dir, exist_ok=True)
    if bad:
        def filled(t):
            """Something that adds a row, because a column is only a code when the program fills it with one."""
            cols = {f"n_{c}": (f"Id<{k}>" if k in bad else k) + "?" * empty + " min 0 max 9" * (k == "Int") for c, (k, empty) in t.cols.items() if k != "Code"}
            new = [f"{c[2:]}: form.{c}" for c in cols] + [f"{c}: random.token()" for c in t.codes()]
            return f'route POST "/{t.name}" access signed_in(user) form {{ {", ".join(f"{c}: {k}" for c, k in cols.items())} }} uses db.write, random {{ db.insert({t.name} any_owner {{ {", ".join(new)} }}) return json(1) }}\n'
        program = text(bad) + "".join(filled(t) for t in bad.values() if t.codes())
        with open(dir + "/main.opl", "w") as f: f.write(program)
        said = json.loads(run(["oplang", "check", "--json", dir], timeout=60).stdout)["problems"]
        if not any("themselves" in p["message"] or "can also read" in p["message"] for p in said): return 0, [f"The compiler takes this, and a line lets people do more than it should:\n{program}\n{said}"]
    if more := gains(r, every): return 0, [f"{more}\n{text(every)}"]
    w, asks, tables = World(r, every), questions(r, every), text(every)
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
                    kind, empty = k.replace("Id<", "").replace(">", "").split(" ")[0], "?" in k
                    if kind == "Text" and f[:2] == "n_": form[f] = r.choice(WORDS); continue
                    if kind == "Text": form[f] = r.choice([x[c] for t in every.values() for c in t.codes() for x in w.rows[t.name].values()] + ["wrong"]); continue
                    kind = kind.strip("?")
                    form[f] = None if empty and r.random() < .3 else r.random() < .5 if kind == "Bool" else r.randint(0, 3) if kind == "Int" else DAY if kind == "Date" else r.choice(USERS if kind == "User" else [*w.rows[kind]] + [99] * (f[0] != "n"))
                if any(v is None and "?" not in a.fields[f] for f, v in form.items()): continue
                yield u, form
    # What the compiler refuses may not work for anyone, or only for whom it says.
    refused, whole, useless, found = {}, asks, False, True; LEFT_OUT[1] += len(asks)
    # It does not show more than some problems at once.
    while found and not useless:
        asks, found = [a for a in asks if a.n not in refused], False
        for p in check(asks):
            n = p["start"]["line"] - first
            if p["code"] == "OP406" and "knows what is in" not in p["message"]: continue
            # Without a route that may add a row, nothing fills its code.
            if refused and "no code that nobody can guess" in p["message"]: useless = True; break
            # MySQL cannot do this in one query, and the compiler tells how to do it in two.
            if n >= 0 and "while it looks at others of that table" in p["message"]: refused.setdefault(asks[n].n, ""); found = True; continue
            # The owner of a list may change everything in there. Where a route does that, a line is wrong with which people get rid of it.
            if n < 0 and "with another one" in p["message"] and (more := [a.n for a in asks if a.op == "update" and f"people in {a.t.name} " in p["message"]]): refused.update(dict.fromkeys(more, "")); found = True; continue
            if n < 0 or p["code"] not in ("OP301", "OP406"): return tried, [f"Refused, {p['code']}: {p['message']} {p.get('help', '')}\n{tables}\n{asks[n].text if n >= 0 else ''}"]
            # What only the rows of another table can find is slow, so that is not taken.
            refused.setdefault(asks[n].n, p["message"] if p["code"] == "OP301" else ""); found = True
    for a in whole:
        why = refused.get(a.n)
        if not why or a.plain: continue
        for u, form in tries(a):
            tried += 1
            if works(w, a, u, form, why): wrong.append(f"Refused, but it works for {u} with {form}: {why}\n{a.text}\n{tables}")
    if useless: LEFT_OUT[0] += len(whole); return tried, wrong
    LEFT_OUT[0] += sum(why == "" for why in refused.values())
    # It may ask for indexes, and knows itself which ones.
    if any(p["code"] == "OP406" for p in check(asks)): run(["oplang", "check", "--fix", dir], timeout=60)
    left = json.loads(run(["oplang", "check", "--json", dir], timeout=60).stdout)["problems"]
    if left: return tried, wrong + [f"Refused with the indexes that it asked for: {left[0]['message']}\n{tables}"]
    # What it tells a person about adding rows has to be true as well.
    said = run(["oplang", "explain", dir], timeout=60).stdout.split("WHO ELSE MAY DO WHAT")[-1]
    for t in every.values():
        if t.owner or not t.rules or t.name == "User" or any("add" in l.verbs for l in t.rules): continue
        lines = re.search(rf"\n  {t.name}\n((?:    .*\n)*)", said)[1]
        if ("every route may add one" in lines, "nobody may add one" in lines) != (w.starts(t), not w.starts(t)): wrong.append(f"This is not true about adding a row to {t.name}:\n{lines}\n{tables}")
    if bad := make(dir): return tried, wrong + [bad]
    with open(dir + "/.oplang/src/main.rs", encoding="utf-8") as f: code = f.read()
    made, queries = abroad(code) if which else (tables_in(code), {int(q): read(sql) for q, sql in re.findall(rf"static Q(\d+): Query = Query {{ id: \d+, sql: {TEXT}, reads: &\[[^\]]*\], writes: &\[[^\]]*\] }};", code)})
    if isinstance(made, str): return tried, wrong + [made]
    name = f"rights{os.getpid()}"
    out = ["BEGIN;", f"CREATE SCHEMA {name}; SET LOCAL search_path = {name};", *made[0], *[l for l in made[1] if "FOREIGN KEY" not in l]] if not which else [f"DROP DATABASE IF EXISTS {name};", f"CREATE DATABASE {name};", f"USE {name};", *[m + ";" for m in made], "CREATE TABLE touched (id bigint);"]
    # Such a program gives each row its number itself.
    if theirs: out += [f'ALTER TABLE "{t.name.lower()}" ALTER COLUMN "id" ADD GENERATED BY DEFAULT AS IDENTITY;' for t in every.values() if t.which]
    # In MySQL, no day can also be one of zeros.
    zeros = lambda t, c, v, n: {"Date": "'0000-00-00'", "Time": "'0000-00-00 00:00:00'"}.get(t.cols[c][0]) if which and v is None and c in t.cols and n % 2 else None
    literal = lambda v: "NULL" if v is None else f"ARRAY{v}" if isinstance(v, list) else f"'{v}'" if isinstance(v, str) else str(v).lower()
    for t in every.values():
        if which and t.name == "User": continue
        for x in w.rows[t.name].values():
            if t.name == "User": x = {**x, "email": f"u{x['id']}@example.com", "password": "x"}
            out.append(f'INSERT INTO "{t.name.lower()}" ({", ".join(f"{c}" if c == "id" else chr(34) + c + chr(34) for c in x)}){"" if which else " OVERRIDING SYSTEM VALUE"} VALUES ({", ".join(zeros(t, c, v, x["id"]) or literal(v) for c, v in x.items())});')
        # That database does not say which rows a query adds, changes or deletes. So something in there writes it down.
        if which: out += [f"CREATE TRIGGER {t.name}_{does} {when} {does} ON \"{t.name.lower()}\" FOR EACH ROW INSERT INTO touched VALUES ({row}.id);" for when, does, row in [("AFTER", "INSERT", "NEW"), ("BEFORE", "UPDATE", "OLD"), ("BEFORE", "DELETE", "OLD")]]
        else: out.append(f"SELECT setval(pg_get_serial_sequence('{t.name.lower()}', 'id'), 1000) \\g /dev/null")
    jobs = []
    # Where it does not give a new row back, loading that is another query.
    calls_in = lambda text: [c for c in CALL.findall(text) if "(cx, id)" not in c[1]]
    for a in asks:
        # The query is the last one before the mark of its route.
        before = code[:code.index(f'"q{a.n} ')]
        line = next(l for l in reversed(before.split("\n")) if re.search(r"&Q\d+", l) and "FROM \\\"zero\\\"" not in l and " v_mark" not in l)
        params = dict(re.findall(r"let p(\d+) = rt::(?:bind|give)::<[^(]*>\(cx, (.*?)\);(?= )", line))
        # Next to a column of another program, a text goes without its type.
        params |= {p: params[of] for p, of in re.findall(r"let p(\d+) = rt::loose\(cx, p(\d+)\);", line)}
        calls = calls_in(line)
        if len(CALL.findall(line)) != len(re.findall(r"&Q\d+", line)): raise RuntimeError(f"This test cannot read every query in\n{line}")
        chosen = re.search(r"[;{] (if (?!let ).*)", line)
        choice = branches(chosen[1]) if chosen else line
        for k, (q, args) in enumerate(calls if not which else []):
            sql = queries[int(q)]
            if not sql.startswith("SELECT"): sql = f"WITH x AS ({sql if ' RETURNING ' in sql else sql + ' RETURNING id'}) SELECT id FROM x"
            out.append(f"PREPARE a{a.n}_{k} AS {sql};")
        for u, form in tries(a):
            def value(p):
                p = params[p]
                if "random_token" in p: return "new"
                if "v_user" in p or "v_visitor" in p: return u
                if "v_first" in p: return form["id"]
                if m := re.search(r"v_form\.c_(\w+)", p): return form[m[1]]
                if m := re.search(r"&\[((?:\d+i64(?:, )?)+)\]", p): return [int(n) for n in re.findall(r"(\d+)i64", m[1])]
                if p.strip('"') in WORDS: return p.strip('"')
                if not (m := re.fullmatch(r"(\d+)i64|(true|false)", p)): raise RuntimeError(f"This test cannot read the value {p} in\n{line}")
                return int(m[1]) if m[1] else m[2] == "true"
            if not loads_first(w, a, u, form): continue
            # Another query for each kind of account.
            mine = calls_in(branch(choice, w.rows["User"].get(u)))
            for k, (q, args) in enumerate(calls):
                if (q, args) not in mine: continue
                k, args = calls.index((q, args)), args
                if any(j[:3] == (a, u, form) and j[3] == k and j[4] is form for j in jobs[-9:]): continue
                given = [value(p) for p in re.findall(r"\bp(\d+)", args)]
                if which:
                    sql = written(queries[int(q)], lambda n: literal(given[n]), lambda n: [literal(v) for v in given[n]])
                    out += [f"SELECT '#{len(jobs)}';", *([sql + ";"] if sql.startswith("SELECT") else ["START TRANSACTION;", sql + ";", "SELECT id FROM touched;", "ROLLBACK;"])]
                else: out += [f"\\echo #{len(jobs)}", "SAVEPOINT s;", f"EXECUTE a{a.n}_{k}{f'({chr(44).join(map(literal, given))})' if given else ''};", "ROLLBACK TO s;"]
                jobs.append((a, u, form, k, form, mine.index((q, args))))
    if which:
        said, bad = client(which, out, dir + "/rights.sql")
        # What is there already is no row of this query.
        bad = [b for b in bad if b[0] != 1062 or not b[2].startswith("INSERT")]
        if bad: return tried, wrong + [f"Wrong SQL for {which}: {bad[0][0]} {bad[0][1]}\n{bad[0][2][:1500]}\n{tables}"]
        # A column with one bit comes out as that byte.
        said = said.replace("\x01", "1").replace("\\0", "0")
    else:
        out.append("ROLLBACK;")
        with open(dir + "/rights.sql", "w") as f: f.write("\n".join(out))
        r2 = run(["psql", "-XqAt", "-v", "ON_ERROR_STOP=1", "-d", "rights", "-f", dir + "/rights.sql"], env=ENV)
        if r2.returncode:
            at = re.search(r"rights\.sql:(\d+):", r2.stderr)
            return tried, wrong + [f"Wrong SQL: {r2.stderr[:700]}\n{out[int(at[1]) - 1][:1500] if at else ''}\n{tables}"]
        said = r2.stdout
    answers = [part.split("\n")[1:-1] for part in said.split("#")[1:]]
    if len(answers) != len(jobs): return tried, wrong + [f"{len(jobs)} questions got {len(answers)} answers."]
    shown, between = ({None: "NULL", True: "1", False: "0"}, "\t") if which else ({None: "", True: "t", False: "f"}, "|")
    for (a, u, form, k, _, second), got in zip(jobs, answers):
        want = expected(w, a, u, form)
        tried += 1
        if a.out: want = [between.join(shown[v] if v is None or isinstance(v, bool) else str(v) for v in x) for x in want]
        else: got = [int(l.split(between)[0]) for l in got if l]
        # With something unique, a second query tells "may not" from "is there already".
        if second: ok, got = got == [len(want)], f"{got} for the question whether they may"
        elif a.op == "insert":
            there = a.t.unique and any(all(y[c] == (u if mine else form[f"n_{c}"]) for c, mine in a.set if c in a.t.unique) and len([c for c, _ in a.set if c in a.t.unique]) == 2 for y in w.rows[a.t.name].values())
            ok = len(got) == len(want) if not there else not got
            if a.plain: ok = not got or bool(want)
        else: ok = sorted(got) == sorted(want) if not a.plain else set(got) <= set(want)
        if not ok:
            rows = "\n".join(f"  {t}: {list(x.values())}" for t, xs in w.rows.items() for x in xs.values())
            sql = queries[int(calls_in(next(l for l in reversed(code[:code.index(f'"q{a.n} ')].split(chr(10))) if re.search(r"&Q\d+", l) and " v_mark" not in l))[k][0])]
            wrong.append(f"{u} with {form} should get {want}, and got {got}:\n{a.text}\n{tables}{sql}\n{rows}")
    return tried, wrong

CALL = re.compile(r"cx\.(?:on\(0\)\.)?\w+(?:::<\w+>)?\(&Q(\d+), &\[([^\]]*)\](?:, (?:R\d+|row_\w+|far_\w+|true|false))?\)")

def branches(code):
    """`if v_user.c_flag { A } else { B }` as a condition in Python, and both sides in the same way."""
    if not code.startswith("if "): return code
    at = code.index(" { ")
    def block(at):
        depth = 0
        for i in range(at, len(code)):
            depth += (code[i] == "{") - (code[i] == "}")
            if not depth: return code[at + 1:i].strip(), i + 1
    yes, end = block(at + 1)
    no, _ = block(code.index("{", end))
    test = re.sub(r"v_\w+\.is_some_and\(\|u\| (.*)\)$", r"u is not None and (\1)", code[3:at])
    test = re.sub(r"&\*cx\.arena\.alloc_slice_copy\(&\[([^\]]*)\]\)", r"[\1]", test).replace(".contains(&(", ".__contains__((")
    test = re.sub(r"\(([^()]*)\)\.is_(none|some)\(\)", lambda m: f"({m[1]} is {'not ' * (m[2] == 'some')}None)", test)
    test = re.sub(r"\bSome\((\d+i64)\)", r"\1", test)
    test = re.sub(r"\b(?:u|v_\w+)\.c_(\w+)", r"u['\1']", re.sub(r"(\d+)i64", r"\1", test))
    test = re.sub(r"!(?!=)", " not ", test.replace("&&", " and ").replace("||", " or ").replace("true", "True").replace("false", "False"))
    return test, branches(yes), branches(no)
def branch(choice, account):
    """What the program runs for someone with an account like that, or without one."""
    while isinstance(choice, tuple): choice = choice[1 if eval(choice[0], {"u": account}) else 2]
    return choice

def where(n):
    """Which database the program with this number is about."""
    return [None, "mariadb", "postgres", "mysql"][n % 4]
# Queries that were refused without looking at whether they work, and all queries.
LEFT_OUT = [0, 0]
def work(job):
    first, seed, end = job; LEFT_OUT[:] = [0, 0]
    count, tried, found = 0, 0, []
    for n in range(first, sys.maxsize, WORKERS):
        if time.time() > end or len(found) > 2: return count, tried, found, LEFT_OUT
        try: more, wrong = compare(f"{HOME}/rights{os.getpid()}", random.Random(f"{seed}-{n}"), where(n))
        except Exception as e: raise RuntimeError(f"This happened with seed {seed}-{n}") from e
        count, tried, found = count + 1, tried + more, found + [f"{seed}-{n}: {x}" for x in wrong[:1]]

if __name__ == "__main__":
    seconds, seed = float((sys.argv + ["8"])[1]), (sys.argv + ["", "1"])[2]
    database("rights")
    ready()
    if "-" in seed: sys.exit("\n\n".join(compare(HOME + "/one", random.Random(seed), where(int(seed.split("-")[1])))[1]) or 0)
    with Pool(WORKERS) as pool: every = pool.map(work, [(n, seed, time.time() + seconds) for n in range(WORKERS)])
    count, tried, found = sum(a[0] for a in every), sum(a[1] for a in every), [f for a in every for f in a[2]]
    out, all_of_them = (sum(a[3][i] for a in every) for i in (0, 1))
    for f in found[:3]: print("FAIL", f, "\n")
    print(f"{tried} answers about who may do what, in {count} random programs (seed {seed}): " + (f"{len(found)} programs with a wrong one" if found else "all fine") + f". Of {all_of_them} queries, {out} were left out")
    # Otherwise a compiler that refuses everything would look like one without mistakes.
    if out > all_of_them / 4: print("FAIL that is too many of them"); sys.exit(1)
    sys.exit(bool(found))
