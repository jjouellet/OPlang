"""Random programs that are right by the rules of GUIDE.md. The compiler has to accept
each of them, Rust has to accept what the compiler makes of it, and Postgres its tables
and queries. The same goes for every good program in this project. Before that, planted
mistakes prove that all of this would be noticed. No program is run, tests/live.py does that.

  ./test                           10 seconds of this, always with the same programs
  ./test random [seconds] [seed]   only this, with new programs each time

What is new in the language belongs in `Writer` too."""
import glob, json, os, random, re, shlex, shutil, subprocess, sys, time
from multiprocessing import Pool

ENV = {"PGHOST": "127.0.0.1", "PGPORT": "19438", "PGUSER": "postgres", "PGPASSWORD": "test", "CARGO_TARGET_DIR": "/t/random", **os.environ}
HOME, WORKERS = "/tmp/random", 8

# ---- writing programs ----
HEAD = r"""enum Color { Red, Green, Blue }
type Line { name: Text price: Decimal<2> as "the price" tags: [Text] note: Text? as "note\"s" color: Color day: Date? lang: Language? }
type Saved { sku: Text max 20 price: Decimal<2> count: Int? }
type Deep { kind: Color some: Saved more: Saved? langs: [Language] min 1 max 9 day: Date? min_: Int min 0 }
type Find { q: Text? max 9, n: Int? min -9 max 1_000_000, day: Date?, tags: [Text max 9] max 9, kinds: [Color] max 3 }
table Item {
  name: Text max 90 note: Text? max 900 n: Int m: Int? f: Float g: Float? price: Decimal<2> rate: Decimal<4>? day: Date due: Date? at: Time seen: Time?
  open: TimeOfDay shut: TimeOfDay? zone: Zone kind: Color other: Color? flag: Bool mail: Email link: Id<Item>?
  tags: [Text] max 99 more: [Text] max 99 colors: [Color] max 9 nums: [Int] max 99 prices: [Decimal<2>] max 99 days: [Date] max 99 lines: [Saved] max 99 one: Saved?
  lang: Language spoken: Language? langs: [Language] max 99 deep: Deep deeper: Deep?
}
table Part { name: Text unique note: Text? price: Decimal<2> kind: Color = Color.Red days: [Date] = [] lines: [Saved] = [] zone: Zone? at: Time = now lang: Language = language("pt-PT") }
table Kept { title: Text max 900 file: File more: File? index .title }
table User { email: Email unique password: Password nick: Text max 90 = "" admin: Bool = false }
table Mine owned by who { who: Id<User> cascade name: Text max 900 n: Int item: Id<Item>? index .who, .n read by everyone where .n > 5 and .item == none read by Given.person change .name, .n by Given.person where .all or .until > time.now() }
table Given owned by mine { mine: Id<Mine> cascade person: Id<User> cascade all: Bool = false until: Time = now unique .mine, .person read, delete by .person }
table Word owned by mine { mine: Id<Mine> cascade by: Id<User>? text: Text max 900 n: Int = 0 read, change .text, .n, add, delete by .mine read by .by read by signed_in where .n in [1, 2] }
table Team owned by nobody { who: Id<User> cascade boss: Id<User>? n: Int unique .who, .n index .boss }
table Letter { sender: Id<User> cascade to: Id<User> cascade text: Text max 900 read, add, delete by .sender read by .to }
service hub settings.hub_url { "authorization": "Bearer {settings.link_key}", "x-n": "{settings.size} of {settings.shop}", "x-key": basic("{settings.job_key}:") }
service near "http://localhost:8080/api/"
type Group { kind: Color other: Color? day: Date n: Int total: Int cost: Decimal<2> most: Decimal<4>? mean: Float? first: Date }
type Whole { n: Int total: Float low: Decimal<2>? late: Time? mean: Float? }
type PerWord { text: Text n: Int }
type PerWho { who: Id<User> n: Int }
settings {
  size: Int max 9 = 3 share: Float min 0 max 1 = 0.5 shop: Text max 90 = "x" fee: Decimal<2> = -1.5 since: Date = date("2026-01-31") noon: TimeOfDay = time_of_day("12:00")
  hub_url: Text = "https://example.com/v1" home: Zone = zone("UTC") speaks: Language = language("nl") main: Color = Color.Blue open: Bool = false mail: Email last: Date? motto: Text? max 9 link_key: SecretKey job_key: SecretKey min 32
}
route GET "/find" access public query Find { return json(query.q) }
route GET "/docs/{path: [Text]}" access public { return json(path) }
route GET "/docs/{n: Int min -5 max 9_999}" access public { return json(n) }
fn error_page(status: Int, message: Text) -> Reply { return page("{status}", <p>{if message.matches("[A-Z].*") { message } else { "x" }}</p>) }"""
COLUMNS = {"name": "Text", "note": "Text?", "n": "Int", "m": "Int?", "f": "Float", "g": "Float?", "price": "Decimal<2>", "rate": "Decimal<4>?", "day": "Date", "due": "Date?",
           "at": "Time", "seen": "Time?", "open": "TimeOfDay", "shut": "TimeOfDay?", "zone": "Zone", "kind": "Color", "other": "Color?", "flag": "Bool",
           "tags": "[Text]", "more": "[Text]", "colors": "[Color]", "nums": "[Int]", "prices": "[Decimal<2>]", "days": "[Date]",
           "lang": "Language", "spoken": "Language?", "langs": "[Language]"}
LINE = {"name": "Text", "price": "Decimal<2>", "tags": "[Text]", "note": "Text?", "color": "Color", "day": "Date?", "lang": "Language?"}
INPUTS = {"a": "Int min 0 max 9_999", "b": "Text max 90", "c": "Decimal<2> min -1.5 max 99", "d": "Date", "e": "Zone", "f": "[Color] max 3", "g": "[Text max 9] max 9", "h": "Text? max 9",
          "i": "Color?", "j": "TimeOfDay", "k": "Decimal<4> min 0 max 1", "l": "Id<Item>", "m": "[Id<Item>] max 9", "o": "Email", "p": "Bool", "q": "[Email] max 9", "r": "Email?",
          "s": "Language", "t": "[Language] max 9"}
SETTINGS = {"size": "Int", "share": "Float", "shop": "Text", "fee": "Decimal<2>", "since": "Date", "noon": "TimeOfDay", "home": "Zone", "speaks": "Language", "main": "Color", "open": "Bool", "mail": "Email", "last": "Date?", "motto": "Text?"}
BASE = ["Int", "Float", "Bool", "Text", "Decimal<2>", "Decimal<4>", "Date", "Time", "TimeOfDay", "Zone", "Language", "Color"]
KEYS = ["Int", "Text", "Bool", "Date", "Time", "TimeOfDay", "Zone", "Language", "Color", "Decimal<2>"]
ORDERED = ["Int", "Float", "Text", "Decimal<2>", "Date", "Time", "TimeOfDay"]
TYPES = BASE + ["[Int]", "[Text]", "[Color]", "[Decimal<2>]", "Line", "[Line]", "[[Int]]", "Map<Text, Int>", "Map<Date, [Text]>", "Map<Color, [Line]>", "Int?", "Text?", "Date?", "Line?", "[Int]?"]
# The shortest way to write a value of each type.
PATTERNS = ['"a"', '"""\\d+"""', '"""(?i)[a-z_]{2,9}\\b"""', '"^(a|b)*$"', '"""(\\w+)\\s(\\w+)?"""', '"[A-Z]\\{3\\}(-)"', '"""(é|"){1,3}"""']
# Languages and emoji are written with some characters that nobody sees.
ENDS = ["", " é", "&", " \U0001f469\u200d\U0001f4bb \u2764\ufe0f"]
PLAIN = {"Int": ["0", "1", "7", "1_000", "(-3)"], "Float": ["0.5", "2.0", "(-1.25)"], "Bool": ["true", "false"], "Text": ['"a"', '""', '"x {1 + 1} y"', '"\\{é\\}"', '"""a {b} "c" \\n"""', '"""\n    a\n      é\n  """'],
         "Decimal<2>": ["1.to_decimal(2)", "2.5.to_decimal(2)"], "Decimal<4>": ["1.to_decimal(4)", "0.0625.to_decimal(4)"], "Date": ['date("2026-01-31")', 'date("2024-02-29")'],
         "TimeOfDay": ['time_of_day("14:30")', 'time_of_day("23:59:59")'], "Zone": ['zone("UTC")', 'zone("Asia/Tokyo")'], "Language": ['language("nl")', 'language("zh-TW")'], "Color": ["Color.Red", "Color.Blue"], "Time": ['date("2026-03-01").start()']}

def is_list(t): return t[0] == "[" and t[-1] == "]"
def is_map(t): return t.startswith("Map<") and t[-1] == ">"
def is_optional(t): return t[-1] == "?"

