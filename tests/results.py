"""Random calculations, conditions and totals, and what a program makes of them. Each is worked out
a second time in plain Python, by what GUIDE.md says and without looking at the compiler, so a program
that runs and answers something wrong is found too. The rows are in Postgres, MariaDB and MySQL. Then
people sign up, in and out and change their notes and passwords in a random order, and a small model
in here says after each step who is signed in and what they see.

  ./test                           one program, always the same
  ./test random [seconds] [seed]   new ones, until the time is over

With a seed like 7-3, which a wrong result says, it is only that program."""
import calendar, json, os, random, re, sys, time, urllib.parse as U
from datetime import date, datetime, timedelta, timezone
from http.client import HTTPException
from decimal import ROUND_HALF_UP, Decimal as D, localcontext
from zoneinfo import ZoneInfo
os.environ.setdefault("PGPORT", "19438")  # `client` looks at this when it is loaded.
from random_programs import ENV, HOME, database, run
os.environ.update({k: v for k, v in ENV.items() if k.startswith("PG")})
from client import Server, ask, mysql, ready, token, until

class Ends(Exception):
    """This ends the request with status 500, like a number that is too large."""
class Unsure(Exception):
    """The guide does not say what comes out."""

def whole(n):
    if not -2**63 <= n < 2**63: raise Ends
    return n
def real(f):
    if f != f or f in (float("inf"), float("-inf")): raise Ends
    return f
def rounded(x, n):
    """Halves go away from zero."""
    with localcontext() as c: c.prec = 90; return D(x).quantize(D(1).scaleb(-n), ROUND_HALF_UP) + 0  # never -0.00
def exact(f):
    with localcontext() as c:
        c.prec = 90; x = f()
        if abs(x) > D(10) ** 24: raise Unsure
        return x
def cut(a, b):
    """Whole numbers: `/` drops the remainder, and `%` is what is left."""
    if b == 0: return None, None
    q = abs(a) // abs(b) * (1 if (a < 0) == (b < 0) else -1)
    return whole(q), a - q * b
def commas(n): return f"{n:,}"
def day(f):
    try: return f()
    except (OverflowError, ValueError): raise Ends from None