class Writer:
    """Each method gives a piece of a program. `d` is how much deeper it may go, and `known`
    says that its place already tells the type, so that `[]`, `{}` and `none` are fine there."""
    def __init__(s, r):
        s.r, s.names, s.functions = r, 0, []
        s.scope = [(f"settings.{n}", t) for n, t in SETTINGS.items()] if r.random() < .5 else []  # every name that can be used here, with its type
    def name(s):
        s.names += 1
        return f"v{s.names}"
    def pick(s, *ways): return s.r.choice(ways)()
    def having(s, t): return [n for n, u in s.scope if u == t]
    def mails(s, t): return s.having(t.replace("Text", "Email")) if "Text" in t else []  # an Email is a Text as well
    def within(s, new, write):
        s.scope += new
        out = write()
        del s.scope[-len(new):]
        return out

    # An expression of the type t.
    def e(s, t, d, known=False):
        if d <= 0 or s.r.random() < .12: return s.short(t, known)
        d -= 1
        if s.r.random() < .25: return s.any(t, d)
        if is_optional(t): return s.optional(t[:-1], d, known)
        if is_list(t): return s.list(t, d)
        if is_map(t): return s.map(t, d)
        if t.startswith("Decimal"): return s.decimal(t, d)
        if t in ("Color", "Bool", "Zone", "Language") and s.r.random() < .5: return s.any(t, d)
        return getattr(s, t.lower())(d)
    def short(s, t, known):
        r, names = s.r, s.having(t) + (s.mails(t) if known else [])
        if names and r.random() < .7: return r.choice(names)
        if is_optional(t): return "none" if known and r.random() < .5 else f"[{s.short(t[:-1], False)}].first()"
        if is_list(t): return "[]" if known and r.random() < .4 else f"[{s.short(t[1:-1], False)}]"
        if is_map(t):
            k, v = t[4:-1].split(", ", 1)
            return "{}" if known and r.random() < .4 else f"{{{s.short(k, False)}: {s.short(v, False)}}}"
        return s.line(0) if t == "Line" else r.choice(PLAIN[t])
    # Ways that work for every type.
    def any(s, t, d):
        r = s.r
        ways = [lambda: f"(if {s.condition(d)} {{ {s.e(t, d)} }} else {{ {s.e(t, d)} }})", lambda: f"(match {s.e('Color', d)} {{ Color.Red => {s.e(t, d)}, else => {s.e(t, d)} }})",
                lambda: f"(if {s.condition(d)} {{ {s.e(t, d)} }} else if {s.condition(d)} {{ {s.e(t, d)} }} else {{ {s.e(t, d)} }})",
                lambda: f"(match {s.short('Color', False)} {{ Color.Red => {s.e(t, d)}, Color.Green => {s.e(t, d)} Color.Blue => {s.e(t, d)} }})"]
        if not is_optional(t):
            ways += [lambda: f"({s.e(t + '?', d)} ?? {s.e(t, d)})", lambda: f"({s.e(t + '?', d)} ?? {s.e(t + '?', d)} ?? {s.e(t, d)})", lambda: f"({s.e(f'[{t}]', d)}.get({s.e('Int', d)}) ?? {s.e(t, d)})"]
            if not is_list(t) and not is_map(t):
                k = r.choice(KEYS)
                ways.append(lambda: f"({s.e(f'Map<{k}, {t}>', d)}.get({s.e(k, d)}) ?? {s.e(t, d)})")
        # Next to a Text, an Email is one.
        ways += [lambda x=x: f"(if {s.condition(d)} {{ {x} }} else {{ {s.e(t, d)} }})" for x in s.mails(t)]
        if t == "Text": ways += [lambda x=x: f"({x} ?? {s.e(t, d)})" for x in s.having("Email?")]
        fields = [f for f, u in LINE.items() if u == t]
        if fields: ways.append(lambda: f"{r.choice(s.having('Line') or [f'({s.line(d)})'])}.{r.choice(fields)}")
        for name, takes in [f[:2] for f in s.functions if f[2] == t][-2:]:
            ways.append(lambda name=name, takes=takes: f"{name}({', '.join(s.e(u, d - 1, True) for u in takes)})")
        return r.choice(ways)()
    def condition(s, d): return s.pick(lambda: s.short("Bool", False), lambda: f"({s.bool(d)})", lambda: f"not ({s.bool(d)})")
    def line(s, d): return "Line { " + ", ".join(f"{n}: {s.e(t, d, True)}" for n, t in LINE.items() if not is_optional(t) or s.r.random() < .5) + " }"
    def two(s, t, d, signs): return f"({s.e(t, d)} {s.r.choice(signs)} {s.e(t, d)})"
    # What the compiler cannot know from reading, so that it could be zero.
    def unknown(s, t, d): return f"{s.e(t, d)}.{s.r.choice(['min', 'max'])}({s.e(t, d)})"
    def divided(s, t, d): return f"{s.e(t, d)} {s.r.choice('/%')} {s.unknown(t, d)}"
    # There is always a result with a number that is written out, and is not zero.
    def shared(s, t, d):
        by = s.r.choice({"Int": ["7", "(-2)", "-3", "(4 - 2 * 3)", "60 * 60"], "Float": ["0.5", "-2.0", "(1.5 - 0.25)"]}[t])
        return s.pick(lambda: f"({s.e(t, d)} {s.r.choice('/%')} {by})", lambda: f"({s.divided(t, d)} ?? {s.e(t, d)})")
    def int(s, d):
        return s.pick(lambda: s.shared("Int", d), lambda: s.two("Int", d, "+-*"), lambda: f"(if {s.condition(d)} {{ {s.e('Int', d)} }} else if {s.condition(d)} {{ {s.e('Int', d)} }} else {{ {s.e('Int', d)} }} + {s.e('Int', d)})", lambda: f"(-{s.e('Int', d)})", lambda: f"{s.e('Text', d)}.len()", lambda: f"{s.e('[' + s.r.choice(BASE) + ']', d)}.len()",
            lambda: f"{s.e('Float', d)}.round()", lambda: f"{s.e('Date', d)}.{s.r.choice(['year', 'month', 'day', 'weekday'])}()", lambda: f"{s.e('Date', d)}.days_until({s.e('Date', d)})",
            lambda: f"{s.e('Time', d)}.seconds_until({s.e('Time', d)})", lambda: f"{s.e('Time', d)}.{s.r.choice(['hour', 'minute'])}()", lambda: f"{s.e('TimeOfDay', d)}.{s.r.choice(['hour', 'minute'])}()",
            lambda: f"{s.e('TimeOfDay', d)}.minutes_until({s.e('TimeOfDay', d)})", lambda: f"{s.e('Int', d)}.{s.r.choice(['min', 'max'])}({s.e('Int', d)})", lambda: f"{s.e('[Int]', d)}.sum()",
            lambda: f"{s.e('Decimal<2>', d)}.round(0).to_int()", lambda: f"{s.e('Map<Text, Int>', d)}.len()")
    def float(s, d):
        return s.pick(lambda: s.two("Float", d, "+-*"), lambda: s.shared("Float", d), lambda: f"{s.e('Int', d)}.to_float()", lambda: f"{s.e('Decimal<2>', d)}.to_float()", lambda: f"{s.e('Float', d)}.max({s.e('Float', d)})", lambda: f"{s.e('[Float]', d)}.sum()")
    def decimal(s, t, d):
        n = t[8]
        return s.pick(lambda: s.two(t, d, "+-"), lambda: f"({s.e('Decimal<2>', d)} * {s.e('Decimal<4>', d)}).round({n})", lambda: f"({s.e(t, d)} * {s.e('Int', d)})", lambda: f"({s.e('Int', d)} * {s.e(t, d)})",
            lambda: f"({s.e(t, d)} * 1.055).round({n})", lambda: f"({s.e(t, d)} + 1.5)", lambda: f"(2 - {s.e(t, d)})", lambda: f"{s.e('Decimal<4>', d)}.round({n})", lambda: f"({s.e(t, d)}.divide({s.e('Decimal<4>', d)}, {n}) ?? {s.e(t, d)})",
            lambda: f"{s.e(t, d)}.divide({s.r.choice(['3', '-1.5', '0.25'])}, {n})", lambda: f"{s.e('Int', d)}.to_decimal({n})", lambda: f"{s.e('Float', d)}.to_decimal({n})", lambda: f"({s.e('Text', d)}.to_decimal({n}) ?? {s.e(t, d)})",
            lambda: f"{s.e(t, d)}.min({s.e(t, d)})", lambda: f"{s.e(f'[{t}]', d)}.sum()", lambda: f"(-{s.e(t, d)})")
    def bool(s, d):
        r = s.r
        t, u, k, same = r.choice(ORDERED), r.choice(BASE + ["[Int]", "[Text]", "[Color]", "Line", "[Line]", "Map<Text, Int>", "[[Int]]"]), r.choice(KEYS), r.choice(["==", "!="])
        return s.pick(lambda: s.two(t, d, ["<", "<=", ">", ">="]), lambda: s.two(u, d, ["==", "!="]), lambda: s.two(u, d, ["==", "!="]), lambda: s.two("Bool", d, ["and", "or"]), lambda: f"(not {s.e('Bool', d)})",
            lambda: f"({s.e(u + '?', d)} {same} {s.e(u, d)})", lambda: f"({s.e(u, d)} {same} {s.e(u + '?', d)})", lambda: f"({s.e(u + '?', d)} {same} none)", lambda: f"({s.e(f'[{u}]', d)} {same} [])",
            lambda: f"({s.e('Text', d)} contains {s.e('Text', d)})", lambda: f"({s.e(u, d)} in {s.e(f'[{u}]', d)})", lambda: f"({s.e(k, d)} in {s.e(f'Map<{k}, {t}>', d)})", lambda: s.made(r.choice(["all(", "any("]), lambda turns: s.condition(d) + turns, ")", d),
            lambda: f"{s.e(f'[{u}]', d)}.{r.choice(['has_any', 'has_all'])}({s.e(f'[{u}]', d, True)})", lambda: f"{s.e(u + '?', d)}.{r.choice(['is_some', 'is_none'])}()", lambda: f"{s.e(f'[{u}]', d)}.is_empty()",
            lambda: f"{s.e('Text', d)}.{r.choice(['starts_with', 'ends_with'])}({s.e('Text', d)})", lambda: f"{s.e('Text', d)}.matches({r.choice(PATTERNS)})", lambda: f"({s.e('Decimal<2>', d)} {r.choice(['<', '==', '>='])} {r.choice(['0', '1.5', '19.99', s.e('Decimal<4>', d)])})")
    def text(s, d):
        shown = s.r.choice(["Int", "Float", "Text", "Decimal<2>", "Date", "TimeOfDay", "Zone", "Language", "Color"])
        lang = lambda: s.e("Language", d)
        return s.pick(lambda: f'"{s.r.choice(["", "a ", "<b>"])}{{{s.e(shown, d)}}}{s.r.choice(ENDS)}"', lambda: f"{s.e('Text', d)}.{s.r.choice(['upper', 'lower', 'trim'])}()", lambda: f"{s.e('Text', d)}.first({s.e('Int', d)})",
            lambda: f"{s.e('Text', d)}.replace({s.e('Text', d)}, {s.e('Text', d)})", lambda: f"{s.e('[Text]', d)}.join({s.e('Text', d)})", lambda: f"{s.e('Date', d)}.{s.r.choice(['month_name', 'weekday_name'])}()",
            lambda: f"{s.e(s.r.choice(['Int', 'Decimal<2>', 'Decimal<4>']), d)}.with_commas()", lambda: f"{s.e('TimeOfDay', d)}.am_pm()", lambda: f"{s.e('Time', d)}.{s.r.choice(['iso', 'rfc2822'])}()",
            lambda: f"{s.e('Text', d)}.replace_matches({s.r.choice(PATTERNS)}, {s.e('Text', d)})", lambda: f"{lang()}.name()", lambda: f"{s.e('Date', d)}.{s.r.choice(['full', 'long', 'short', 'month_name', 'weekday_name'])}({lang()})",
            lambda: f"{s.e('TimeOfDay', d)}.short({lang()})", lambda: f"{s.e(s.r.choice(['Int', 'Decimal<2>', 'Decimal<4>']), d)}.format({lang()})",
            lambda: f"{s.e(s.r.choice(['Int', 'Decimal<2>', 'Decimal<4>']), d)}.money({s.r.choice([chr(34) + 'EUR' + chr(34), chr(34) + '{' + s.e('Text', d - 1) + '}' + chr(34)])}, {lang()})")
    def date(s, d):
        return s.pick(lambda: f"{s.e('Date', d)}.plus_{s.r.choice(['days', 'months'])}({s.e('Int', d)})", lambda: f"{s.e('Time', d)}.date_in({s.e('Zone', d)})", lambda: f"{s.e('Time', d)}.date()", lambda: f"({s.e('Text', d)}.to_date() ?? {s.e('Date', d)})")
    def time(s, d):
        return s.pick(lambda: f"{s.e('Date', d)}.at({s.e('TimeOfDay', d)}, {s.e('Zone', d)})", lambda: f"{s.e('Date', d)}.start()", lambda: f"{s.e('Time', d)}.plus_{s.r.choice(['days', 'seconds'])}({s.e('Int', d)})")
    def timeofday(s, d):
        return s.pick(lambda: f"{s.e('TimeOfDay', d)}.plus_minutes({s.e('Int', d)})", lambda: f"{s.e('Time', d)}.time_in({s.e('Zone', d)})", lambda: f"{s.e('Time', d)}.time()", lambda: f"({s.e('Text', d)}.to_time_of_day() ?? {s.e('TimeOfDay', d)})")
    def zone(s, d): return f"({s.e('Text', d)}.to_zone() ?? {s.e('Zone', d)})"
    def language(s, d): return f"({s.e('Text', d)}.to_language() ?? {s.e('Language', d)})"
    def color(s, d): return s.any("Color", d)
    def optional(s, t, d, known):
        ways = [lambda: f"{s.e(f'[{t}]', d)}.{s.r.choice(['first', 'last'])}()", lambda: f"{s.e(f'[{t}]', d)}.get({s.e('Int', d)})"]
        if known: ways.append(lambda: s.e(t, d))
        if t in BASE: ways.append(lambda: f"{s.e(f'Map<Text, {t}>', d)}.get({s.e('Text', d)})")
        if t in ORDERED: ways.append(lambda: f"{s.e(f'[{t}]', d)}.{s.r.choice(['min', 'max'])}()")
        if t in ("Int", "Float"): ways.append(lambda: f"({s.divided(t, d)})")
        if t.startswith("Decimal"): ways.append(lambda: f"{s.e(t, d)}.divide({s.unknown('Int', d)}, {t[8]})")
        read = {"Int": "to_int()", "Date": "to_date()", "TimeOfDay": "to_time_of_day()", "Zone": "to_zone()", "Language": "to_language()", "Decimal<2>": "to_decimal(2)"}.get(t)
        if t == "Text": ways.append(lambda: f"{s.e('Text', d)}.find({s.r.choice(PATTERNS)})")
        if t == "[Text]": ways += [lambda: f"{s.e('Text', d)}.groups({s.r.choice(PATTERNS[3:])})"] * 2
        if read: ways.append(lambda: f"{s.e('Text', d)}.{read}")
        return s.pick(*ways)
    def list(s, t, d):
        i = t[1:-1]
        ways = [lambda: "[" + ", ".join(s.e(i, d) for _ in range(s.r.choice([1, 2, 3]))) + "]", *[lambda: s.made("[", lambda turns: s.e(i, d) + turns + s.order(d), "]", d)] * 2,
                lambda: f"{s.e(t, d)}.concat({s.e(t, d, True)})", lambda: f"{s.e(t, d)}.take({s.e('Int', d)})", lambda: f"{s.e(t, d)}.without({s.e(i, d, True)})"]
        if i == "Text": ways += [lambda: f"{s.e('Text', d)}.split({s.e('Text', d)})", lambda: f"{s.e('Text', d)}.find_all({s.r.choice(PATTERNS)})"]
        if i == "Color": ways += [lambda: "Color.all()"] * 2
        if i == "Zone": ways.append(lambda: "time.zones()")
        if i in KEYS: ways.append(lambda: f"{s.e(f'Map<{i}, Int>', d)}.keys()")
        if i in BASE: ways.append(lambda: f"{s.e(f'Map<Text, {i}>', d)}.values()")
        return s.pick(*ways)
    def map(s, t, d):
        k, v = t[4:-1].split(", ", 1)
        # Keys that turn out to be the same are fine, only not if they are written out.
        names = s.having(k)
        ways = [lambda: f"{{{s.e(k, d)}: {s.e(v, d)}" + (f", {s.r.choice(names)}: {s.e(v, d)}" * s.r.randrange(3) if names else "") + "}", *[lambda: s.made("{", lambda turns: f"{s.e(k, d)}: {s.e(v, d)}{turns}", "}", d)] * 2]
        if is_list(v): ways += [lambda: s.made("[", lambda turns: f"{s.e(v[1:-1], d)}{turns}{s.order(d)} group {s.e(k, d)}", "]", d)] * 3
        return s.pick(*ways)
    # A list or a table made in place. `write` gets the loops, and puts them where they belong.
    def made(s, start, write, end, d):
        loops, new = s.loops(d, s.r.choice([1, 1, 1, 2, 3]))
        def inside():
            return start + write(f" {loops}" + (f" if {s.condition(d)}" if s.r.random() < .4 else "")) + end
        return s.within(new, inside)
    # `for a in b for c in d`, and the names that it gives.
    def loops(s, d, n=1):
        out, new, before = [], [], len(s.scope)
        for _ in range(n):
            k = s.r.random()
            if k < .15: names, over = [(s.name(), "Int")], f"range({s.e('Int', 0)}, {s.r.randrange(5)})"
            elif k < .35:
                names = [(s.name(), s.r.choice(KEYS)), (s.name(), s.r.choice(BASE))]
                over = s.e(f"Map<{names[0][1]}, {names[1][1]}>", d)
            else:
                lists = [(n, t) for n, t in s.scope if is_list(t) and "Id" not in t]
                over, t = s.r.choice(lists) if lists and s.r.random() < .6 else (None, f"[{s.r.choice(BASE + ['Line', '[Int]', '[Text]'])}]")
                over, names = over or s.e(t, d), [(s.name(), t[1:-1])]
            out.append(f"for {', '.join(n for n, _ in names)} in {over}")
            s.scope += names
            new += names
        del s.scope[before:]
        return " ".join(out), new
    def order(s, d):
        if s.r.random() < .5: return ""
        return " order " + ", ".join(s.e(s.r.choice(ORDERED + ["Bool", "Zone", "Int?", "Text?"]), d) + s.r.choice(["", " desc"]) for _ in range(s.r.choice([1, 1, 2])))

    # ---- queries
    def where(s, d):
        if d <= 0 or s.r.random() < .25: return s.test()
        same = s.r.choice(["==", "!="])
        return s.pick(lambda: f"({s.where(d - 1)} {s.r.choice(['and', 'or'])} {s.where(d - 1)})", lambda: f"(not {s.where(d - 1)})", s.test,
            lambda: f"({s.where(d - 1)} {same} {s.r.choice(['.flag', s.where(d - 1), s.short('Bool', False)])})")
    def column(s, *types): return "." + s.r.choice([n for n, t in COLUMNS.items() if t in types])
    # A calculation over columns that are never empty.
    def number(s, t, d):
        c, k = {"Int": ".n", "Float": ".f", "Decimal<2>": ".price"}[t], s.r.random()
        if d <= 0 or k < .4: return c
        if k < .5: return f"(-{s.number(t, d - 1)})"
        if t == "Decimal<2>": return s.r.choice([f"({c} * {s.e('Int', 0)})", f"({c} * 1.055).round(2)", f"({c} + {s.e(t, 1)})", f"({c} - 0.5)"])
        if k < .6:
            by = s.r.choice("/%") if t == "Int" else "/"
            return s.r.choice([f"({c} {by} {c} ?? {s.short(t, False)})", f"({c} {by} {s.unknown(t, 0)} ?? {c})", f"({c} {by} {'7' if t == 'Int' else '0.5'})"])
        return f"({c} {s.r.choice('+-*')} {s.r.choice([c, s.e(t, 1)])})"
    def test(s):
        r, d = s.r, 1
        n = r.choice([c for c in COLUMNS if not is_list(COLUMNS[c])])
        t, b = COLUMNS[n], COLUMNS[n].rstrip("?")
        l = r.choice([c for c in COLUMNS if is_list(COLUMNS[c])])
        i, num, same = COLUMNS[l][1:-1], r.choice(["Int", "Float", "Decimal<2>"]), r.choice(["==", "!="])
        sign = r.choice(["==", "!="] + (["<", "<=", ">", ">="] if b in ORDERED else []))
        ways = [lambda: f"(.{n} {sign} {s.e(b, d)})", lambda: f"({s.e(b, d)} {sign} .{n})", lambda: f"(.{n} {sign} {s.column(b, b + '?')})", lambda: f"(.{n} in {s.e(f'[{b}]', d)})", lambda: f"({s.e(i, d)} in .{l})",
                lambda: f".{l}.{r.choice(['has_any', 'has_all'])}({s.e(f'[{i}]', d)})", lambda: ".tags.has_any(.more)", lambda: f"({r.choice(['.name', '.note', '.mail'])} contains {s.e('Text', d)})",
                lambda: f"(.at.date_in({r.choice(['.zone', s.e('Zone', d)])}) {r.choice(['==', '<', '>='])} {r.choice(['.day', '.due', s.e('Date', d)])})", lambda: f"(.at.date() == {s.e('Date', d)})",
                lambda: f"({s.number(num, 2)} {r.choice(['<', '==', '>='])} {s.e(num, d)})", lambda: f"(.price {r.choice(['<', '=='])} {r.choice(['0', '1.555', '-1.5', '.rate', s.e('Decimal<4>', d)])})",
                lambda: f"(.link {same} {r.choice(['.id', 'none'])})"]
        if is_optional(t): ways += [lambda: f"(.{n} {same} none)", lambda: f"(.{n} {same} {s.e(t, d)})"]
        ways += [lambda x=x: f"({r.choice(['.id', '.link'])} {r.choice([same, '<', '>='])} {x})" for x in s.having("Id<Item>")]
        ways.append(lambda: f"(.link == {s.e('Text', d)}.to_id(Item))")
        ways += [lambda x=x: f"({r.choice(['.id', '.link'])} in {x})" for x in s.having("[Id<Item>]")]
        ways += [lambda x=x: f"({r.choice(['.mail', '.name', '.note'])} {same} {x})" for x in s.having("Email")]
        ways += [lambda x=x: r.choice([f"({r.choice(['.mail', '.name', '.note'])} in {x})", f".tags.has_any({x})"]) for x in s.having("[Email]")]
        ways.append(lambda: r.choice([f"(.mail {r.choice(['<', '>='])} {s.e('Text', d)})", f"(.mail {sign if b in ORDERED else same} {r.choice(['.name', '.note'])})", "(.mail in .tags)"]))
        ways += [s.each] * 3
        return s.pick(*ways)
    def each(s):
        """`all` and `any` that the database works out, with a list or a column that has one."""
        r, v = s.r, s.name()
        over, t = r.choice([("." + c, u[1:-1]) for c, u in COLUMNS.items() if is_list(u)]) if r.random() < .3 else (None, r.choice(BASE))
        over = over or s.e(f"[{t}]", 1)
        def one(d):
            if d and r.random() < .4: return r.choice([lambda: f"({one(d - 1)} {r.choice(['and', 'or'])} {one(d - 1)})", lambda: f"(not {one(d - 1)})"])()
            sign = r.choice(["==", "!="] + (["<", "<=", ">", ">="] if t in ORDERED else []))
            ways = [lambda: f"({v} {sign} {s.e(t, 1)})", lambda: f"({s.e(t, 1)} {sign} {v})", s.test]
            ways += [lambda c=c: r.choice([f"(.{c} {sign} {v})", f"({v} {sign} .{c})"]) for c, u in COLUMNS.items() if u in (t, t + "?") and u != "Email"] * 2
            ways += [lambda c=c: f"({v} in .{c})" for c, u in COLUMNS.items() if u == f"[{t}]"] * 2
            if t == "Text": ways += [lambda: f"({r.choice(['.name', '.note', '.mail'])} contains {v})", lambda: f"({v} contains {s.e('Text', 1)})"] * 2
            if t in ("Int", "Float"): ways.append(lambda: f"({s.number(t, 1)} {r.choice('+-*')} {v} {r.choice(['<', '==', '>='])} {s.e(t, 1)})")
            return r.choice(ways)()
        return f"{r.choice(['all', 'any'])}({one(2)} for {v} in {over}{f' if {one(1)}' if r.random() < .3 else ''})"
    def several(s):
        """Rows with a name, and what is asked about them."""
        r, found = s.r, s.name()
        out = [f"let {found} = Item where {s.where(3)}"]
        if r.random() < .3:
            more = s.name()
            out, found = out + [f"let {more} = {found} where {s.where(2)}"], more
        out += [f"let {s.name()} = {s.read(found)}" for _ in range(r.choice([1, 2, 3]))]
        return "\n  ".join(out + ["return json(1)"])
    def read(s, rows="Item"):
        r, num = s.r, s.r.choice(["Int", "Float", "Decimal<2>"])
        where = lambda: f" where {s.where(3)}" if r.random() < (.8 if rows == "Item" else .4) else ""
        order = lambda: r.choice(["", " order " + ", ".join(r.sample([".n desc", ".name", ".day", ".at desc", ".price", ".kind", ".open", ".id desc"], 2))])
        day = lambda: r.choice([".day", ".at.date()", f".at.date_in({s.e('Zone', 1)})", ".at.date_in(.zone)"])
        return s.pick(lambda: f"db.count({rows}{where()})", lambda: f"db.all({rows}{where()}{order()} limit {s.e('Int', 1)}{r.choice(['', ' offset 7', ' offset ' + s.unknown('Int', 1) + ' max 5_000'])}).len()", lambda: f"db.one({rows} where {s.where(3)}).is_some()",
            lambda: f"db.sum({rows} {s.number(num, 2)}{where()})", lambda: f"db.avg({rows} {s.column('Int', 'Float', 'Decimal<2>', 'Int?', 'Decimal<4>?')}{where()})",
            lambda: f"db.{r.choice(['min', 'max'])}({rows} {r.choice(['.mail', s.column('Int', 'Date', 'Time', 'Text', 'Decimal<2>', 'TimeOfDay', 'Date?', 'Decimal<4>?')])}{where()})",
            lambda: f"db.group({rows} into Group {{ kind: .kind, other: .other, day: {day()}, n: count(), total: sum({s.number('Int', 2)}), cost: sum({s.number('Decimal<2>', 2)}), most: max(.rate), mean: avg(.f), first: min(.day) }}{where()}{r.choice(['', ' order .cost desc, .day'])} limit {s.e('Int', 1)})",
            lambda: f"db.group({rows} into Whole {{ n: count(), total: sum(.f), low: min({s.number('Decimal<2>', 2)}), late: max(.at), mean: avg(.price) }}{where()})")
    def write(s):
        r = s.r
        saved = r.choice(['Saved { sku: "a", price: 1.5 }', 'Saved { sku: "a", price: 1.5, count: 2 }'])
        sets = {"name": lambda: r.choice([".mail", s.e("Text", 2, True)]), "note": lambda: r.choice(["none", s.e("Text", 1), s.e("Text?", 1, True), ".name", ".mail"]), "n": lambda: s.number("Int", 2), "m": lambda: r.choice(["none", ".n", s.e("Int", 1)]), "price": lambda: s.number("Decimal<2>", 2),
                "rate": lambda: r.choice(["none", "0.055", ".rate", s.e("Decimal<2>", 1)]), "day": lambda: r.choice([".at.date_in(.zone)", s.e("Date", 1)]), "due": lambda: r.choice(["none", ".day"]), "colors": lambda: r.choice(["[]", "Color.all()", s.e("[Color]", 2)]),
                "prices": lambda: r.choice(["[1, 2.5]", s.e("[Decimal<2>]", 2)]), "lines": lambda: f"[{saved}]", "one": lambda: r.choice([saved, "none"]), "flag": lambda: r.choice([".tags.has_any(.more)", s.where(1), s.e("Bool", 2)]), "zone": lambda: s.e("Zone", 1)}
        # A list that changes itself, and values inside of stored JSON.
        def change(c, i):
            return lambda: f".{c}" + "".join(r.choice([lambda: f".concat({s.e(f'[{i}]', 1, True)})", lambda: f".without({s.e(i, 1, True)})"])() for _ in range(r.choice([1, 1, 2, 3])))
        for c in ("tags", "more", "colors", "nums", "prices", "days", "langs"):
            sets[c] = lambda c=c, old=sets.get(c): (old if old and r.random() < .3 else change(c, COLUMNS[c][1:-1]))()
        sets["lines"] = lambda: r.choice([f"[{saved}]", f".lines.concat([{saved}])", f".lines.without({saved})"])
        count = lambda: s.e("Int?", 1, True)
        inside = {"one.sku": lambda: s.e("Text", 1, True), "one.count": count, "one.price": lambda: s.e("Decimal<2>", 1, True), "deep.kind": lambda: s.e("Color", 1, True), "deep.some.count": count, "deep.some.sku": lambda: s.e("Text", 1, True),
                  "deep.more.price": lambda: r.choice(["1", "2.5"]), "deep.langs": lambda: s.e("[Language]", 1, True), "deep.day": lambda: r.choice(["none", s.e("Date?", 1, True)]), "deep.min_": lambda: s.e("Int", 1, True), "deeper": lambda: "none", "deeper.some": lambda: saved,
                  "deeper.more.count": count, "name": lambda: s.e("Text", 1, True), "tags": change("tags", "Text"), "n": lambda: s.number("Int", 1)}
        def apart(n):  # not one inside the other
            names = r.sample(sorted(inside), n)
            return [(k, inside[k]()) for k in names if not any(k != o and k.startswith(o + ".") for o in names)]
        fields = {"lang": lambda: s.e("Language", 1, True), "note": lambda: s.e("Text?", 1, True), "kind": lambda: s.e("Color", 1, True), "days": lambda: s.e("[Date]", 1, True), "zone": lambda: s.e("Zone?", 1, True), "at": lambda: s.e("Time", 1, True), "lines": lambda: f"[{saved}]"}
        def some(all, n): return [(k, all[k]()) for k in r.sample(sorted(all), n)]
        return s.pick(lambda: f"return json(db.update(Item where {s.where(3)} set " + ", ".join(f".{k} = {v}" for k, v in some(sets, r.choice([1, 2, 3]))) + "))",
            lambda: f"let found = Item where {s.where(3)}\n  return json([db.update(found{r.choice(['', f' where {s.where(2)}'])} set " + ", ".join(f".{k} = {v}" for k, v in some(sets, r.choice([1, 2]))) + f"), db.delete(found{r.choice(['', f' where {s.where(2)}'])})])",
            lambda: f"return json(db.update(Item where {s.where(2)} set " + ", ".join(f".{k} = {v}" for k, v in apart(r.choice([1, 2, 4, 6]))) + "))", lambda: f"return json(db.delete(Item where {s.where(3)}))",
            lambda: f"if let made = db.insert(Part {{ name: {s.e('Text', 2)}, price: {s.e('Decimal<2>', 2, True)}" + "".join(f", {k}: {v}" for k, v in some(fields, r.randrange(4))) + " }) { return json(made) }\n  return json(false)")

    def locked(s):
        order, a, b = s.r.choice(["", " order .n desc, .id", " order .lang"]), s.e("Int", 1), s.e("Int", 1)
        # Looks what is left, and takes one. The others wait.
        take = lambda: (f"let item = db.one(Item where {s.where(2)} lock)?\n  if item.n < {a} or db.count(Part) > {b} {{ return json(false) }}\n"
            f"  if let made = db.insert(Part {{ name: {s.e('Text', 1)}, price: {s.e('Decimal<2>', 1, True)} }}) {{ return json(made) }}\n  return json(db.update(Item where .id == item.id set .n = .n - {a}))")
        return s.pick(take, lambda: f"return json(db.one(Item where {s.where(2)} lock)?.n)", lambda: f"return json(db.all(Item where {s.where(2)}{order} limit {s.e('Int', 1)}{s.r.choice(['', ' offset 2'])} lock).len())")
    # What a route can answer besides JSON.
    def reply(s):
        t, status = lambda: s.e("Text", 1), s.r.choice([200, 201, 202, 404, 410, 422, 503])
        path = lambda: s.r.choice([f'"/docs/{{{s.e("[Text]", 1)}}}"', f'"/docs/a/{{{t()}}}/b{{{s.e("Int", 1)}}}?x"'.replace("?x", ""), f'"/find?q={{{t()}}}&kinds={{{s.e("[Color]", 1)}}}"'])
        info = {"description": lambda: s.e("Text?", 1, True), "image": lambda: f"url.to({path()})", "language": lambda: s.e("Language?", 1, True), "address": lambda: f"url.parse({t()})", "feed": lambda: f"url.to({path()})", "hidden": lambda: s.e("Bool", 1, True)}
        picked = s.r.sample(sorted(info), s.r.randrange(5))
        return s.pick(lambda: f"return page({t()}, <p>{{{t()}}}</p>, PageInfo {{ {', '.join(f'{k}: {info[k]()}' for k in picked)} }})", lambda: f"return xml(<r.s>{{feed({s.e('[Line]', 1)}, {s.e('Bool', 1)}, {s.e('[Text]', 1)})}}{{<b>{{{t()}}}</b>}}</r.s>)",
            lambda: f"return with_status({status}, {s.pick(lambda: f'plain_text({t()})', lambda: f'json({s.e(s.r.choice(TYPES), 2)})', *[lambda: f'bad_request({t()})', lambda: 'not_found()'][:2 * (status >= 400)])})", lambda: f"return moved({path()})", lambda: f"return redirect({path()})",
            lambda: f'return redirect_outside("https://example.com/{{{t()}}}?a={{{s.e("Int", 1)}}}")', lambda: f"if let u = url.parse({t()}) {{ return if {s.condition(1)} {{ redirect_outside(u) }} else {{ plain_text(u.full()) }} }}\n  return plain_text(url.to({path()}).full())")
    def feed(s):
        takes = [("lines", "[Line]"), ("on", "Bool"), ("tags", "[Text]")]
        def body():
            return f"""<a:list xmlns:a="x" n="{{{s.e("Int", 1)}}}">{{for l in lines {{ <a:item at={{l.name}}>{{l.price}} &amp; {{{s.e("Text", 1)}}}</a:item> }}}} {{if {s.condition(1)} {{ <none/> }} else {{ <b.c>{{{s.e("Language", 1)}}}</b.c> }}}}</a:list>"""
        return f"fn feed({', '.join(f'{n}: {t}' for n, t in takes)}) -> Xml {{\n  return {s.within(takes, body)}\n}}"

    # ---- whole programs
    # The statements of a function that returns a t.
    def body(s, t):
        r, out, before = s.r, [], len(s.scope)
        for _ in range(r.randrange(4)):
            k, n, u, b = r.random(), s.name(), r.choice(TYPES), r.choice(BASE + ["Line", "[Int]"])
            if k < .45: out.append(f"let {n}: {u} = {s.e(u, 2, True)}")
            elif k < .6:
                out.append(f"var {n}: {u} = {s.e(u, 1, True)}")
                s.scope.append((n, u))
                loop, new = s.loops(1)
                out.append(f"{loop} {{ {n} = {s.within(new, lambda: s.e(u, 2, True))} }}")
                continue
            elif k < .75:
                value = s.e(b + "?", 2)
                out.append(f"if let {n} = {value} {{ return {s.within([(n, b)], lambda: s.e(t, 2, True))} }}")
                continue
            elif is_optional(t): out.append(f"let {n} = {s.e(b + '?', 2)}?")
            else:
                out.append(f"if {s.condition(2)} {{ return {s.e(t, 2, True)} }}")
                continue
            s.scope.append((n, u if k < .45 else b))
        out.append(f"return {s.e(t, 4, True)}")
        del s.scope[before:]
        return " {\n  " + "\n  ".join(out) + "\n}"
    def function(s):
        name, takes, t = f"f{len(s.functions)}", [(s.name(), s.r.choice(TYPES)) for _ in range(s.r.randrange(5))], s.r.choice(TYPES)
        text = f"fn {name}({', '.join(f'{n}: {u}' for n, u in takes)}) -> {t}" + s.within(takes, lambda: s.body(t)) if takes else f"fn {name}() -> {t}{s.body(t)}"
        s.functions.append((name, [u for _, u in takes], t))
        return text
    def route(s, n, kind, uses, write):
        inputs = s.r.sample(sorted(INPUTS), s.r.randrange(1, 5))
        types = [(f"{kind}.{i}", re.sub(r" (min|max) [-\d._]+", "", INPUTS[i])) for i in inputs]
        method = "GET" if kind == "query" else "POST"
        def other(i): return f' as "{s.r.choice(["type", "a b", "é[]"])}-{i}"' if s.r.random() < .2 else ""
        return f'route {method} "/{kind}/{n}" access public {kind} {{ {", ".join(f"{i}: {INPUTS[i]}{other(i)}" for i in inputs)} }}{" uses " + uses if uses else ""} {{\n  {s.within(types, write)}\n}}'
    def page(s):
        takes = [("lines", "[Line]"), ("counts", "Map<Text, Int>"), ("on", "Bool"), ("tags", "[Text]")]
        def body():
            loop, new = s.loops(1)
            cells = s.within(new, lambda: "".join(f"<td>{{{n}}}</td>" for n, t in new if t in PLAIN and t not in ("Bool", "Time")) or "<td/>")
            link = f'<a href="/find?q={{{s.e("Text", 1)}}}&n={{{s.e("Int", 1)}}}&day={{{s.e("Date", 1)}}}&tags={{{s.e("[Text]", 1)}}}&kinds={{{s.e("[Color]", 1)}}}">x</a>'
            form = f"""<form action="/find"><label>q {{{s.e("Text", 1)}}} <input name="q" value={{{s.e("Text", 1)}}}/></label> <label for="n{{{s.e("Int", 0)}}}">n</label> <input name="n" type="number" aria-label="n {{{s.e("Text", 1)}}}"/>
    {{for c in Color.all() {{ <label><input type="checkbox" name="kinds" value={{c}} checked={{{s.condition(1)}}}/> {{c}}</label> }}}} <button>{{{s.e("Int", 1)}}}</button></form>"""
            return f"""<>{form}<ul class="a {{{s.e("Text", 1)}}}">{{for l in lines {{ <li title={{l.name}} hidden={{{s.condition(1)}}} aria-current={{{s.condition(1)}}}>{{l.price}} {{if let x = l.note {{ x }} else {{ <b>{{l.color}}</b> }}}}</li> }}}}
    {{{loop} {{ <tr>{cells}</tr> }}}} {link} {{if {s.condition(2)} {{ <i>{{{s.e("Text", 2)}}}</i> }}}}</ul></>"""
        return f"fn show({', '.join(f'{n}: {t}' for n, t in takes)}) -> Html {{\n  return {s.within(takes, body)}\n}}"
    def signed(s):
        """Signs something, and checks it. The key can come from a function or a list."""
        words = lambda: "".join(s.r.choice(["", "for ", "\\{", " \u00e9 "]) + f"{{{s.e(s.r.choice([t for t in BASE if t not in ('Bool', 'Time')]), 1)}}}" for _ in range(s.r.randrange(4)))
        key = lambda: s.r.choice(["settings.link_key", "(if settings.open { settings.link_key } else { settings.job_key })", "([settings.link_key, settings.job_key].first() ?? settings.job_key)"])
        parts = [f'let k = {key()}', f'let sig = {key()}.sign("a{words()}")', f'let found = [x for x in [k, settings.job_key] if x.verify("b{words()}", {s.e("Text", 1)})].len()',
                 f'let same = {{"x": k.equals(form.x)}}']
        return f'route POST "/signed" access public form {{ x: Secret }} uses secrets {{\n  ' + "\n  ".join(parts) + f'\n  return if k.verify("a{words()}", sig) {{ json(same) }} else {{ json([found]) }}\n}}'
    def outside(s, n):
        """What is not in the program itself: services, mail, files, and what a browser says."""
        r, t = s.r, lambda: s.e("Text", 1)
        path = lambda: r.choice([f'"/a/{{{t()}}}/b?n={{{s.e("Int", 1)}}}&q={{{t()}}}"', f'"/x-{{{s.e("Int", 1)}}}"', '"/a"'])
        ask = lambda: r.choice(["hub", "near"]) + s.pick(lambda: f".get({path()})", lambda: f".delete({path()})", lambda: f".{r.choice(['post', 'put', 'patch'])}({path()}, {s.e(r.choice(TYPES), 1)})", lambda: f".post_form({path()}, {s.e('Map<Text, Text>', 1)})")
        files = r.sample(["one: Image max 5_000_000", "two: Upload? min 1 max 9", "all: [Image max 1000] max 9"], r.randrange(1, 4)) if r.random() < .5 else []
        mail = lambda: r.choice(["settings.mail", "form.o", *s.having("Email")])
        def body():
            out, before, answers = [], len(s.scope), []
            def new(t, value): v = s.name(); s.scope.append((v, t)); out.append(f"let {v} = {value}")
            def called(): v = s.name(); out.append(f"let {v} = {ask()}"); answers.append(v)
            ways = [called, lambda: new("Text?", f'request.header("{r.choice(["user-agent", "x-a1"])}")'), lambda: new("Text?", 'cookie.get("a_b-1")'), lambda: new("Language", f"request.language({s.e('[Language]', 1)})"),
                    lambda: out.append(f'if let k = request.bearer() {{ if settings.link_key.equals(k) {{ return json(1) }} }}'), lambda: out.append(f'cookie.set("a_b-1", {t()}, {s.e("Int", 1)})'), lambda: out.append('cookie.remove("c")'),
                    lambda: out.append(f'mail.send({mail()}, {t()}, <><p title={{{t()}}}>{{{t()}}}</p><a href="/find?q={{{t()}}}">x</a></>)'), lambda: new("Bool", f'mail.send({mail()}, {t()}, <p>x</p>)')]
            if answers or r.random() < .7: called()
            for _ in range(r.randrange(5)): r.choice(ways)()
            for a in answers:
                kind, read = r.choice([("Line", f"{a}.read(Line)"), ("[Line]", f"{a}.read([Line])"), ("Line", f"{a}.read_error(Line)"), ("Text", f"{a}.text()"), ("Int", f"[{a}.status()].first()"), ("Bool", f"[{a}.ok()].first()")])
                v = s.name(); out.append(f"if let {v} = {read} {{ return {s.within([(v, kind)], lambda: f'json({s.e(r.choice(TYPES), 1)})')} }}")
            for f in files:
                name = f.split(":")[0]
                each = {"one": ["form.one"], "two": ["form.two"], "all": ["form.all.first()", "form.all.get(1)"]}[name]
                if name == "one": out.append(r.choice([f"db.insert(Kept {{ title: {t()}, file: form.one{r.choice(['', f', more: {r.choice(each)}', ', more: none'])} }})", f"db.update(Kept where .title == {t()} set .file = form.one)", f"if form.one.size() > {s.e('Int', 1)} {{ return json([form.one.name(), form.one.kind(), form.one.text() ?? {t()}]) }}"]))
                else: out.append(f"db.update(Kept where .title == {t()} set .more = {r.choice(each)})")
            out.append(r.choice([f"return json({s.e(r.choice(TYPES), 2)})", f"return file(db.one(Kept where .title == {t()})?.file)", f"return file(db.one(Kept where .title == {t()})?.more?)"]))
            del s.scope[before:]
            return "\n  ".join(out)
        text = s.within([("form.o", "Email"), ("form.b", "Text")], body)
        uses = [e for e, words in {"db.read": ["db.one(", "file("], "db.write": ["db.insert(", "db.update("], "http.read": ["hub.get(", "near.get("], "http.write": [f"{h}.{m}(" for h in ("hub", "near") for m in ("post", "post_form", "put", "patch", "delete")],
                                   "mail": ["mail.send("], "request": ["request.", "cookie.get("], "cookies": ["cookie.set(", "cookie.remove("], "secrets": ["_key.equals("]}.items() if any(re.search(r"(?<![\w.])" + re.escape(w) if w == "file(" else re.escape(w), text) for w in words)]
        access = "public" if files or r.random() < .5 else f'signed_by({r.choice(["stripe", "slack", "standard", chr(34) + "x-sig" + chr(34)])}, settings.{r.choice(["link_key", "job_key"])})'
        takes, name = "{ " + ", ".join(['o: Email as "e-mail"', "b: Text max 9", *files]) + " }", f"Outside{n}"
        kind, takes = (f"type {name} {takes}\n", name) if r.random() < .5 else ("", takes)
        return f'{kind}route POST "/outside/{n}" access {access} form {takes}{" uses " + ", ".join(uses) if uses else ""} {{\n  {text}\n}}'
    def owned(s, n):
        """Rows that belong to someone, or to nobody, and accounts."""
        r, me = s.r, s.r.choice(["me", "user", "who_1"])
        number, text = lambda: s.e("Int", 1), lambda: s.e("Text", 1)
        more = lambda: r.choice([lambda: f"(.n {r.choice(['<', '==', '>='])} {number()})", lambda: f"(.name contains {text()} or .n == {number()})", lambda: f"not (.who != {me}.id)", lambda: "(.item == none)",
            lambda: f"(.n * {number()} > 3)", lambda: f"(-.n < {number()} or .n % 2 == 1)"])()
        def mine():  # Every way to say it that counts.
            w = r.choice([f".who == {me}.id", f"{me}.id == .who"])
            for _ in range(r.randrange(3)): w = r.choice([f"{w} and {more()}", f"{more()} and ({w})", f"({w}) and {more()}"])
            return w
        team = lambda: r.choice([f".who == {me}.id or .boss == {me}.id", f".who == {me}.id and .n > {number()}", f".boss == {me}.id", f".who in [{me}.id]"])
        reads = [lambda: f"db.count(Mine where {mine()})", lambda: f"db.all(Mine where {mine()} order .n desc, .name limit {number()}).len()", lambda: f"db.one(Mine where {mine()})?.name", lambda: f"db.sum(Mine .n where {mine()})",
                lambda: f"look{n}({me}, {number()})", lambda: f"db.count(Mine any_owner where {more()})", lambda: f"db.count(Team where {team()})", lambda: f"db.one(User where .id == {me}.id)?.email",
                lambda: f"db.count(User any_owner where .email == {me}.email)"]
        # Looking first and then changing it is what two people at once is about, see `locked`.
        writes = [lambda: f"db.update(Mine where {mine()} set .n = .n + {number()}{r.choice(['', f', .who = {me}.id', f', .name = {text()}'])})", lambda: f"db.delete(Mine where {mine()})",
                lambda: f"db.insert(Mine {{ who: {me}.id, name: {text()}, n: {number()} }}).n", lambda: f"db.delete(Mine any_owner where .who != {me}.id and {more()})",
                lambda: f"db.update(Team where {team()} set .boss = {r.choice(['none', me + '.id'])})", lambda: f"(if let made = db.insert(Team {{ who: {me}.id, n: {number()} }}) {{ made.n }} else {{ 0 }})",
                lambda: f"db.update(User where {me}.id == .id set .nick = {text()})"]
        does = "\n  ".join(f"let v{i} = {way()}" for i, way in enumerate(r.sample(r.choice([reads, writes]), 4))) + "\n  return json(1)"
        uses = [e for e, words in {"db.read": ["db.count(", "db.all(", "db.one(", "db.sum(", "look"], "db.write": ["db.insert(", "db.update(", "db.delete("]}.items() if any(w in does for w in words)]
        start, end = (f"access public(visitor) uses {', '.join(uses)} {{\n  let {me} = visitor?\n  ", "\n}") if r.random() < .3 else (f"access signed_in({me}){r.choice(['', f' when {me}.admin'])} uses {', '.join(uses)} {{\n  ", "\n}")
        return f"fn look{n}(who: SignedIn, n: Int) -> Int uses db.read {{ return db.count(Mine where .n > n and .who == who.id) }}\nroute POST \"/owned/{n}\" {start}{does}{end}"
    def allowed(s, n):
        """What the lines in the tables let others do."""
        r, open = s.r, s.r.random() < .5
        me = lambda: r.choice(["me", "visitor"]) if open else "me"
        who = lambda: r.choice([me(), me(), "everyone"])
        number, text, to = lambda: s.e("Int", 1), lambda: s.e("Text", 1), lambda: r.choice(["", "", " to change", " to delete"])
        one = lambda: r.choice([".id == id", f".id == id and .name contains {text()}", f"(.n > {number()} or .name == {text()}) and .id == id", f".n + {number()} > 3 and .id == id"])
        some = lambda: r.choice(["", f" where {one()}", f" where .n > {number()}", f" where .name == {text()} or .id == id", " where .who == me.id", f" where .n * {number()} > 3", f" where .name == {text()} and (.n % 2 == 1 or .n - {number()} < 5)"])
        part = lambda: r.choice([".mine == id", f".text == {text()}", f".by == me.id and .n < {number()}", ".mine == id and .by == none", ".id in [w.id for w in words]", f"-.n != {number()} and .mine == id"])
        reads = [lambda: f"db.count(Mine for {who()}{some()})", lambda: f"db.all(Mine for {me()}{to()}{some()} order .n desc, .id limit {number()}).len()", lambda: f"db.one(Mine for {me()}{to()} where {one()})?.name", lambda: f"db.sum(Mine for {who()} .n{some()})",
                 lambda: f"db.max(Mine for {who()} .name{some()})", lambda: f"db.count(Word for {who()} where {part()})", lambda: f"db.all(Word for {me()}{to()} where {part()} order .id limit 9).len()", lambda: f"db.count(Given for {me()}{to()} where .mine == id or .all)",
                 *[lambda: f"db.count(those{r.choice(['', ' where .n > 5'])})", lambda: f"db.all(those order .n limit {number()}).len()", lambda: "db.sum(those .n)"] * 2,
                 lambda: "db.count(Given where .person == me.id and .all)", lambda: f"given{n}(id, {me()})", lambda: f"[p.n for p in db.group(Word for {who()} into PerWord {{ text: .text, n: count() }} where {part()} order .n desc limit 9)].sum()",
                 lambda: f"[p.n for p in db.group(Mine for {who()} into PerWho {{ who: .who, n: count() }}{some()} order .n desc limit 9)].sum()", lambda: f"db.count(Given for {me()} where .mine == id and .until.date() > settings.since)",
                 lambda: f"db.all(Letter for {me()}{r.choice(['', ' to delete'])} where .text == {text()} order .id desc limit 9).len()"]
        writes = [lambda: f"db.insert(Letter{r.choice(['', ' for ' + me()])} {{ sender: me.id, to: me.id, text: {text()} }}).id", lambda: f"db.delete(Letter for {me()} where .text == {text()})",
                  lambda: f"db.update(Mine for {me()} where {one()} set .name = {text()}, .n = .n + {number()})", lambda: f"db.update(Mine for {me()} where {one()} set .item = none, .who = me.id)", lambda: f"db.delete(Mine for {me()} where {one()})",
                  lambda: f"db.insert(Word for {me()} {{ mine: id, text: {text()}{r.choice(['', ', by: me.id', ', by: none, n: 2'])} }}).n", lambda: f"(db.insert(Given for {me()} {{ mine: id, person: me.id, all: {s.condition(1)} }}) == none)", lambda: f"db.update(Word for {me()} where {part()} set .text = {text()})",
                  lambda: f"db.update(Word for {me()} where .id == {r.choice(['words.first()?.id', 'words.last()?.id'])} set {r.choice(['.n = .n + 1', '.by = none', '.by = me.id', '.n = 1, .text = .text'])})", lambda: f"db.delete(Word for {me()} where {part()})", lambda: f"db.delete(Given for {me()} where .mine == id)", lambda: "db.delete(Given where .person == me.id)",
                  *[lambda: f"db.update(those set .name = {text()})", lambda: f"db.update(those where .n > {number()} set .n = .n + 1)", lambda: "db.one(those lock)?.n"] * 2,
                  lambda: f"db.one(Mine for {me()} to change where .id == id lock)?.n", lambda: f"db.insert(Word {{ mine: db.insert(Mine {{ who: me.id, name: {text()}, n: 1 }}).id, text: {text()} }}).id"]
        does = "\n  ".join(f"let v{i} = {way()}" for i, way in enumerate(r.sample(r.choice([reads, writes]), 4))) + "\n  return json(1)"
        writing = any(w in does for w in ["db.insert(", "db.update(", "db.delete("])
        start = f"access {'public(visitor)' if open else 'signed_in(me)'} uses db.read{', db.write' * writing} {{\n  " + "let me = visitor?\n  " * open
        if "those" in does: start += f"let those = Mine for {me()}{r.choice(['', ' to change'] if writing else ['', ' to change', ' to delete'])} where {one()}\n  "
        first = "let words = db.all(Word for me where .mine == id order .id limit 9 lock)\n  " if "words" in does and writing else "let words = db.all(Word for me where .mine == id order .id limit 9)\n  " if "words" in does else ""
        return f"fn given{n}(id: Id<Mine>, who: SignedIn?) -> Int uses db.read {{ return db.count(Given for who where .mine == id) }}\nroute POST \"/shared/{n}/{{id: Id<Mine>}}\" {start}{first}{does}\n}}"
    def program(s):
        return [HEAD] + [s.function() for _ in range(8)] + [s.route(n, "query", "db.read", lambda: f"return json({s.read()})") for n in range(5)] + [s.route(n, "query", "db.read", s.several) for n in (5, 6)] + [s.route(n, "form", "db.write", s.write) for n in range(3)] + [s.route(9, "form", "db.read, db.write", s.locked), s.route(9, "query", "", s.reply), s.feed(), s.page(), s.signed(), *map(s.outside, range(3)), *map(s.owned, range(3)), *map(s.allowed, range(3))]

# ---- judging them ----
def run(args, **more): return subprocess.run(args, capture_output=True, encoding="utf-8", errors="replace", **more)

def judge(dir, text, public=None, indexes=False):
    """What is wrong with a program that should be right, or None. With `indexes`, it gets
    those that the compiler proposes. That advice has to be right too."""
    os.makedirs(dir, exist_ok=True)
    shutil.rmtree(dir + "/public", ignore_errors=True)
    if public: shutil.copytree(public, dir + "/public")
    with open(dir + "/main.opl", "w", encoding="utf-8") as f: f.write(text)
    try:
        if indexes: run(["oplang", "check", "--fix", dir], timeout=30)
        r = run(["oplang", "check", "--json", dir], timeout=30)
    except subprocess.TimeoutExpired: return "The compiler does not come to an end."
    with open(dir + "/main.opl", encoding="utf-8") as f: text = f.read()
    if r.returncode not in (0, 1): return "The compiler crashed: " + r.stderr[:900]
    for p in json.loads(r.stdout)["problems"]:
        # The end of the file can be a line of its own.
        line, at = (text + "\n").split("\n")[p["start"]["line"] - 1], p["start"]["column"]
        return f"Refused, {p['code']}: {p['message']} {p.get('help', '')}\n    {line[max(0, at - 90):at + 150]}"
    return make(dir) or rust(dir) or sql(dir)