def months(d, n):
    m = d.year * 12 + d.month - 1 + n
    if not 12 <= m < 120_000: raise Ends
    return date(m // 12, m % 12 + 1, min(d.day, calendar.monthrange(m // 12, m % 12 + 1)[1]))
def moment(d, t, z): return int(datetime(d.year, d.month, d.day, t // 3600, t // 60 % 60, t % 60, tzinfo=ZoneInfo(z)).timestamp())
def there(at, z): return datetime.fromtimestamp(at, ZoneInfo(z))
def clock(t): return f"{t // 3600:02}:{t // 60 % 60:02}" + f":{t % 60:02}" * (t % 60 != 0)
def seconds(x): return x.hour * 3600 + x.minute * 60 + x.second
def last(xs, key): return sorted(xs, key=key)

WORDS = ["", "a", "Ann", "ann", "é b", " x ", "a,b,,c", "12", "-7", "1.50", "2024-02-29", "ÉA", "ß", "\U0001f469 b", "Zoë", "z", "aba", "100%", "a_b", "\\", "'", "<b>&"]
ZONES = ["UTC", "Europe/Paris", "America/New_York", "Asia/Kolkata", "Australia/Lord_Howe", "America/Sao_Paulo"]
COLORS = ["Red", "Green", "Blue"]
# The columns: what they are in OPlang and in MySQL, and values for them.
COLS = {
    "n": ("Int", "bigint", lambda r: r.choice([0, 1, -1, 2, 3, 7, -7, 10, r.randint(-999, 999)])),
    "k": ("Int", "bigint", lambda r: r.choice([0, 1, 2, -3, 5, r.randint(-50, 50)])),
    "big": ("Int", "bigint", lambda r: r.choice([0, 1, 2**62, -2**62, 2**53 + 1, 10**15, -1234567, r.randint(-10**12, 10**12)])),
    "m": ("Int?", "bigint", lambda r: r.choice([None, 0, 1, 2, r.randint(-99, 99)])),
    "f": ("Float", "double", lambda r: r.choice([0.0, 0.5, -0.5, 1.5, 2.5, -2.5, 1.005, 0.1, 1e9, r.randint(-9999, 9999) / 8])),
    "g": ("Float?", "double", lambda r: r.choice([None, 0.0, 0.25, 3.5, r.randint(-999, 999) / 16])),
    "p": ("Decimal<2>", "decimal(20,2)", lambda r: D(r.choice([0, 1, 5, -5, 50, 150, 199, -250, 12345678, r.randint(-99999, 99999)])).scaleb(-2)),
    "q": ("Decimal<4>?", "decimal(20,4)", lambda r: r.choice([None, D("0.0000"), D(r.choice([1, 5000, -5000, 10550, r.randint(-99999, 99999)])).scaleb(-4)])),
    "b": ("Bool", "boolean", lambda r: r.random() < .5),
    "c": ("Color", "varchar(20)", lambda r: r.choice(COLORS)),
    "h": ("Color?", "varchar(20)", lambda r: r.choice([None, *COLORS])),
    "t": ("Text", "varchar(200)", lambda r: r.choice(WORDS)),
    "u": ("Text?", "varchar(200)", lambda r: r.choice([None, *WORDS])),
    "d": ("Date", "date", lambda r: r.choice([date(2024, 2, 29), date(2024, 3, 31), date(2025, 10, 26), date(2026, 1, 31), date(1999, 12, 31)] + [date(1980, 1, 1) + timedelta(r.randrange(20000))] * 3)),
    "e": ("Date?", "date", lambda r: r.choice([None, date(1, 1, 1), date(9999, 12, 31), date(2024, 1, 31), date(1900, 2, 28)])),
    "o": ("TimeOfDay", "time", lambda r: r.choice([0, 3600 * 2 + 1800, 43200, 86399, 86340, r.randrange(1440) * 60, r.randrange(86400)])),
    "z": ("Zone", "varchar(64)", lambda r: r.choice(ZONES)),
    "at": ("Time", "datetime(6)", None),
    "ns": ("[Int]", "json", lambda r: [r.randint(-9, 9) for _ in range(r.randrange(5))]),
    "ts": ("[Text]", "json", lambda r: [r.choice(WORDS) for _ in range(r.randrange(4))]),
}
LIMITS = {"Int": " min -9_000_000_000_000_000_000 max 9_000_000_000_000_000_000", "Float": " min -1000000000000.0 max 1000000000000.0", "Text": " max 200", "Decimal<2>": " min -100000000 max 100000000", "Decimal<4>": " min -100000000 max 100000000"}
TABLES = {"Row": None, "RowA": "mariadb", "RowB": "mysql"}

def text(t):
    return '"' + re.sub(r'[\\"{}]', lambda m: "\\" + m[0], t) + '"'
def literal(kind, v):
    """How a value is written in a program."""
    if kind == "Text": return text(v)
    if kind == "Int": return f"({v})" if v < 0 else str(v)
    if kind == "Float": x = f"{v:.6f}".rstrip("0"); x += "0" * x.endswith("."); return f"({x})" if v < 0 else x
    if kind.startswith("Decimal"): return f"({v})" if v < 0 else str(v)
    if kind == "Bool": return "true" if v else "false"
    if kind == "Color": return f"Color.{v}"
    if kind == "Date": return f'date("{v.isoformat()}")'
    if kind == "TimeOfDay": return f'time_of_day("{clock(v)}")'
    if kind == "Zone": return f'zone("{v}")'

class Calc:
    """Writes a calculation, and gives a function that does the same. Its argument is the row, and what
    `if let` and loops have named."""
    def __init__(s, r): s.r, s.names, s.scope = r, 0, []
    def name(s): s.names += 1; return f"v{s.names}"
    def with_name(s, kind, make):
        n = s.name(); s.scope.append((n, kind))
        try: return n, *make()
        finally: s.scope.pop()
    def leaf(s, t):
        r, ways = s.r, []
        for c, (k, _, _) in COLS.items():
            if k == t: ways += [(f"r.{c}", lambda x, c=c: x[c])] * 2
        for n, k in s.scope:
            if k == t: ways += [(n, lambda x, n=n: x[n])] * 4
        value = {"Int": lambda: r.choice([0, 1, 2, 3, 10, -4]), "Float": lambda: r.choice([0.5, 2.0, -1.25]), "Decimal<2>": lambda: D(r.choice([50, 125, -300])).scaleb(-2), "Decimal<4>": lambda: D(r.choice([1, 10550])).scaleb(-4),
                 "Text": lambda: r.choice(WORDS), "Bool": None, "Color": lambda: r.choice(COLORS), "Date": lambda: date(2024, r.randint(1, 12), 28), "TimeOfDay": lambda: r.randrange(1440) * 60, "Zone": lambda: r.choice(ZONES)}.get(t)
        if t == "Decimal<4>": ways = [("(r.p * r.p)", lambda x: exact(lambda: x["p"] * x["p"])), ("(r.q ?? 1.0550)", lambda x: D("1.0550") if x["q"] is None else x["q"])]
        if not ways and t[-1] == "?":
            a, af = s.leaf(t[:-1]); return f"[{a}].first()", af
        # A Decimal in the code is only one where one is needed.
        if value and (not ways or r.random() < .25) and not t.startswith("Decimal"): v = value(); return literal(t, v), lambda x: v
        return r.choice(ways)
    def e(s, t, d):
        if d <= 0 or s.r.random() < .12: return s.leaf(t)
        if t[0] == "[": return s.list(t, d - 1)
        if t[-1] == "?": return s.optional(t, d - 1)
        if s.r.random() < .15:
            (c, cf), (a, af), (b, bf) = s.e("Bool", d - 1), s.e(t, d - 1), s.e(t, d - 1)
            return f"(if {c} {{ {a} }} else {{ {b} }})", lambda x: af(x) if cf(x) else bf(x)
        if s.r.random() < .12:
            o, of = s.e(t + "?", d - 1)
            n, (a, af), (b, bf) = s.with_name(t, lambda: (s.e(t, d - 1), s.leaf(t)))
            if n in b: b, bf = a, af
            if re.search(rf"\b{n}\b", b): (b, bf) = s.leaf(t)
            return f"(if let {n} = {o} {{ {a} }} else {{ {b} }})", lambda x: bf(x) if (v := of(x)) is None else af({**x, n: v})
        if s.r.random() < .2 and t + "?" in KINDS:
            (o, of), (b, bf) = s.e(t + "?", d - 1), s.e(t, d - 1)
            return f"({o} ?? {b})", lambda x: bf(x) if (v := of(x)) is None else v
        return {"Int": s.int, "Float": s.float, "Bool": s.bool, "Text": s.text, "Date": s.date, "Time": s.time, "TimeOfDay": s.clock, "Decimal<2>": s.money, "Decimal<4>": s.rate}.get(t, lambda d: s.leaf(t))(d - 1)
    def two(s, t, d, form, f):
        (a, af), (b, bf) = s.e(t, d), s.e(t, d)
        return form.format(a=a, b=b), lambda x: f(af(x), bf(x))
    def over(s, t, d, form, f):
        """Dividing by something that the compiler cannot know, because by a fixed number there always is a result."""
        (a, af), (b, bf), c = s.e(t, d), s.e(t, d), {"Int": "k", "Float": "f"}.get(t, "p")
        return form.format(a=a, b=f"{b}.min(r.{c})"), lambda x: f(af(x), min(bf(x), x[c]))
    def one(s, t, d, form, f):
        a, af = s.e(t, d)
        return form.format(a=a), lambda x: f(af(x))
    def int(s, d):
        r = s.r; n = r.choice([1, 2, 3, 7, -2, 10])
        return r.choice([
            lambda: s.two("Int", d, "({a} + {b})", lambda a, b: whole(a + b)), lambda: s.two("Int", d, "({a} - {b})", lambda a, b: whole(a - b)), lambda: s.two("Int", d, "({a} * {b})", lambda a, b: whole(a * b)),
            lambda: s.one("Int", d, f"({{a}} / {literal('Int', n)})", lambda a: cut(a, n)[0]), lambda: s.one("Int", d, f"({{a}} % {literal('Int', n)})", lambda a: cut(a, n)[1]),
            lambda: s.two("Int", d, "{a}.min({b})", min), lambda: s.two("Int", d, "{a}.max({b})", max),
            lambda: s.one("Float", d, "{a}.round()", lambda a: whole(int(rounded(D(a), 0)))), lambda: s.one("Text", d, "{a}.len()", len), lambda: s.one("[Int]", d, "{a}.len()", len), lambda: s.one("[Text]", d, "{a}.len()", len),
            lambda: s.one("[Int]", d, "{a}.sum()", lambda a: whole(sum(a))), lambda: s.one("Date", d, "{a}.year()", lambda a: a.year), lambda: s.one("Date", d, "{a}.month()", lambda a: a.month), lambda: s.one("Date", d, "{a}.day()", lambda a: a.day),
            lambda: s.one("Date", d, "{a}.weekday()", date.isoweekday), lambda: s.two("Date", d, "{a}.days_until({b})", lambda a, b: (b - a).days), lambda: s.two("TimeOfDay", d, "{a}.minutes_until({b})", lambda a, b: cut(b - a, 60)[0] if (b - a) % 60 == 0 else unsure()),
            lambda: s.one("TimeOfDay", d, "{a}.hour()", lambda a: a // 3600), lambda: s.one("TimeOfDay", d, "{a}.minute()", lambda a: a // 60 % 60), lambda: s.two("Time", d, "{a}.seconds_until({b})", lambda a, b: b - a),
            lambda: s.one("Decimal<2>", d, "{a}.round(0).to_int()", lambda a: whole(int(rounded(a, 0)))), lambda: s.match(d, "Int")])()
    def match(s, d, t):
        on, of = s.e("Color", d); arms = [s.e(t, d - 1) for _ in range(3)]
        return f"(match {on} {{ Color.Red => {arms[0][0]}, Color.Blue => {arms[1][0]}, else => {arms[2][0]} }})", lambda x: arms[{"Red": 0, "Blue": 1, "Green": 2}[of(x)]][1](x)
    def float(s, d):
        return s.r.choice([
            lambda: s.two("Float", d, "({a} + {b})", lambda a, b: real(a + b)), lambda: s.two("Float", d, "({a} - {b})", lambda a, b: real(a - b)), lambda: s.two("Float", d, "({a} * {b})", lambda a, b: real(a * b)),
            lambda: s.one("Int", d, "{a}.to_float()", float), lambda: s.one("Decimal<2>", d, "{a}.to_float()", float), lambda: s.one("Float", d, "({a} / 4.0)", lambda a: a / 4), lambda: s.two("Float", d, "{a}.max({b})", max)])()
    def money(s, d):
        n = s.r.choice([2, 3, -4])
        return s.r.choice([
            lambda: s.two("Decimal<2>", d, "({a} + {b})", lambda a, b: exact(lambda: a + b)), lambda: s.two("Decimal<2>", d, "({a} - {b})", lambda a, b: exact(lambda: a - b)), lambda: s.one("Decimal<2>", d, f"({{a}} * {literal('Int', n)})", lambda a: exact(lambda: a * n)),
            lambda: s.one("Decimal<4>", d, "{a}.round(2)", lambda a: exact(lambda: rounded(a, 2))), lambda: s.one("Float", d, "{a}.to_decimal(2)", lambda a: exact(lambda: rounded(D(f"{a:.14e}"), 2))), lambda: s.one("Int", d, "{a}.to_decimal(2)", lambda a: exact(lambda: D(a))),
            lambda: s.one("Decimal<2>", d, f"{{a}}.divide({literal('Int', n)}, 2)", lambda a: exact(lambda: rounded(a / n, 2))), lambda: s.two("Decimal<2>", d, "{a}.min({b})", min), lambda: s.mixed(d)])()
    def mixed(s, d):
        (a, af), (b, bf) = s.e("Decimal<2>", d), s.e("Decimal<4>", d)
        return f"({a} * {b}).round(2)", lambda x: exact(lambda: rounded(af(x) * bf(x), 2))
    def rate(s, d):
        return s.r.choice([lambda: s.two("Decimal<2>", d, "({a} * {b})", lambda a, b: exact(lambda: a * b)), lambda: s.two("Decimal<4>", d, "({a} + {b})", lambda a, b: exact(lambda: a + b)), lambda: s.two("Decimal<4>", d, "({a} - {b})", lambda a, b: exact(lambda: a - b))])()
    def bool(s, d):
        r = s.r
        def compared():
            t = r.choice(["Int", "Int", "Float", "Decimal<2>", "Text", "Date", "TimeOfDay", "Time"]); sign = r.choice(["<", "<=", ">", ">=", "==", "!="])
            return s.two(t, d, "({a} " + sign + " {b})", SIGNS[sign])
        def same():
            t = r.choice(["Color", "Bool", "[Int]", "[Text]", "Int?", "Text?", "Date?"]); sign = r.choice(["==", "!="])
            return s.two(t, d, "({a} " + sign + " {b})", SIGNS[sign])
        def both():
            (a, af), (b, bf) = s.e("Bool", d), s.e("Bool", d); word = r.choice(["and", "or"])
            return f"({a} {word} {b})", (lambda x: af(x) and bf(x)) if word == "and" else (lambda x: af(x) or bf(x))
        def each():
            t = r.choice(["Int", "Text"]); l, lf = s.e(f"[{t}]", d); word, does = r.choice([("all", all), ("any", any)])
            n, (c, cf) = s.with_name(t, lambda: (s.e("Bool", d - 1),))
            return f"{word}({c} for {n} in {l})", lambda x: does([cf({**x, n: v}) for v in lf(x)])
        def within():
            t = r.choice(["Int", "Text"]); (a, af), (l, lf) = s.e(t, d), s.e(f"[{t}]", d)
            return f"({a} in {l})", lambda x: af(x) in lf(x)
        t = r.choice(["Int", "Text"])
        return r.choice([compared, compared, compared, same, both, both, each, within, lambda: s.one("Bool", d, "(not {a})", lambda a: not a), lambda: s.two("Text", d, "({a} contains {b})", lambda a, b: b in a),
                         lambda: s.two("Text", d, "{a}.starts_with({b})", str.startswith), lambda: s.two("Text", d, "{a}.ends_with({b})", str.endswith), lambda: s.one("Text", d, "{a}.is_empty()", lambda a: not a),
                         lambda: s.one(r.choice(["Int?", "Text?"]), d, "{a}.is_some()", lambda a: a is not None), lambda: s.one(r.choice(["Date?", "Text?"]), d, "{a}.is_none()", lambda a: a is None),
                         lambda: s.two(f"[{t}]", d, "{a}.has_any({b})", lambda a, b: any(v in a for v in b)), lambda: s.two(f"[{t}]", d, "{a}.has_all({b})", lambda a, b: all(v in a for v in b))])()
    def text(s, d):
        r, n, by = s.r, s.r.randrange(4), s.r.choice([",", " ", "a"])
        def filled():
            t = r.choice(["Int", "Text", "Date", "TimeOfDay", "Decimal<2>", "Color"]); (a, af), (b, bf) = s.e(t, d), s.e("Text", d)
            return f'"<{{{a}}}|{{{b}}}>"', lambda x: f"<{shown(t, af(x))}|{bf(x)}>"
        def replaced():
            (a, af), (b, bf) = s.e("Text", d), s.e("Text", d)
            return f"{a}.replace({text(by)}, {b})", lambda x: af(x).replace(by, bf(x))
        return r.choice([filled, filled, replaced, lambda: s.one("Text", d, "{a}.trim()", str.strip), lambda: s.one("Text", d, "{a}.lower()", str.lower), lambda: s.one("Text", d, "{a}.upper()", str.upper),
                         lambda: s.one("Text", d, f"{{a}}.first({n})", lambda a: a[:n]), lambda: s.one("[Text]", d, f"{{a}}.join({text(by)})", by.join), lambda: s.one("Int", d, "{a}.with_commas()", commas), lambda: s.one("Decimal<2>", d, "{a}.with_commas()", lambda a: commas(rounded(a, 2))),
                         lambda: s.one("TimeOfDay", d, "{a}.am_pm()", lambda a: f"{(a // 3600 + 11) % 12 + 1}:{a // 60 % 60:02} {'AM' if a < 43200 else 'PM'}"), lambda: s.one("Date", d, "{a}.month_name()", lambda a: calendar.month_name[a.month]),
                         lambda: s.one("Date", d, "{a}.weekday_name()", lambda a: calendar.day_name[a.weekday()]), lambda: s.one("Time", d, "{a}.iso()", iso), lambda: s.match(d, "Text")])()
    def date(s, d):
        n = s.r.choice([0, 1, -1, 30, 365, -400, 3_000_000]); m = s.r.choice([1, -1, 11, 12, -25, 120_000])
        def seen():
            (a, af), (z, zf) = s.e("Time", d), s.e("Zone", d)
            return f"{a}.date_in({z})", lambda x: there(af(x), zf(x)).date()
        return s.r.choice([lambda: s.one("Date", d, f"{{a}}.plus_days({literal('Int', n)})", lambda a: day(lambda: a + timedelta(n))), lambda: s.one("Date", d, f"{{a}}.plus_months({literal('Int', m)})", lambda a: months(a, m)), seen, lambda: s.one("Time", d, "{a}.date()", lambda a: there(a, "UTC").date())])()
    def time(s, d):
        n = s.r.choice([1, -3600, 86400 * 180])
        def made():
            # Long ago, the clocks of a place had minutes of their own, and in the far future nobody knows.
            (t, tf), (z, zf) = s.e("TimeOfDay", d), s.e("Zone", d); a = s.r.choice([0, 1, -1])
            return f"r.d.plus_days({literal('Int', a)}).at({t}, {z})", lambda x: moment(x["d"] + timedelta(a), tf(x), zf(x))
        return s.r.choice([made, made, lambda: s.one("Time", d, f"{{a}}.plus_seconds({literal('Int', n)})", lambda a: a + n), lambda: s.one("Time", d, "{a}.plus_days(1)", lambda a: a + 86400)])()
    def clock(s, d):
        n = s.r.choice([1, -1, 90, 1440, -3000])
        def seen():
            (a, af), (z, zf) = s.e("Time", d), s.e("Zone", d)
            return f"{a}.time_in({z})", lambda x: seconds(there(af(x), zf(x)))
        return s.r.choice([seen, lambda: s.one("TimeOfDay", d, f"{{a}}.plus_minutes({literal('Int', n)})", lambda a: (a + n * 60) % 86400), lambda: s.one("Time", d, "{a}.time()", lambda a: a % 86400)])()
    def optional(s, t, d):
        r, of = s.r, t[:-1]; n = r.randrange(3)
        ways = [lambda: s.leaf(t)]
        if of in ("Int", "Text"):
            ways += [lambda: s.one(f"[{of}]", d, "{a}.first()", lambda a: a[0] if a else None), lambda: s.one(f"[{of}]", d, "{a}.last()", lambda a: a[-1] if a else None), lambda: s.one(f"[{of}]", d, f"{{a}}.get({n})", lambda a: a[n] if n < len(a) else None),
                     lambda: s.one(f"[{of}]", d, "{a}.min()", lambda a: min(a, default=None)), lambda: s.one(f"[{of}]", d, "{a}.max()", lambda a: max(a, default=None))]
        if of == "Int":
            ways += [lambda: s.over("Int", d, "({a} / {b})", lambda a, b: cut(a, b)[0]), lambda: s.over("Int", d, "({a} % {b})", lambda a, b: cut(a, b)[1]), lambda: s.one("Text", d, "{a}.to_int()", number), lambda: s.table(d)]
        if of == "Float": ways += [lambda: s.over("Float", d, "({a} / {b})", lambda a, b: None if b == 0 else real(a / b))]
        if of == "Decimal<2>": ways += [lambda: s.over("Decimal<2>", d, "{a}.divide({b}, 2)", lambda a, b: None if b == 0 else exact(lambda: rounded(a / b, 2)))]
        if of == "Decimal<4>": ways = [lambda: s.leaf(t)]
        return r.choice(ways[1:] or ways)()
    def table(s, d):
        """A lookup table, where the last value for a key counts."""
        (l, lf), n, (k, kf) = s.e("[Text]", d), s.name(), s.e("Text", d)
        return f"{{{n}: {n}.len() for {n} in {l}}}.get({k})", lambda x: {v: len(v) for v in lf(x)}.get(kf(x))
    def list(s, t, d):
        r, of = s.r, t[1:-1]; n = r.randrange(4)
        def made():
            start = r.choice(["Int", "Text"]); l, lf = s.e(f"[{start}]", d)
            v, (a, af), (c, cf), (o, by) = s.with_name(start, lambda: (s.e(of, d - 1), s.e("Bool", d - 1), s.e(r.choice(["Int", "Text"]), d - 1)))
            when, down, order = r.random() < .5, r.random() < .5, r.random() < .5
            def does(x):
                rows = [y for i in lf(x) if not when or cf(y := {**x, v: i})] if when else [{**x, v: i} for i in lf(x)]
                return [af(y) for y in (sorted(rows, key=by, reverse=down) if order and not down else flipped(rows, by) if order else rows)]
            return f"[{a} for {v} in {l}{f' if {c}' * when}{(f' order {o}' + ' desc' * down) * order}]", does
        def of_values():
            all = [s.e(of, d - 1) for _ in range(r.randint(1, 3))]
            return f"[{', '.join(a for a, _ in all)}]", lambda x: [f(x) for _, f in all]
        def less():
            (l, lf), (v, vf) = s.e(t, d), s.e(of, d)
            return f"{l}.without({v})", lambda x: (lambda l, v: [i for i in l if i != v])(lf(x), vf(x))
        ways = [made, made, of_values, less, lambda: s.one(t, d, f"{{a}}.take({n})", lambda a: a[:n]), lambda: s.two(t, d, "{a}.concat({b})", lambda a, b: a + b)]
        if of == "Text": ways += [lambda: s.one("Text", d, '{a}.split(",")', lambda a: a.split(",")), lambda: s.keys(d)]
        return r.choice(ways)()
    def keys(s, d):
        """These keep the order in which they came first."""
        (l, lf), n = s.e("[Text]", d), s.name()
        return f"{{{n}: 1 for {n} in {l}}}.keys()", lambda x: list(dict.fromkeys(lf(x)))

def unsure(): raise Unsure
def flipped(rows, by):
    """From high to low, and what is the same stays as it was."""
    return sorted(rows, key=by, reverse=True)
def number(t): return int(t) if re.fullmatch(r"-?[0-9]+", t) else None if not re.search(r"[0-9]", t) or "." in t or "-" in t[1:] else unsure()
def iso(at): return datetime.fromtimestamp(at, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
def shown(t, v):
    """A value in a text."""
    return {"TimeOfDay": lambda: clock(v), "Date": v.isoformat if t == "Date" else None, "Decimal<2>": lambda: str(rounded(v, 2))}.get(t, lambda: str(v))()
SIGNS = {"<": lambda a, b: a < b, "<=": lambda a, b: a <= b, ">": lambda a, b: a > b, ">=": lambda a, b: a >= b, "==": lambda a, b: a == b, "!=": lambda a, b: a != b}
KINDS = ["Int", "Float", "Bool", "Text", "Decimal<2>", "Date", "Time", "TimeOfDay", "[Int]", "[Text]", "Int?", "Text?", "Float?", "Decimal<2>?", "Date?", "Color?"]
KINDS.remove("Decimal<2>?")

def sent(kind, v):
    """How JSON has it."""
    if v is None: return None
    if kind[-1] == "?": return sent(kind[:-1], v)
    if kind.startswith("Decimal"): return str(rounded(v, int(kind[8])))
    if kind == "Date": return v.isoformat()
    if kind == "TimeOfDay": return clock(v)
    return v
def fits(kind, want, got):
    if kind.rstrip("?") == "Float" and want is not None and got is not None: return float(got) == float(want)
    return type(got) is type(sent(kind, want)) and got == sent(kind, want)

class Asks:
    """Conditions, orders and totals in a query. `s.ours` is false where the rows are in MySQL: how texts are sorted there, and
    what is the same but for capitals, is up to that database. The argument is the row, with `me` for the one that the route has loaded."""
    def __init__(s, r, ours): s.r, s.ours, s.names = r, ours, 0
    def value(s, t):
        """Something to compare with, that is the same for all rows."""
        same = [c for c, (k, _, _) in COLS.items() if k == t]
        if same and (s.r.random() < .5 or t.startswith("Decimal") or t in ("Time", "Float")): c = s.r.choice(same); return f"p.{c}", lambda x: x["me"][c]
        v = COLS[next(c for c, (k, _, _) in COLS.items() if k == t)][2](s.r); return literal(t, v), lambda x: v
    def number(s, d):
        r = s.r; c = r.choice(["n", "k"])
        if d <= 0: return f".{c}", lambda x: x[c]
        (a, af), (b, bf), n = s.number(d - 1), s.number(d - 1), r.choice([2, 3, 7, -4])
        return r.choice([(f"({a} + {b})", lambda x: whole(af(x) + bf(x))), (f"({a} - {b})", lambda x: whole(af(x) - bf(x))), (f"({a} * {b})", lambda x: whole(af(x) * bf(x))), (f"({a} / {literal('Int', n)})", lambda x: cut(af(x), n)[0]),
                         (f"({a} % {literal('Int', n)})", lambda x: cut(af(x), n)[1]), (f"({a} / {b} ?? {n})", lambda x: n if (v := cut(af(x), bf(x))[0]) is None else v), (f"(.m ?? {b})", lambda x: bf(x) if x["m"] is None else x["m"]), (f"({a} + p.k)", lambda x: whole(af(x) + x["me"]["k"]))])
    def money(s):
        n = s.r.choice([2, -3])
        return s.r.choice([(".p", lambda x: x["p"]), (f"(.p * {literal('Int', n)})", lambda x: x["p"] * n), ("(.p * 1.055).round(2)", lambda x: rounded(x["p"] * D("1.055"), 2)), ("(.p + p.p)", lambda x: x["p"] + x["me"]["p"]), ("(.p * .n)", lambda x: x["p"] * x["n"])])
    def test(s, d):
        r = s.r
        if d > 0 and r.random() < .6:
            (a, af), (b, bf) = s.test(d - 1), s.test(d - 1)
            return r.choice([(f"({a} and {b})", lambda x: af(x) and bf(x)), (f"({a} or {b})", lambda x: af(x) or bf(x)), (f"not ({a})", lambda x: not af(x))])
        sign = r.choice(list(SIGNS)); same = r.choice(["==", "!="]); is_ = SIGNS[same]
        def compared(a, af, t):
            b, bf = s.value(t); return f"{a} {sign} {b}", lambda x: SIGNS[sign](af(x), bf(x))
        def missing():
            """A comparison with a column that can be empty. One with nothing in it is not less or more than anything."""
            c = r.choice(["m", "q", "e"]) ; t = COLS[c][0][:-1]
            if t == "Decimal<4>": return f".q {sign} 0.5", lambda x: SIGNS[sign](x["q"], D("0.5")) if x["q"] is not None else sign == "!="
            if t == "Date": b, bf = s.value("Date")
            else: b, bf = s.value("Int")
            return f".{c} {sign} {b}", lambda x: SIGNS[sign](x[c], bf(x)) if x[c] is not None else sign == "!="
        def empty():
            c = r.choice(["m", "g", "q", "h", "u", "e"]); return f".{c} {same} none", lambda x: is_(x[c], None)
        def optional():
            c = r.choice(["m", "u", "h", "e"]); return f".{c} {same} p.{c}", lambda x: is_(x[c], x["me"][c])
        def listed():
            t, c = r.choice([("Int", "n"), ("Text", "t"), ("Color", "c"), ("Date", "d")]); all = [s.value(t) for _ in range(r.randint(1, 3))]
            return f".{c} in [{', '.join(a for a, _ in all)}]", lambda x: x[c] in [f(x) for _, f in all]
        def part():
            w = r.choice(["a", "A", "É", "%", "_", "\\", "b", "", "ann"]); c = r.choice(["t", "t", "u"])
            return f".{c} contains {text(w)}", lambda x: x[c] is not None and w.lower() in x[c].lower()
        def in_lists():
            (v, vf), (w, wf) = s.value("Text"), s.value("Int"); s.names += 1; n = f"w{s.names}"
            return r.choice([(f"{v} in .ts", lambda x: vf(x) in x["ts"]), (f"{w} in .ns", lambda x: wf(x) in x["ns"]), (f".ns.has_any(p.ns)", lambda x: any(i in x["ns"] for i in x["me"]["ns"])), (".ts.has_all(p.ts)", lambda x: all(i in x["ts"] for i in x["me"]["ts"])),
                             (f"any({n} > {w} for {n} in .ns)", lambda x: any(i > wf(x) for i in x["ns"])), (f"all({n} != {v} for {n} in .ts)", lambda x: all(i != vf(x) for i in x["ts"]))])
        def words():
            s.names += 1; n = f"w{s.names}"; word, does = r.choice([("all", all), ("any", any)])
            return f"{word}(.n > {n} for {n} in p.ns)", lambda x: does([x["n"] > i for i in x["me"]["ns"]])
        def moments():
            z = r.choice(ZONES); v, vf = s.value("Date")
            if s.ours and r.random() < .5: return f'.at.date_in(zone("{z}")) {sign} {v}', lambda x: SIGNS[sign](there(x["at"], z).date(), vf(x))
            return f".at.date() {sign} {v}", lambda x: SIGNS[sign](there(x["at"], "UTC").date(), vf(x))
        a = s.number(2)
        ways = [lambda: compared(*a, "Int"), lambda: compared(*a, "Int"), lambda: compared(*s.money(), "Decimal<2>"), lambda: compared(".d", lambda x: x["d"], "Date"), lambda: compared(".o", lambda x: x["o"], "TimeOfDay"), lambda: compared(".at", lambda x: x["at"], "Time"), lambda: compared(".f", lambda x: x["f"], "Float"),
                missing, missing, empty, optional, optional, listed, words, moments, lambda: (".b", lambda x: x["b"]), lambda: (f".b {same} p.b", lambda x: is_(x["b"], x["me"]["b"])), lambda: (f".c {same} p.c", lambda x: is_(x["c"], x["me"]["c"])), lambda: (f".t {same} p.t", lambda x: is_(x["t"], x["me"]["t"]))]
        if s.ours: ways += [part, part, in_lists, in_lists, lambda: compared(".t", lambda x: x["t"], "Text")]
        return r.choice(ways)()
    def order(s):
        """`none` comes last, and first with `desc`."""
        by, parts = [], []
        for c in s.r.sample(["n", "k", "m", "f", "g", "p", "q", "b", "d", "e", "o", "at"] + ["t", "u"] * s.ours, s.r.randrange(3)):
            down = s.r.random() < .5; parts.append(f".{c}" + " desc" * down); by.append((c, down))
        def sort(rows):
            rows = sorted(rows, key=lambda x: x["id"])
            for c, down in reversed(by): rows = sorted(rows, key=lambda x: (x[c] is None, 0 if x[c] is None else x[c]), reverse=down)
            return rows
        return ", ".join([*parts, ".id"]), sort

def queries(r, table, n):
    """Routes with queries, and for each what it has to answer for a row that it has loaded."""
    # All rows are in the same part, only so that an index finds them.
    out = []
    head = lambda i, more="": f'route GET "/{table.lower()}/{i}/{{id: Id<{table}>}}" access public uses db.read{more} {{\n  let p = db.one({table} where .id == id)?\n  '
    for i in range(n):
        s = Asks(r, table == "Row"); (c, cf), (o, sort) = s.test(2), s.order(); kind = r.randrange(6)
        fit = lambda rows, me, cf=cf: [x for x in rows if cf({**x, "me": me})]
        if kind < 3:
            few, skip = r.choice([3, 1000, 1000]), r.choice([0, 0, 2])
            text = head(i) + f"return json([x.id for x in db.all({table} where .part == 1 and ({c}) order {o} limit {few}{f' offset {skip}' * (skip > 0)})])\n}}"
            out.append(("GET", text, lambda rows, me, fit=fit, sort=sort, few=few, skip=skip: [x["id"] for x in sort(fit(rows, me))][skip:skip + few], "ids"))
        elif kind == 3:
            a, af = s.number(1); m, mf = s.money()
            text = f"type T{table}{i} {{ n: Int, sum: Int, money: Decimal<2>, low: Int?, high: Date?, mean: Float? }}\n" + head(i) + f"let found = {table} where .part == 1 and ({c})\n  return json(T{table}{i} {{ n: db.count(found), sum: db.sum(found {a}), money: db.sum(found {m}), low: db.min(found .m), high: db.max(found .d), mean: db.avg(found .k) }})\n}}"
            def total(rows, me, fit=fit, af=af, mf=mf):
                xs = [{**x, "me": me} for x in fit(rows, me)]; ms = [x["m"] for x in xs if x["m"] is not None]
                return {"n": len(xs), "sum": whole(sum(map(af, xs))), "money": str(rounded(sum(map(mf, xs), D(0)), 2)), "low": min(ms, default=None), "high": max([x["d"] for x in xs]).isoformat() if xs else None, "mean": sum(x["k"] for x in xs) / len(xs) if xs else None}
            out.append(("GET", text, total, "total"))
        elif kind == 5:
            # Two queries load different columns of the same rows, and those are still the same rows.
            d, df = Asks(r, table == "Row").test(2)
            text = f"type W{table}{i} {{ rest: [Id<{table}>], some: Bool, every: Bool, ns: [Int] }}\n" + head(i) + f"let a = db.all({table} where .part == 1 and ({c}) order .id limit 1000)\n  let b = db.all({table} where .part == 1 and ({d}) order .id limit 1000)\n  return json(W{table}{i} {{ rest: [x.id for x in a.without(p)], some: a.has_any(b), every: a.has_all(b), ns: [x.n for x in b] }})\n}}"
            def whole_rows(rows, me, fit=fit, df=df):
                a = sorted(x["id"] for x in fit(rows, me)); b = sorted((x for x in rows if df({**x, "me": me})), key=lambda x: x["id"])
                return {"rest": [i for i in a if i != me["id"]], "some": any(x["id"] in a for x in b), "every": all(x["id"] in a for x in b), "ns": [x["n"] for x in b]}
            out.append(("GET", text, whole_rows, "rows"))
        else:
            by = r.choice(["c", "b", "k", "m"]); a, af = s.number(1); kinds = COLS[by][0]
            text = f"type G{table}{i} {{ by: {kinds}, n: Int, sum: Int, low: Int }}\n" + head(i) + f"return json(db.group({table} into G{table}{i} {{ by: .{by}, n: count(), sum: sum({a}), low: min(.n) }} where .part == 1 and ({c}) order .n desc, .low limit 1000))\n}}"
            def groups(rows, me, fit=fit, af=af, by=by):
                all = {}
                for x in fit(rows, me): all.setdefault(x[by], []).append({**x, "me": me})
                return [{"by": k, "n": len(xs), "sum": whole(sum(map(af, xs))), "low": min(x["n"] for x in xs)} for k, xs in all.items()]
            out.append(("GET", text, groups, "groups"))
    return out

def changes(r, table, n):
    """Routes that change rows, and what the rows are after that."""
    out = []
    for i in range(n):
        s = Asks(r, table == "Row"); c, cf = s.test(1); a, af = s.number(2); m, mf = s.money(); deletes = r.random() < .15
        start = f'route POST "/{table.lower()}/change/{i}/{{id: Id<{table}>}}" access public uses db.read, db.write {{\n  let p = db.one({table} where .id == id)?\n  return json('
        # Every column is worked out from what the row was before.
        does = f"db.delete({table} where .part == 1 and ({c}))" if deletes else f"db.update({table} where .part == 1 and ({c}) set .n = {a}, .p = {m if '.n' not in m else '.p'}, .m = p.m)"
        if "(.p * .n)" in m and not deletes: mf = lambda x: x["p"]
        def after(rows, me, cf=cf, af=af, mf=mf, deletes=deletes):
            hit = [x for x in rows if cf({**x, "me": me})]
            if deletes: return len(hit), [x for x in rows if x not in hit]
            new = {x["id"]: {**x, "n": af({**x, "me": me}), "p": mf({**x, "me": me}), "m": me["m"]} for x in hit}
            if any(abs(x["p"]) > 10**8 or abs(x["n"]) > 9 * 10**18 for x in new.values()): raise Unsure
            return len(hit), [new.get(x["id"], x) for x in rows]
        out.append((start + does + ")\n}", after))
    return out

BASE = """enum Color in any order { Red, Green, Blue }
settings { maria: SecretKey mysql: SecretKey }
database maria mysql settings.maria
database mysql mysql settings.mysql
"""
PEOPLE = """
table User { email: Email unique password: Password name: Text max 40 = "" }
table Note owned by owner { owner: Id<User> cascade title: Text max 40 n: Int index .owner }
route GET "/login" access public { return page("Sign in", <main>Sign in</main>) }
route POST "/register" access public form { email: Email, password: Secret min 10 } uses db.write, auth {
  let hash = password.hash(form.password)
  if let u = db.insert(User { email: form.email, password: hash }) { if auth.login(u.email, form.password) { return json(u.id) } }
  return bad_request("taken")
}
route POST "/login" access public form { email: Email, password: Secret } uses auth {
  if auth.login(form.email, form.password) { return json(1) }
  return bad_request("The email or password is wrong.")
}
route POST "/logout" access signed_in(user) uses auth { auth.logout() return json(user.id) }
route POST "/password" access signed_in(user) form { password: Secret min 10, stay: Bool } uses db.write, auth {
  let hash = password.hash(form.password)
  db.update(User where .id == user.id set .password = hash)
  if form.stay { if auth.login(user.email, form.password) { return json(2) } }
  return json(1)
}
route POST "/name" access signed_in(user) form { name: Text max 40 } uses db.write { return json(db.update(User where .id == user.id set .name = form.name)) }
route POST "/leave" access signed_in(user) uses db.write { return json(db.delete(User where .id == user.id)) }
type Me { id: Id<User>, email: Text, name: Text, notes: [Text] }
route GET "/me" access signed_in(user) uses db.read {
  return json(Me { id: user.id, email: user.email, name: user.name, notes: ["{n.id} {n.title} {n.n}" for n in db.all(Note for user order .id limit 1000)] })
}
route POST "/notes" access signed_in(user) form { title: Text max 40, n: Int min 0 max 99 } uses db.write { return json(db.insert(Note { owner: user.id, title: form.title, n: form.n }).id) }
route POST "/notes/{id: Id<Note>}/more" access signed_in(user) uses db.write { return json(db.update(Note for user where .id == id set .n = .n + 1)) }
route POST "/notes/{id: Id<Note>}/delete" access signed_in(user) uses db.write { return json(db.delete(Note for user where .id == id)) }
"""

def people(r, port, steps):
    """People who do things in a random order. Here is what each session, account and note has to be."""
    accounts, sessions, notes, gone, wrong, next_ip = {}, {}, {}, set(), [], 0
    def go(method, path, form=None, who=None):
        nonlocal next_ip; next_ip += 1
        return ask(port, method, path, form, who, headers={"Accept": "application/json", "X-Forwarded-For": f"10.{next_ip >> 16 & 255}.{next_ip >> 8 & 255}.{next_ip & 255}"})
    def expect(what, answer, status, value=None):
        s, text, _ = answer
        if s != status or value is not None and json.loads(text) != value: wrong.append(f"{what}: {s} {text[:200]}, and not {status} {value}")
        return s == status
    def end(user): [sessions.__setitem__(c, None) for c, u in sessions.items() if u == user]
    tries, passwords = {}, ["correct horse", "battery staple", "paper clip 12", "ÉÉÉÉÉÉÉÉÉÉ"]
    for step in range(steps):
        if wrong: break
        # Most of what people do is in a session that goes on, and now and then someone tries one that has ended.
        going = [c for c, u in sessions.items() if u is not None]
        cookie = r.choice(going) if going and r.random() < .75 else r.choice([*sessions, None, "x" * 43]) if sessions else None
        me, does = sessions.get(cookie), r.choice(["register", "login", "login", "logout", "password", "name", "me", "me", "me", "add", "add", "more", "more", "delete", "leave", "swap"])
        if does == "leave" and r.random() < .6: does = "me"
        email = r.choice(["ann", "bob", "cem", "dee", "eva"]) + "@example.com"; typed = r.choice([email, email.upper()]); secret = r.choice(passwords)
        user = next((u for u, a in accounts.items() if a["email"] == email), None); what = f"step {step}, {does} of {email} as {me}"
        if does == "register":
            a = go("POST", "/register", {"email": typed, "password": secret})
            if user: expect(what, a, 400)
            elif expect(what, a, 200):
                u = json.loads(a[1])
                if u in accounts or u in gone: wrong.append(f"{what}: the id {u} was there before")
                accounts[u] = {"email": email, "password": secret, "name": ""}; sessions[token(a[2])] = u
        elif does in ("login", "swap"):
            # With `swap`, someone who is signed in signs in as somebody else in the same browser.
            old = cookie if does == "swap" else None
            if tries.get(email, 0) > 6: continue
            right = user and accounts[user]["password"] == secret; tries[email] = 0 if right else tries.get(email, 0) + 1
            a = go("POST", "/login", {"email": typed, "password": secret}, old)
            if expect(what, a, 200 if right else 400) and right:
                new = token(a[2])
                if new in sessions: wrong.append(f"{what}: the session is one that was there already")
                if old in sessions: sessions[old] = None
                sessions[new] = user
        elif me is None: expect(what, go("POST" if does != "me" else "GET", {"password": "/password", "add": "/notes", "more": "/notes/1/more", "delete": "/notes/1/delete"}.get(does, "/" + does), None if does == "me" else {}, cookie), 401)
        elif does == "logout": expect(what, go("POST", "/logout", {}, cookie), 200, me); sessions[cookie] = None
        elif does == "password":
            stay = r.random() < .5; a = go("POST", "/password", {"password": secret, **({"stay": "on"} if stay else {})}, cookie)
            if expect(what, a, 200, 1 + stay): accounts[me]["password"] = secret; end(me); sessions |= {token(a[2]): me} if stay else {}
        elif does == "name": n = r.choice(WORDS); expect(what, go("POST", "/name", {"name": n}, cookie), 200, 1); accounts[me]["name"] = n
        elif does == "me":
            a = accounts[me]; s, text, _ = go("GET", "/me", who=cookie)
            want = {"id": me, "email": a["email"], "name": a["name"], "notes": [f"{i} {n['title']} {n['n']}" for i, n in sorted(notes.items()) if n["owner"] == me]}
            if s != 200 or json.loads(text) != want: wrong.append(f"{what}: {s} {text}, and not {want}")
        elif does == "add":
            t, n = r.choice(WORDS), r.randrange(100); a = go("POST", "/notes", {"title": t, "n": n}, cookie)
            if expect(what, a, 200): notes[json.loads(a[1])] = {"owner": me, "title": t, "n": n}
        elif does in ("more", "delete"):
            id = r.choice([*notes, 999_999]); mine = id in notes and notes[id]["owner"] == me
            expect(f"{what} on note {id}", go("POST", f"/notes/{id}/{does}", {}, cookie), 200, int(mine))
            if mine and does == "more": notes[id]["n"] += 1
            if mine and does == "delete": del notes[id]
        elif does == "leave":
            expect(what, go("POST", "/leave", {}, cookie), 200, 1); end(me); gone.add(me); accounts.pop(me)
            for i in [i for i, n in notes.items() if n["owner"] == me]: del notes[i]
    # At the end, each cookie that ever was is what the model says.
    for c, u in sessions.items():
        s, text, _ = go("GET", "/me", who=c)
        if s != (200 if u else 401) or u and json.loads(text)["id"] != u: wrong.append(f"a session of {u} at the end: {s} {text[:200]}")
    return wrong

def program(r, calcs=260, asks=60, writes=12):
    """The text of one, and what has to come out."""
    inputs, takes = [c for c in COLS if c != "at"], []
    for c in inputs:
        k = COLS[c][0]; of = k.strip("[]?"); takes.append(f"{c}: [{of}{LIMITS[of]}] max 9" if k[0] == "[" else f"{c}: {of}{'?' * (k[-1] == '?')}{LIMITS.get(of, '')}")
    parts = [BASE, f"type Given {{ {', '.join(takes)} }}"]
    columns = " ".join(f"{c}: {k}" for c, (k, _, _) in COLS.items())
    for t, which in TABLES.items():
        parts.append(f"table {t}{f' existing {chr(34)}rows{chr(34)} in ' + {'mariadb': 'maria', 'mysql': 'mysql'}[which] if which else ''} {{ part: Int = 1 {columns} index .part }}")
        parts.append(f'route POST "/{t.lower()}" access public body Given uses db.write {{ return json(db.insert({t} {{ {", ".join(f"{c}: body.{c}" for c in inputs)}, at: body.d.at(body.o, body.z) }}).id) }}')
    calculated = []
    for i in range(calcs):
        t = r.choice(KINDS); s = Calc(r); e, f = s.e(t, r.randint(1, 4))
        calculated.append((t, e, f)); parts.append(f"fn c{i}(r: Row) -> {t} {{ return {e} }}\ntype C{i} {{ v: {t} }}\nroute GET \"/c/{i}/{{id: Id<Row>}}\" access public uses db.read {{ let r = db.one(Row where .id == id)? return json(C{i} {{ v: c{i}(r) }}) }}")
    asked = {t: queries(r, t, asks if t == "Row" else asks // 2) for t in TABLES}
    changed = {t: changes(r, t, writes if t == "Row" else writes // 2) for t in TABLES}
    parts += [q[1] for t in TABLES for q in asked[t]] + [q[0] for t in TABLES for q in changed[t]] + [PEOPLE]
    return parts, calculated, asked, changed

def rows(r, n):
    out = []
    for i in range(n):
        x = {c: make(r) for c, (_, _, make) in COLS.items() if make}
        out.append({**x, "id": i + 1, "at": moment(x["d"], x["o"], x["z"])})
    return out

def refused(dir):
    a = run(["oplang", "check", "--json", dir], env=ENV)
    return json.loads(a.stdout)["problems"]

# Changes that nothing was compared for.
left_out = [0]
# Calculations of which the guide does not say what comes out test nothing. There are always a few: how many of all, and how many may be.
no_result, calculations, FEW = [0], [0], 0.03
def compare(seed, name="results"):
    """Builds one program, asks for everything in it, and gives how much that was and what is wrong."""
    r, dir = random.Random(seed), f"{HOME}/{name}"; parts, calculated, asked, changed = program(r)
    os.makedirs(dir, exist_ok=True); text = "\n".join(parts)
    with open(f"{dir}/a.opl", "w") as f: f.write(text)
    kept = os.environ.get("KEEP") and os.path.exists(f"/t/results/{name}")  # While working on this file: the same program again.
    if not kept and (problems := refused(dir)):
        lines = text.split("\n")
        return 0, [f"Refused, {p['code']}: {p['message']}\n    {lines[p['start']['line'] - 1][:700]}" for p in problems]
    light = {"CARGO_PROFILE_RELEASE_LTO": "off", "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_OPT_LEVEL": "0", "CARGO_TARGET_DIR": "/t/results"}
    built = None if kept else run(["oplang", "build", dir, "-o", f"/t/results/{name}"], env={**ENV, **light})
    if built and built.returncode: return 0, ["It did not build: " + built.stderr[-3000:]]
    database(name)
    make = ", ".join(f"`{c}` {k}{' character set utf8mb4' * k.startswith('varchar')}{'' if o[-1] == '?' else ' not null'}" for c, (o, k, _) in COLS.items())
    for which in ("mariadb", "mysql"): mysql(which, None, f"drop database if exists {name}; create database {name}; use {name}; create table `rows` (id bigint primary key auto_increment, part bigint not null default 1, {make}, index (part));")
    env = {f"APP_{n}": f"mysql://root:test@127.0.0.1:{p}/{name}?send-password=yes" for n, p in (("MARIA", 19441), ("MYSQL", 19442))}
    if (m := run([f"/t/results/{name}", "migrate"], env={**os.environ, **env, "DATABASE_URL": f"postgres://postgres:test@127.0.0.1:19438/{name}"})).returncode: return 0, ["migrate: " + (m.stdout + m.stderr)[-2000:]]
    server = Server(f"/t/results/{name}", db=name, OP_PROXIES=1, **env)
    if server.p.poll() is not None: server.stopped = True; return 0, ["The server ended: " + server.said()[-1500:]]
    get = lambda path, method="GET": ask(server.port, method, path, headers={"Accept": "application/json"}, **({"form": {}} if method == "POST" else {}))
    tried, wrong = 0, []
    try:
        given = rows(r, 24)
        for t in TABLES:
            for x in given:
                a = ask(server.port, "POST", f"/{t.lower()}", js={c: sent(COLS[c][0], x[c]) for c in COLS if c != "at"}, headers={"Accept": "application/json"})
                if (a[0], a[1]) != (200, str(x["id"])): return tried, [f"adding to {t}: {a[:2]}\n{x}"]
        for i, (t, e, f) in enumerate(calculated):
            for x in given[:10]:
                calculations[0] += 1
                try: want = f(x)
                except Unsure: no_result[0] += 1; continue
                except Ends: want = Ends
                s, text, _ = get(f"/c/{i}/{x['id']}"); tried += 1
                got = json.loads(text).get("v") if s == 200 else Ends if s == 500 else s
                if not (got is want is Ends or Ends not in (got, want) and s == 200 and fits(t, want, got)):
                    wrong.append(f"{e}\n    is {got}, and not {want} ({t}), with {x}"); break
        for t in TABLES:
            for i, (_, q, f, what) in enumerate(asked[t]):
                for me in given[:4]:
                    try: want = f(given, me)
                    except Ends: want = Ends
                    s, text, _ = get(f"/{t.lower()}/{i}/{me['id']}"); tried += 1
                    got = json.loads(text) if s == 200 else s
                    if what == "groups" and s == 200 and want is not Ends:
                        # Which of two groups comes first when both are the same is not said.
                        key = lambda g: (-g["n"], g["low"], str(g.get("by"))); got = [{"by": None, **g} for g in got]
                        want = sorted(want, key=key)
                        if [(g["n"], g["low"]) for g in got] == [(g["n"], g["low"]) for g in want]: got = sorted(got, key=key)
                    if what == "total" and s == 200: got = {**dict.fromkeys(["low", "high", "mean"]), **got}; close(got, want)
                    if want is Ends and s in (400, 500): continue
                    if got != want: wrong.append(f"{q}\n    is {got}, and not {want}, with p = {me} in\n" + "\n".join(f"      {x}" for x in given)); break
            now = given
            for i, (q, f) in enumerate(changed[t]):
                me = r.choice(now) if now else None
                # Whatever takes the last row leaves nothing for those after it.
                if not me: left_out[0] += len(changed[t]) - i; break
                try: n, after = f(now, me)
                except Unsure: left_out[0] += 1; continue
                # Then all of it is undone.
                except Ends: n, after = Ends, now
                s, text, _ = get(f"/{t.lower()}/change/{i}/{me['id']}", "POST"); tried += 1
                columns = "id, n, p, m"; ask_for = f"select {columns} from `rows` order by id;"
                there_ = server.sql(f'select {columns} from "{table_of(server)}" order by id').replace("|", "\t") if t == "Row" else mysql(TABLES[t], name, ask_for).replace("NULL", "")
                want = "\n".join(f"{x['id']}\t{x['n']}\t{rounded(x['p'], 2)}\t{'' if x['m'] is None else x['m']}" for x in after)
                if (s not in (400, 500) if n is Ends else (s, text) != (200, str(n))) or there_.strip() != want.strip(): wrong.append(f"{q}\n    answered {s} {text}, and not {n}, with p = {me}. There is\n{there_}\n    and not\n{want}"); break
                now = after
        steps = 400; tried += steps
        wrong += [f"People: {w}" for w in people(r, server.port, steps)]
    except (OSError, HTTPException) as e: wrong.append(f"No answer: {e!r}, ended with {until(lambda: server.p.poll(), 2)}\n{server.said()[-1500:]}")
    finally: server.stop()
    wrong += [f"The server: {t}" for t in server.trouble()]
    if wrong and "[error]" in server.said(): wrong[-1] += "\n" + "\n".join([l for l in server.said().split("\n") if "[error]" in l and "the handler panicked" not in l][-3:])
    return tried, wrong

def table_of(server): return server.sql("select table_name from information_schema.columns where table_schema = 'public' and column_name = 'big'")
def close(got, want):
    """An average may differ in its last digit, because a database adds up in another order."""
    if want is not Ends and got["mean"] is not None and want["mean"] is not None and abs(got["mean"] - want["mean"]) <= 1e-9 * max(1, abs(want["mean"])): got["mean"] = want["mean"]

if __name__ == "__main__":
    seconds_, seed = float((sys.argv + ["0"])[1]), (sys.argv + ["", "1"])[2]
    ready(); tried, wrong, n, end, one = 0, [], 0, time.time() + seconds_, "-" in seed
    while n == 0 or time.time() < end and not wrong and not one:
        at = seed if one else f"{seed}-{n}"
        try: more, wrong = compare(at)
        except Exception as e: raise RuntimeError(f"This happened with seed {at}") from e
        tried, n, wrong = tried + more, n + 1, [f"{at}: {w}" for w in wrong]
    for w in wrong[:int(os.environ.get("MOST", 3))]: print("FAIL", w, "\n")
    print(f"{tried} results in {n} random programs (seed {seed}): " + (f"{len(wrong)} are wrong" if wrong else "all fine") + f", without {no_result[0]} of {calculations[0]} calculations" * bool(no_result[0]) + f", without {left_out[0]} changes" * bool(left_out[0]) + " that cannot be compared" * bool(no_result[0] or left_out[0]))
    # What cannot be compared is not tested, and the count of results does not show that.
    if too_many := no_result[0] > FEW * calculations[0]: print(f"FAIL {no_result[0]} of {calculations[0]} calculations cannot be compared, and that is more than {FEW:.0%}")
    sys.exit(bool(wrong) or too_many)