def make(dir):
    """Writes the Rust. Without cargo, `build` stops after that."""
    r = run(["oplang", "build", dir, "-o", dir + "/none"], env={**ENV, "PATH": f"{HOME}/no-cargo:{ENV['PATH']}"})
    return None if "cargo could not finish" in r.stderr else "No Rust: " + r.stderr[:900]

def rust(dir):
    r = run([*rustc, "--emit=metadata", "--out-dir", dir, dir + "/.oplang/src/main.rs"])
    return "Wrong Rust: " + r.stderr[:1500] if r.returncode else None

TEXT = r'"((?:[^"\\]|\\.)*)"'
def read(t):
    """Text as Rust writes it."""
    return re.sub(r"\\(u\{([0-9a-f]+)\}|.)", lambda m: chr(int(m[2], 16)) if m[2] else {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(m[1], m[1]), t, flags=re.S)

def tables(code):
    """The SQL that makes the tables like `migrate` does, and what comes after that."""
    out, later = [], []
    for line in code[code.index("const TABLES"):].split("\n];")[0].split("\n"):
        if t := re.match(f"Table {{ name: {TEXT}", line):
            table = t[1]
            out.append(f'CREATE TABLE "{table}" (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY);')
        elif c := re.match(fr"Column {{ name: {TEXT}, sql: {TEXT}, email: \w+, null: (\w+), unique: (\w+), default: (?:None|Some\({TEXT}\)), check: (?:None|Some\({TEXT}\)), refs: (?:None|Some\(\({TEXT}, \w+\)\)) }},$", line):
            name, kind, null, unique, default, rule, to = [x and read(x) for x in c.groups()]
            if kind == "text": kind = 'text COLLATE "C"'
            out.append(f'ALTER TABLE "{table}" ADD COLUMN "{name}" {kind}{"" if null == "true" else " NOT NULL"}{f" DEFAULT {default}" if default else ""};')
            if rule: later.append(f'ALTER TABLE "{table}" ADD CHECK ({rule});')
            if unique == "true": later.append(f'CREATE UNIQUE INDEX ON "{table}" ("{name}");')
            if to: later.append(f'ALTER TABLE "{table}" ADD FOREIGN KEY ("{name}") REFERENCES "{to}"(id);')
            # A default has to follow the rule of its own column.
            if rule and default: later.append(f'SELECT 1 / (CASE WHEN {rule} THEN 1 ELSE 0 END) AS "default of {name}" FROM (SELECT ({default})::{c[2]} AS "{name}") x \\g /dev/null')
        elif x := re.match(r"\], indexes: &\[(.*)\], uniques: &\[(.*)\], inserts: \w+ },$", line):
            later += [f'CREATE INDEX ON "{table}" {read(i)};' for i in re.findall(TEXT, x[1])] + [f'CREATE UNIQUE INDEX ON "{table}" ({read(u)});' for u in re.findall(TEXT, x[2])]
        elif not line.startswith(("const TABLES", "rt::")): return "This test cannot read: " + line
    # Rules look up names with a function, which tests/live.py tries out.
    for f in sorted(set(re.findall(r"\bop_(?:zones|languages)_[0-9a-f]{16}\b", code))):
        out[:0] = [f"CREATE FUNCTION {f}(v {kind}) RETURNS boolean LANGUAGE sql IMMUTABLE AS 'SELECT true';" for kind in ("text", "text[]", "jsonb")]
    # The tables of the runtime itself, which tests/live.py and tests/outside.py use.
    out[:0] = ["CREATE TABLE op_session (token bytea, user_id bigint, expires timestamptz, password bytea);", "CREATE TABLE op_token (id bigint, hash bytea, user_id bigint, purpose text, expires timestamptz, account bytea);",
                "CREATE TABLE op_file (id bigint PRIMARY KEY, name text, kind text, created timestamptz, data bytea);", "CREATE TABLE op_mail (recipient text, subject text, html text, due timestamptz);"]
    return out, later

def sql(dir):
    """Makes the tables, and prepares every query."""
    with open(dir + "/.oplang/src/main.rs", encoding="utf-8") as f: code = f.read()
    if isinstance(made := tables(code), str): return made
    queries = re.findall(rf"Query = Query {{ id: \d+, sql: {TEXT} }};", code)
    if len(queries) != code.count("Query = Query {"): return "This test cannot read every query."
    out = ["BEGIN;", f"CREATE SCHEMA random{os.getpid()}; SET LOCAL search_path = random{os.getpid()};", *made[0], *made[1], *[f"PREPARE q{i} AS {read(q)};" for i, q in enumerate(queries)], "ROLLBACK;"]
    with open(dir + "/all.sql", "w", encoding="utf-8") as f: f.write("\n".join(out))
    r = run(["psql", "-Xq", "-v", "ON_ERROR_STOP=1", "-d", "random", "-f", dir + "/all.sql"], env=ENV)
    line = re.search(r"all\.sql:(\d+):", r.stderr)
    return f"Wrong SQL: {r.stderr[:700]}\n    {out[int(line[1]) - 1][:900] if line else ''}" if r.returncode else None

# ---- the test ----
def good():
    """Every program in this project that has to be right: (name, text, its fixed files)."""
    more = "bench/more.opl"
    for folder, *rest in [["tests/features"], ["tests/outside"], *([f] for f in sorted(glob.glob("examples/*"))), ["examples/blog", more], ["examples/tracker", more]]:
        files = folder + "/public"
        yield " with ".join([folder, *rest]), "\n".join(open(f, encoding="utf-8").read() for f in [*sorted(glob.glob(folder + "/**/*.opl", recursive=True)), *rest]), files if os.path.isdir(files) else None
    shared, *cases = open("tests/cases.opl", encoding="utf-8").read().split("//# ")
    for case in cases:
        name, text = case.split("\n", 1)
        if name.startswith("ok"): yield name, shared + text, None
    yield "long rows of `else if`", long_rows(500), None

def long_rows(n):
    """As a statement, a value and in a page. People also write those by hand."""
    row = lambda each, last: " else ".join(f'if t == "a{i}" {{ {each(i)} }}' for i in range(n + 1)) + f" else {{ {last} }}"
    return f"""fn a(t: Text) -> Int {{ {row(lambda i: f"return {i}", "return 0")} }}
fn b(t: Text) -> Int {{ return {row(lambda i: f"{i}", "0")} }}
fn c(t: Text) -> Html {{ return <p>{{{row(lambda i: f"<b>{i}</b>", "<i>none</i>")}}}</p> }}
fn d(t: Text) -> Int {{ {row(lambda i: f"let x = {i} if t.len() > x {{ return x }}", "return 0")} return 1 }}"""

def database(name):
    """Something that stands in for cargo, and an empty database."""
    os.makedirs(HOME + "/no-cargo", exist_ok=True)
    with open(HOME + "/no-cargo/cargo", "w") as f: f.write("#!/bin/sh\nexit 1\n")
    os.chmod(HOME + "/no-cargo/cargo", 0o755)
    for _ in range(100):
        if run(["psql", "-qd", "postgres", "-c", f"drop database if exists {name}", "-c", f"create database {name}"], env=ENV).returncode == 0: return
        time.sleep(.3)
    sys.exit("Postgres does not answer.")

def prepare():
    """Makes the runtime ready, and learns from cargo how to check a program with it."""
    database("random")
    os.makedirs(HOME + "/first", exist_ok=True)
    with open(HOME + "/first/main.opl", "w") as f: f.write(HEAD)
    make(HOME + "/first")
    r = run(["cargo", "check", "--locked", "-v"], cwd=HOME + "/first/.oplang", env=ENV)
    words = shlex.split((re.findall(r"Running `(.* --crate-name app .*)`", r.stderr) or sys.exit("cargo failed:\n" + r.stderr[-3000:]))[-1])
    return [words[0], "--crate-name", "app", *[w for w in words if w.startswith("--edition")], *[x for a, b in zip(words, words[1:]) if a in ("-L", "--extern") for x in (a, b)]]

def plant():
    """Puts mistakes into what the compiler makes. Every one has to be found."""
    dir, (_, *program) = HOME + "/planted", next(good())
    if wrong := judge(dir, *program): return [f"tests/features: {wrong}"]
    if not (judge(HOME + "/first", HEAD + "\nfn f() -> Int { return true }") or "").startswith("Refused, OP105"): return ["A wrong program was not refused."]
    main = dir + "/.oplang/src/main.rs"
    with open(main, encoding="utf-8") as f: code = f.read()
    missed = []
    for what, check, a, b in [("column", sql, r'sum(\"total\")', r'sum(\"totall\")'), ("type in a query", sql, r'\"total\" > $1', r'\"code\" > $1'), ("rule", sql, r'(\"code\") <= 20', r'(\"code\") <= '),
                              ("default", sql, "Some(\"'Small'\")", "Some(\"'Smalll'\")"), ("type in Rust", rust, "c_total: Decimal<2>", "c_total: Decimal<3>")]:
        with open(main, "w", encoding="utf-8") as f: f.write(code.replace(a, b, 1))
        if a not in code or not (check(dir) or "").startswith("Wrong"): missed.append(f"A planted mistake was not found: a wrong {what}.")
    return missed

def about(wrong):
    """The same for all problems of one kind."""
    return re.sub(r'\d+|`[^`]*`|"[^"]*"', "#", wrong.split("\n")[0]).split(". ")[0][:120]

def shorter(dir, parts, wrong):
    """Leaves out what a problem does not need: first whole parts, then single lines."""
    lines = parts
    for step in range(2):
        for x in lines[1:]:
            less = [y for y in lines if y is not x]
            now = judge(dir, "\n".join(less), indexes=True)
            if now and about(now) == about(wrong): lines, wrong = less, now
        lines = [HEAD] + "\n".join(lines[1:]).split("\n")
    return wrong + "\n  " + "\n  ".join(lines[1:])

def check_good(program): return program[0], judge(f"{HOME}/{os.getpid()}", *program[1:])

def check_random(job):
    first, seed, end = job
    count, found, dir = 0, {}, f"{HOME}/{os.getpid()}"
    for n in range(first, sys.maxsize, WORKERS):
        if time.time() > end: return count, found
        parts = Writer(random.Random(f"{seed}-{n}")).program()
        count += 1
        wrong = judge(dir, "\n".join(parts), indexes=True)
        if wrong and about(wrong) not in found: found[about(wrong)] = shorter(dir, parts, wrong)

if __name__ == "__main__":
    seconds, seed = float((sys.argv + ["10"])[1]), (sys.argv + ["", "1"])[2]
    rustc = prepare()
    bad = plant()
    with Pool(WORKERS) as pool:
        programs = [] if bad else list(good())
        bad += [f"{name}\n{wrong}" for name, wrong in pool.imap_unordered(check_good, programs) if wrong]
        found, count = {}, 0
        if not bad:
            for n, some in pool.imap_unordered(check_random, [(n, seed, time.time() + seconds) for n in range(WORKERS)]):
                count, found = count + n, {**some, **found}
    for wrong in bad + list(found.values()): print("FAIL", wrong, "\n")
    if bad: sys.exit("Something is wrong with programs that are not random. Those come first.")
    print(f"{len(programs)} good programs and {count} random ones (seed {seed}): " + (f"{len(found)} kinds of problems. The programs above come after HEAD in tests/random_programs.py." if found else "all fine"))
    sys.exit(bool(found))
