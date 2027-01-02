"""Random programs that are right by the rules of GUIDE.md. The compiler has to accept
each of them, Rust has to accept what the compiler makes of it, and Postgres its tables
and queries. The same goes for every good program in this project. Before that, planted
mistakes prove that all of this would be noticed. No program is run, tests/live.py does that.

  ./test                           10 seconds of this, always with the same programs
  ./test random [seconds] [seed]   only this, with new programs each time

What is new in the language belongs in `Writer` too."""
import glob, json, os, random, re, shlex, shutil, subprocess, sys, time
from multiprocessing import Pool
from client import MYSQLS, SQL_MODE, ready

ENV = {"PGHOST": "127.0.0.1", "PGPORT": "19438", "PGUSER": "postgres", "PGPASSWORD": "test", "CARGO_TARGET_DIR": "/t/random", **os.environ}
HOME, WORKERS = "/tmp/random", 8

# ---- writing programs ----
HEAD = r"""enum Color in any order { Red, Green, Blue }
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
table User { email: Email unique password: Password nick: Text max 90 = "" admin: Bool = false points: Int = 0 stage: Stage = Stage.Fresh
  read .nick, .points by signed_in read .nick by everyone where .points > 9 read by User where .admin change .admin, .nick, .points by User where .admin and .points > 2 delete by User where .stage in [Stage.Old, Stage.Gone] }
table Mine owned by who { who: Id<User> cascade name: Text max 900 n: Int item: Id<Item>? index .who, .n read by everyone where .n > 5 and .item == none read by Given.person change .name, .n by Given.person where .all or .until > time.now() }
table Given owned by mine { mine: Id<Mine> cascade person: Id<User> cascade all: Bool = false until: Time = now unique .mine, .person read, delete by .person }
table Word owned by mine { mine: Id<Mine> cascade by: Id<User>? text: Text max 900 n: Int = 0 read, change .text, .n, add, delete by .mine read by .by read by signed_in where .n in [1, 2] }
table Team owned by nobody { who: Id<User> cascade boss: Id<User>? n: Int unique .who, .n index .boss }
table Clue owned by nobody { mine: Id<Mine>? n: Int = 0 index .n }
table Letter { sender: Id<User> cascade to: Id<User> cascade text: Text max 900 read, add, delete by .sender read by .to }
enum Stage { Fresh as "fresh" then Old or Gone, Old as "long ago; it's" then Gone or Fresh, Gone }
table Owner existing "crm.owners" { id: Int as "owner_no" name: Text max 90 as "full_name" mail: Email? as "e-mail" stage: Stage as "stage" later: Stage? as "later stage" since: Time? as "created at" score: Decimal<2> on: Bool as "is_on" tags: [Text] index .name, .stage }
table Asset existing "assets" { id: Uuid owner: Id<Owner> as "owner_id" second: Id<Owner>? as "second owner" name: Text n: Int day: Date? item: Id<Item>? index .owner, .n }
table Land existing "lands" { id: Text max 3 as "code" name: Text max 90 n: Int f: Float }
table Trip existing "trips" { id: none land: Id<Land> as "land_code" asset: Id<Asset>? n: Int day: Date index .n }
table Label { id: Text max 20 title: Text max 90 n: Int = 0 }
table Box as "the boxes" { id: Uuid item: Id<Item> cascade as "item_id" asset: Id<Asset>? land: Id<Land>? upper: Id<Box>? label: Id<Label>? text: Text max 900 as "body" stage: Stage = Stage.Fresh later: Stage? noted: Stage? in any order n: Int = 0 price: Decimal<2> = 1 days: [Date] max 9 = [] index .n drop .old, .older as "very old" }
database far mysql settings.far_db
table Thing existing "things" in far {
  id: Int name: Text max 90 note: Text? max 900 n: Int m: Int? f: Float g: Float? price: Decimal<2> rate: Decimal<4>? day: Date due: Date? at: Time seen: Time? as "last seen"
  open: TimeOfDay shut: TimeOfDay? zone: Zone kind: Color other: Color? flag: Bool mail: Email link: Id<Thing>? as "thing_id"
  tags: [Text] more: [Text] colors: [Color] nums: [Int] prices: [Decimal<2>] days: [Date] lines: [Saved] one: Saved? lang: Language spoken: Language? langs: [Language] deep: Deep deeper: Deep?
}
table Piece existing "pieces" in far { id: Int name: Text unique note: Text? price: Decimal<2> kind: Color = Color.Red days: [Date] = [] lines: [Saved] = [] zone: Zone? at: Time = now lang: Language = language("pt-PT") }
table Shop existing "shops" in far { id: Int as "shop_no" name: Text max 90 as "full_name" mail: Email? as "e-mail" stage: Stage as "stage" later: Stage? as "later stage" since: Time? as "created at" score: Decimal<2> on: Bool as "is_on" town: Id<Town>? as "town_code" index .name, .stage }
table Town existing "towns" in far { id: Text max 3 as "code" name: Text max 90 n: Int f: Float kind: Color? upper: Id<Town>? }
table Sale existing "sales" in far { id: Uuid shop: Id<Shop> as "shop_id" second: Id<Shop>? as "second shop" name: Text n: Int = 0 day: Date? item: Id<Item>? box: Id<Box>? index .shop, .n }
table Visit existing "visits" in far { id: none town: Id<Town> as "town_code" sale: Id<Sale>? n: Int day: Date at: Time = now index .n }
table Club existing "clubs" in far owned by who { id: Int who: Id<User> title: Text max 90 secret: Text = "" n: Int = 0 town: Id<Town>? see: Text max 60 unique edit: Text? max 60 unique as "edit code"
  read .title, .n by signed_in where .n > 2 read .title, .secret, .n by .see read, change .title, .n, delete by .edit read, change .title, .secret, .n, delete by User where .admin and not (.points < 3)
  read .title, .n by Guest.person change .title by Guest.person where .may or .n in [1, 2] }
table Guest existing "guests" in far owned by club { id: none club: Id<Club> person: Id<User> may: Bool = false n: Int = 0 unique .club, .person read, delete by .person }
table Talk existing "talks" in far owned by club { id: Int club: Id<Club> who: Id<User>? text: Text n: Int = 0 read by .club to read .title, .n add, change .text by .club to change .title read by .who where .n > 1 }
table Place { shop: Id<Shop> town: Id<Town>? sale: Id<Sale>? n: Int = 0 unique .shop, .n }
type Staged { stage: Stage stages: [Stage] }
table Label2 { staged: Staged stages: [Stage] max 9 = [] stage: Stage = Stage.Old }
drop table Crate as "the crates"
table Sheet owned by who { who: Id<User> cascade title: Text max 900 secret: Text max 900 = "" n: Int = 0 box: Id<Box>? see: Text max 60 unique edit: Text max 60 unique as "edit code"
  read .title, .n by signed_in where .n > 2 read .title, .secret, .n by .see read, change .title, .n, delete by .edit read, change .title, .secret, .n, delete by User where .admin and not (.points < 3) }
table Row owned by sheet { sheet: Id<Sheet> cascade who: Id<User>? text: Text max 900 n: Int = 0 read by .sheet to read .title, .n add, change .text by .sheet to change .title add by .sheet to read read by .who where .n > 1 }
service hub settings.hub_url { "authorization": "Bearer {settings.link_key}", "x-n": "{settings.size} of {settings.shop}", "x-key": basic("{settings.job_key}:") }
fn own_key(id: Id<Item>) -> SecretKey? uses db.read, http.write, secrets { let item = db.one(Item where .id == id)? if let a = hub.post("/key", {"id": "{item.id}"}).read(Access) { return a.token } return settings.link_key }
fn a_key() -> SecretKey uses secrets { return settings.link_key }
program tool "/usr/bin/tool" { "NAME": "{settings.mail}", "OWN": own_key, "KEY": a_key } again 3 times max 2 hours input gives "out.txt" max 900, "b-2" max 1 silent 1 minute memory 1 GB terminal processors 2
job tool_said(id: Id<Item>, part: Int, lines: [Text]) uses log { log.info("{id} {part} {lines.len()}") }
job tool_ended(id: Id<Item>, how: Ended) uses programs { if tool.again(how, id, ["--resume={how.tries()}"], tool_said, tool_ended) { return } }
service near "http://localhost:8080/api/"
service talk settings.hub_url { "x-n": "{settings.size}" } sends to "to"
route POST "/talk" access signed_in(me) uses auth, http.write { let nick = me.nick let t = auth.token(me.id, "by text {nick}", 5) return json([talk.post("/m", {"to": nick, "text": "x {t}"}).ok(), talk.post_form("/m", {"b": "{t}", "to": me.nick}).ok()]) }
route POST "/talked" access signed_in(me) form { t: Text max 99 } uses auth { return json(auth.redeem(form.t, "by text {me.nick}")?.id == me.id) }
type Access { token: SecretKey as "access-token" more: SecretKey? n: Int? }
type Group { kind: Color other: Color? day: Date n: Int total: Int cost: Decimal<2> most: Decimal<4>? mean: Float? first: Date }
type Whole { n: Int total: Float low: Decimal<2>? late: Time? mean: Float? }
type PerWord { text: Text n: Int }
type PerWho { who: Id<User> n: Int }
settings {
  size: Int max 9 = 3 share: Float min 0 max 1 = 0.5 shop: Text max 90 = "x" fee: Decimal<2> = -1.5 since: Date = date("2026-01-31") noon: TimeOfDay = time_of_day("12:00")
  hub_url: Text = "https://example.com/v1" home: Zone = zone("UTC") speaks: Language = language("nl") main: Color = Color.Blue open: Bool = false mail: Email last: Date? motto: Text? max 9 link_key: SecretKey job_key: SecretKey min 32 far_db: SecretKey app_key: PrivateKey
}
route GET "/find" access public query Find { return json(query) }
route GET "/docs/{path: [Text]}" access public { return json(path) }
route GET "/docs/{n: Int min -5 max 9_999}" access public { return json(n) }
route POST "/sheets" access signed_in(user) uses db.write, random { return json(db.insert(Sheet { who: user.id, title: "x", see: random.token(), edit: random.token() }) == none) }
route POST "/boxes/{id: Id<Box>}/begin" access public uses db.write { return json(db.update(Box where .id == id and .later == none set .later = Stage.Fresh, .stage = Stage.Old)) }
type Parcel { a: Text max 900 b: Decimal<2> min 0 max 9 c: [Color] max 3 d: Date? }
type Sent { mail: Email as "e-mail" parcel: Parcel all: [Int] max 9 k: Color note: Text? max 9 }
route POST "/sent" access signed_by("x-sig", "x-time", settings.link_key) body Sent { return json(body) }
route POST "/clubs" access signed_in(user) uses db.write, random { return json(db.insert(Club { who: user.id, title: "x", see: random.token(), edit: random.token() }) == none) }
job tidy_up every hour uses db.write { db.delete(Part where .name == "") }
type Bar { label: Text value: Decimal<2> line: Text? }
guest chart "/_op/chart.js" takes [Bar]
guest editor "/_op/editor.js" own address takes Html reaches "https://*.example.com"
fn error_page(status: Int, message: Text) -> Reply { return page("{status}", <p>{if message.matches("[A-Z].*") { message } else { "x" }}</p>) }"""
COLUMNS = {"name": "Text", "note": "Text?", "n": "Int", "m": "Int?", "f": "Float", "g": "Float?", "price": "Decimal<2>", "rate": "Decimal<4>?", "day": "Date", "due": "Date?",
           "at": "Time", "seen": "Time?", "open": "TimeOfDay", "shut": "TimeOfDay?", "zone": "Zone", "kind": "Color", "other": "Color?", "flag": "Bool",
           "tags": "[Text]", "more": "[Text]", "colors": "[Color]", "nums": "[Int]", "prices": "[Decimal<2>]", "days": "[Date]",
           "lang": "Language", "spoken": "Language?", "langs": "[Language]"}
# Tables that lead to others, those of other programs, and all rows that `for me` is about.
LINKED = {"Item": {**COLUMNS, "link": "Id<Item>?"}, "Owner": {"name": "Text", "stage": "Stage", "since": "Time?", "score": "Decimal<2>", "on": "Bool", "tags": "[Text]"},
          "Asset": {"owner": "Id<Owner>", "second": "Id<Owner>?", "name": "Text", "n": "Int", "day": "Date?", "item": "Id<Item>?"}, "Land": {"name": "Text", "n": "Int", "f": "Float"},
          "Trip": {"land": "Id<Land>", "asset": "Id<Asset>?", "n": "Int", "day": "Date"}, "Label": {"title": "Text", "n": "Int"},
          "Box": {"item": "Id<Item>", "asset": "Id<Asset>?", "land": "Id<Land>?", "upper": "Id<Box>?", "label": "Id<Label>?", "text": "Text", "stage": "Stage", "n": "Int", "price": "Decimal<2>", "days": "[Date]"},
          # In the other database, where queries cannot look inside lists.
          "Thing": {**{n: t for n, t in COLUMNS.items() if t[0] != "["}, "link": "Id<Thing>?"}, "Shop": {"name": "Text", "stage": "Stage", "since": "Time?", "score": "Decimal<2>", "on": "Bool", "town": "Id<Town>?"},
          "Town": {"name": "Text", "n": "Int", "f": "Float", "kind": "Color?", "upper": "Id<Town>?"}, "Sale": {"shop": "Id<Shop>", "second": "Id<Shop>?", "name": "Text", "n": "Int", "day": "Date?"},
          "Visit": {"town": "Id<Town>", "sale": "Id<Sale>?", "n": "Int", "day": "Date"}}
THEIR_TABLES = ["Owner", "Asset", "Land", "Trip", "Thing", "Shop", "Town", "Sale", "Visit"]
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

def names(fields): return re.findall(r"(\w+): ", fields)
def is_list(t): return t[0] == "[" and t[-1] == "]"
def is_map(t): return t.startswith("Map<") and t[-1] == ">"
def is_optional(t): return t[-1] == "?"

class Writer:
    """Each method gives a piece of a program. `d` is how much deeper it may go, and `known`
    says that its place already tells the type, so that `[]`, `{}` and `none` are fine there."""
    def __init__(s, r):
        s.r, s.names, s.functions, s.unset, s.first = r, 0, [], set(), False
        s.table, s.new, s.looping = "Item", "Part", False  # what `where` is about, and where new rows go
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
        ways = [lambda: f"(.{n} {sign} {s.e(b, d)})", lambda: f"({s.e(b, d)} {sign} .{n})", lambda: f"(.{n} {sign} {s.column(b, b + '?')})", lambda: f"(.{n} in {s.e(f'[{b}]', d)})", lambda: f"({r.choice(['.name', '.note', '.mail'])} contains {s.e('Text', d)})", lambda: f"(.at.date() == {s.e('Date', d)})",
                lambda: f"({s.number(num, 2)} {r.choice(['<', '==', '>='])} {s.e(num, d)})", lambda: f"(.price {r.choice(['<', '=='])} {r.choice(['0', '1.555', '-1.5', '.rate', s.e('Decimal<4>', d)])})",
                lambda: f"(.link {same} {r.choice(['.id', 'none'])})"]
        if s.table == "Item":
            ways += [lambda: f"({s.e(i, d)} in .{l})", lambda: f".{l}.{r.choice(['has_any', 'has_all'])}({s.e(f'[{i}]', d)})", lambda: ".tags.has_any(.more)", lambda: "(.mail in .tags)",
                     lambda: f"(.at.date_in({r.choice(['.zone', s.e('Zone', d)])}) {r.choice(['==', '<', '>='])} {r.choice(['.day', '.due', s.e('Date', d)])})"]
        if is_optional(t): ways += [lambda: f"(.{n} {same} none)", lambda: f"(.{n} {same} {s.e(t, d)})"]
        ways += [lambda x=x: f"({r.choice(['.id', '.link'])} {r.choice([same, '<', '>='])} {x})" for x in s.having(f"Id<{s.table}>")]
        ways.append(lambda: f"(.link == {s.e('Text', d)}.to_id({s.table}))")
        ways += [lambda x=x: f"({r.choice(['.id', '.link'])} in {x})" for x in s.having(f"[Id<{s.table}>]")]
        ways += [lambda x=x: f"({r.choice(['.mail', '.name', '.note'])} {same} {x})" for x in s.having("Email")]
        ways += [lambda x=x: r.choice([f"({r.choice(['.mail', '.name', '.note'])} in {x})", f".tags.has_any({x})"][:1 + (s.table == "Item")]) for x in s.having("[Email]")]
        ways.append(lambda: r.choice([f"(.mail {r.choice(['<', '>='])} {s.e('Text', d)})", f"(.mail {sign if b in ORDERED else same} {r.choice(['.name', '.note'])})"]))
        if not s.looping: ways += [s.each] * 3
        return s.pick(*ways)
    def each(s):
        """`all` and `any` that the database works out, with a list or a column that has one."""
        r, v, own = s.r, s.name(), s.table == "Item"
        over, t = r.choice([("." + c, u[1:-1]) for c, u in COLUMNS.items() if is_list(u)]) if own and r.random() < .3 else (None, r.choice(BASE))
        over, s.looping = over or s.e(f"[{t}]", 1), not own
        def one(d):
            if d and r.random() < .4: return r.choice([lambda: f"({one(d - 1)} {r.choice(['and', 'or'])} {one(d - 1)})", lambda: f"(not {one(d - 1)})"])()
            sign = r.choice(["==", "!="] + (["<", "<=", ">", ">="] if t in ORDERED else []))
            ways = [lambda: f"({v} {sign} {s.e(t, 1)})", lambda: f"({s.e(t, 1)} {sign} {v})", s.test]
            ways += [lambda c=c: r.choice([f"(.{c} {sign} {v})", f"({v} {sign} .{c})"]) for c, u in COLUMNS.items() if u in (t, t + "?") and u != "Email"] * 2
            if own: ways += [lambda c=c: f"({v} in .{c})" for c, u in COLUMNS.items() if u == f"[{t}]"] * 2
            if t == "Text": ways += [lambda: f"({r.choice(['.name', '.note', '.mail'])} contains {v})", lambda: f"({v} contains {s.e('Text', 1)})"] * 2
            if t in ("Int", "Float"): ways.append(lambda: f"({s.number(t, 1)} {r.choice('+-*')} {v} {r.choice(['<', '==', '>='])} {s.e(t, 1)})")
            return r.choice(ways)()
        out = f"{r.choice(['all', 'any'])}({one(2)} for {v} in {over}{f' if {one(1)}' if r.random() < .3 else ''})"
        s.looping = False
        return out
    def several(s):
        """Rows with a name, and what is asked about them."""
        r, found = s.r, s.name()
        out = [f"let {found} = {s.table} where {s.where(3)}"]
        if r.random() < .3:
            more = s.name()
            out, found = out + [f"let {more} = {found} where {s.where(2)}"], more
        out += [f"let {s.name()} = {s.read(found)}" for _ in range(r.choice([1, 2, 3]))]
        # Whole rows are compared, whatever each query has loaded of them.
        if r.random() < .3:
            rows, row = s.name(), s.name()
            out += [f"let {rows} = db.all({found} order .id limit 9)", f"if let {row} = db.one({found} where {s.where(2)}) {{ let {s.name()} = {rows}.without({row}).len() }}"]
        return "\n  ".join(out + ["return json(1)"])
    def read(s, rows=None):
        r, num = s.r, s.r.choice(["Int", "Float", "Decimal<2>"])
        some, rows = .4 if rows else .8, rows or s.table
        where = lambda: f" where {s.where(3)}" if r.random() < some else ""
        order = lambda: r.choice(["", " order " + ", ".join(r.sample([".n desc", ".name", ".day", ".at desc", ".price", ".kind", ".open", ".id desc"], 2))])
        day = lambda: r.choice([".day", ".at.date()", f".at.date_in({s.e('Zone', 1)})", ".at.date_in(.zone)"][:4 if s.table == "Item" else 2])
        return s.pick(lambda: f"db.count({rows}{where()})", lambda: f"db.all({rows}{where()}{order()} limit {s.e('Int', 1)}{r.choice(['', ' offset 7', ' offset ' + s.unknown('Int', 1) + ' max 5_000'])}).len()", lambda: f"db.one({rows} where {s.where(3)}).is_some()",
            lambda: f"db.all({rows}{where()}{order()} limit 9).{r.choice(['has_any', 'has_all'])}(db.all({rows}{where()}{order()} limit 5))",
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
        # In the other database, only the program changes what is in a list.
        whole = {c: lambda c=c: s.e(COLUMNS[c], 1, True) for c in ("tags", "more", "colors", "nums", "prices", "days", "langs")}
        if s.table != "Item": sets |= whole | {"day": lambda: r.choice([".at.date()", s.e("Date", 1)]), "lines": lambda: f"[{saved}]", "flag": lambda: r.choice([s.where(1), s.e("Bool", 2)])}
        return s.pick(lambda: f"return json(db.update({s.table} where {s.where(3)} set " + ", ".join(f".{k} = {v}" for k, v in some(sets, r.choice([1, 2, 3]))) + "))",
            lambda: f"let found = {s.table} where {s.where(3)}\n  return json([db.update(found{r.choice(['', f' where {s.where(2)}'])} set " + ", ".join(f".{k} = {v}" for k, v in some(sets, r.choice([1, 2]))) + f"), db.delete(found{r.choice(['', f' where {s.where(2)}'])})])",
            lambda: f"return json(db.delete({s.table} where {s.where(3)}))", lambda: f"if let made = db.insert({s.new} {{ name: {s.e('Text', 2)}, price: {s.e('Decimal<2>', 2, True)}" + "".join(f", {k}: {v}" for k, v in some(fields, r.randrange(4))) + " }) { return json(made) }\n  return json(false)",
            *[lambda: f"return json(db.update(Item where {s.where(2)} set " + ", ".join(f".{k} = {v}" for k, v in apart(r.choice([1, 2, 4, 6]))) + "))"] * (s.table == "Item"))

    def locked(s):
        order, a, b = s.r.choice(["", " order .n desc, .id", " order .lang"]), s.e("Int", 1), s.e("Int", 1)
        # Looks what is left, and takes one. The others wait, because all of them lock the same row.
        # Nothing of the request may be in there, or others could lock another one.
        same = lambda: s.r.choice([".n == 1", ".name == \"all\"", ".n == 2 and .name == \"all\" and .n < 3", ".n == 3 or .flag", ".n == 3 and not .flag"])
        take = lambda: (f"let item = db.one({s.table} where {same()} lock)?\n  if item.n < {a} or db.count({s.new}) > {b} {{ return json(false) }}\n"
            f"  if let made = db.insert({s.new} {{ name: {s.e('Text', 1)}, price: {s.e('Decimal<2>', 1, True)} }}) {{ return json(made) }}\n  return json(db.update({s.table} where .id == item.id set .n = .n - {a}))")
        return s.pick(take, lambda: f"return json(db.one({s.table} where {s.where(2)} lock)?.n)", lambda: f"return json(db.all({s.table} where {s.where(2)}{order} limit {s.e('Int', 1)}{s.r.choice(['', ' offset 2'])} lock).len())")
    def there(s, write):
        """The same with rows in the other database."""
        def inside():
            s.table, s.new = "Thing", "Piece"
            text = write()
            s.table, s.new = "Item", "Part"
            return text
        return inside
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

    # ---- queries that follow links
    def way(s, table, ends=None, d=3):
        """A column of a table, or of a row that it leads to: how to write it, its type, and whether it can be `none`."""
        r, path, at, empty = s.r, "", table, False
        while True:
            links = [(c, t) for c, t in LINKED[at].items() if t.startswith("Id<")]
            if path.count(".") < d and links and r.random() < .6:
                c, t = r.choice(links)
                to = t.rstrip("?")[3:-1]
                # Another program can have taken away what something points to.
                empty, path, at = empty or is_optional(t) or at in THEIR_TABLES or to in THEIR_TABLES, f"{path}.{c}", to
                continue
            found = [(c, t) for c, t in LINKED[at].items() if not ends or t.rstrip("?") in ends]
            if found: c, t = r.choice(found); return f"{path}.{c}", t.rstrip("?"), empty or is_optional(t)
            path, at, empty = "", table, False
    def far(s, table):
        """A condition with that."""
        r, same = s.r, s.r.choice(["==", "!="])
        path, t, empty = s.way(table)
        other = lambda: s.way(table, [t])[0]
        ways = [] if is_list(t) else [lambda: f"({path} {same} {other()})"]
        if empty and not is_list(t): ways.append(lambda: f"({path} {same} none)")
        if t == "Bool": ways.append(lambda: f"({path} == true)" if empty else path)
        if t == "Stage": ways.append(lambda: r.choice([f"({path} {same} Stage.Old)", f"({path} in [Stage.Old, Stage.Fresh])"]))
        if is_list(t): ways += [lambda: f"({s.e(t[1:-1], 1)} in {path})", lambda: f"{path}.{r.choice(['has_any', 'has_all'])}({s.e(t, 1)})"]
        if t in BASE:
            sign = r.choice([same] + (["<", "<=", ">", ">="] if t in ORDERED else []))
            ways += [lambda: f"({path} {sign} {s.e(t, 1)})", lambda: f"({s.e(t, 1)} {sign} {path})", lambda: f"({path} in {s.e(f'[{t}]', 1)})", lambda: f"({path} {sign} {other()})"]
        if t == "Text": ways.append(lambda: f"({path} contains {s.e('Text', 1)})")
        k = r.random()
        one = r.choice(ways)()
        return one if k < .6 else f"(not {one})" if k < .7 else f"({one} {r.choice(['and', 'or'])} {s.far(table)})"
    def linked(s, n, there=False):
        """Queries on rows and those that they lead to, with a type for what comes out."""
        r, types = s.r, []
        some, ones = (["Sale", "Sale", "Visit", "Thing"], dict(Sale="form.sale", Shop="form.shop", Thing="form.thing")) if there else (["Box", "Box", "Asset", "Trip", "Item"], dict(Box="id", Asset="form.asset", Item="form.item"))
        number = lambda: s.e("Int", 1)
        def into(table, *more):
            fields = [(f"a{i}", *s.way(table)) for i in range(r.randrange(1, 6))]
            fields = [(f, t + "?" * (empty or r.random() < .2), path) for f, path, t, empty in fields] + [*more]
            types.append(f"type Linked{n}{len(types)} {{ {' '.join(f'{f}: {t}' for f, t, _ in fields)} }}")
            return f"into Linked{n}{len(types) - 1} {{ {', '.join(f'{f}: {path}' for f, _, path in fields)} }}"
        where = lambda t: f" where {s.far(t)}" if r.random() < .7 else ""
        table = lambda: r.choice(some)
        def total():
            t, k = table(), r.choice(["Int", "Decimal<2>", "Float"])
            path = s.way(t, [k])[0]
            if t == "Box" and k == "Int": path = r.choice([path, ".n * .item.n", f"(.item.n + {number()}) * .n"])
            return f"db.{r.choice(['sum', 'avg', 'min', 'max'])}({t} {path}{where(t)})"
        def rows():
            t = table()
            by = {path: empty for path, _, empty in (s.way(t, [*ORDERED, "Color", "Stage"]) for _ in range(r.choice([0, 2])))}
            # No index of MySQL has `none` at the end.
            tests = [f"{path} != none" for path, empty in by.items() if empty and there] + [s.far(t)] * (r.random() < .7)
            where = " where " + " and ".join(tests) if tests else ""
            order = " order " + ", ".join(by) + r.choice(["", " desc"]) if by else ""
            return f"db.all({t} {into(t)}{where}{order} limit {number()}{r.choice(['', ' offset 3'])}).len()"
        def one():
            t = r.choice([*ones])
            return f"db.one({t} {into(t)} where .id == {ones[t]}{f' and {s.far(t)}' if r.random() < .5 else ''}).is_some()"
        def group():
            t = table()
            path, k, empty = s.way(t, ["Text", "Int", "Stage", "Color", "Date"])
            text = ", ".join(["n: count()", f"most: max({s.way(t, ['Int'])[0]})", f"sum: sum({s.way(t, ['Decimal<2>'])[0]})"][:r.randrange(1, 4)])
            types.append(f"type Linked{n}{len(types)} {{ key: {k}{'?' * empty} n: Int{' most: Int?' * ('most' in text)}{' sum: Decimal<2>' * ('sum' in text)} }}")
            return f"db.group({t} into Linked{n}{len(types) - 1} {{ key: {path}, {text} }}{where(t)}{r.choice(['', ' order .n desc'])} limit 9).len()"
        ids = lambda: r.choice(["db.count(Box where .id == id)", "db.count(Box where .item == form.item and .asset == form.asset)", "db.count(Trip where .land == form.land)", "db.count(Label where .id == form.label)", "db.count(Box where .label in [form.label])",
                                "db.count(Land where .id in form.lands)", "db.one(Label where .id == form.label)?.id", "db.one(Asset where .id == form.asset)?.owner", "db.all(Owner where .stage == Stage.Old order .id limit 9).len()"])
        reads = [lambda: f"db.count({(t := table())} where {s.far(t)})", total, rows, one, group, ids]
        saved = lambda: ", ".join([f"text: {s.e('Text', 1)}", "item: form.item"] + r.sample(["asset: form.asset", "land: form.land", "label: none", "upper: id", "stage: Stage.Gone", f"n: {number()}", f"price: {s.e('Decimal<2>', 1)}"], 3))
        sets = lambda: ", ".join(r.sample([".text = .item.name", f".n = .item.n * .n + {number()}", ".item = form.item", ".asset = none", ".land = form.land", ".stage = .asset.owner.stage ?? .stage", ".price = .item.price"], 2))
        writes = [lambda: f"db.insert(Box {{ {saved()} }}).id", lambda: f"db.update(Box where .id == id and {s.far('Box')} set {sets()})", lambda: f"db.update(Box where .n == {number()} set {sets()})", lambda: f"db.delete(Box where .n == {number()} and {s.far('Box')})",
                  lambda: f"(if let made = db.insert(Label {{ id: {s.e('Text', 1)}, title: {s.e('Text', 1)} }}) {{ made.id }} else {{ form.label }})", lambda: f"db.insert(Asset {{ owner: form.owner, name: {s.e('Text', 1)}, n: 1 }}).id", lambda: f"db.insert(Trip {{ land: form.land, n: {number()}, day: {s.e('Date', 1)} }}).n",
                  lambda: f"db.update(Asset where .id == form.asset set .n = .n + 1, .second = {r.choice(['none', 'form.owner'])})", lambda: f"db.one(Box {into('Box')} where .id == id lock).is_some()"]
        if there:
            ids = lambda: r.choice(["db.count(Sale where .id == form.sale)", "db.count(Sale where .shop == form.shop and .item == form.item)", "db.count(Visit where .town == form.town)", "db.count(Town where .id in form.towns)", "db.one(Sale where .id == form.sale)?.shop",
                                    "db.one(Town where .id == form.town)?.upper", "db.count(Place where .shop == form.shop and .town == form.town)", "db.count(Shop where .stage in [Stage.Old] and .town != none)", "db.count(Sale where .box == id or .second == form.shop)"])
            reads[-1] = ids
            put = lambda: ", ".join(["shop: form.shop", f"name: {s.e('Text', 1)}"] + r.sample(["second: form.shop", "item: form.item", "box: id", f"n: {number()}", f"day: {s.e('Date', 1)}"], 2))
            sets = lambda: ", ".join(r.sample([".name = .shop.name ?? .name", f".n = .n + {number()}", ".item = form.item", f".second = {r.choice(['none', '.shop', 'form.shop'])}", f".day = {s.e('Date', 1)}"], 2))
            only = lambda: r.choice([f".n == {number()}", ".id == form.sale", ".shop == form.shop and .shop.score > 1", f".n == {number()} and .shop.town.name contains {s.e('Text', 1)}"])
            writes = [lambda: f"db.insert(Sale {{ {put()} }}).id", lambda: f"db.update(Sale where {only()} set {sets()})", lambda: f"db.delete(Sale where {only()})", lambda: f"db.insert(Shop {{ name: {s.e('Text', 1)}, stage: Stage.Gone, score: 1.5, on: {s.condition(1)}, town: form.town }}).id",
                      lambda: f"(if let made = db.insert(Town {{ id: {s.e('Text', 1)}, name: {s.e('Text', 1)}, n: 1, f: 0.5 }}) {{ made.id }} else {{ form.town }})", lambda: f"db.update(Town where .id == form.town set .n = .n * 2, .f = .f + 0.5, .kind = {r.choice(['none', 'Color.Red'])})",
                      lambda: f"(db.insert(Place {{ shop: form.shop, town: form.town, n: {number()} }}) == none)", lambda: "db.one(Shop where .id == form.shop lock)?.name", lambda: f"db.one(Sale {into('Sale')} where .id == form.sale lock).is_some()"]
        does = "\n  ".join(f"let v{i} = {way()}" for i, way in enumerate(r.sample(r.choice([reads, reads, writes]), 4))) + "\n  return json([v0 == v0])"
        writing = any(w in does for w in ["db.insert(", "db.update(", "db.delete(", " lock)"])
        form = "item: Id<Item>, asset: Id<Asset>, land: Id<Land>, label: Id<Label>, owner: Id<Owner>, lands: [Id<Land>] max 9, shop: Id<Shop>, sale: Id<Sale>, town: Id<Town>, thing: Id<Thing>, towns: [Id<Town>] max 9"
        return "\n".join([*types, f'route POST "/linked/{n}/{{id: Id<Box>}}" access public form {{ {form} }} uses db.read{", db.write" * writing} {{\n  {s.every("form", names(form), does)}\n}}'])
    def stepped(s, n):
        """Changes from one choice to another, where the enum lets it follow."""
        r, after = s.r, {"Fresh": ["Old", "Gone"], "Old": ["Gone", "Fresh"], "Gone": []}
        def change():
            table, id = r.choice([("Box", "id"), ("Owner", "form.owner"), ("Shop", "form.shop")])
            def of(c):
                """What it gets, and which rows that is for. What a visitor sends can be anything, and so can those rows."""
                to, stage, fixed = r.sample(sorted(after), r.choice([1, 1, 1, 2, 3])), [f"{c} {r.choice(['==', '!='])} Stage.{r.choice([*after])}", f"{c} in [Stage.Old, form.stage]"], r.random() < .7
                a, b, z = [f"Stage.{x}" for x in to * 3][:3]
                value = [a, f"(if form.ok {{ {a} }} else {{ {b} }})", f"match form.stage {{ Stage.Fresh => {a}, Stage.Old => {b}, else => {z} }}"][len(to) - 1] if fixed else r.choice(["form.stage", "form.later ?? form.stage", ".later ?? form.stage", *["form.later"] * (c == ".later"), *[".noted ?? .stage", f".noted ?? {a}"] * (table == "Box")])
                before = [x for x in after if fixed and {*after[x]} & {*to}]
                some = r.sample(before, r.randrange(len(before) + 1))
                if some:
                    each = [r.choice([f"{c} == Stage.{x}", f"Stage.{x} == {c}"]) for x in some] + [f"{c} == none"] * (c == ".later" and r.random() < .3)
                    stage = [f"({' or '.join(each)})", f"{c} in [{', '.join(f'Stage.{x}' for x in some)}]"]
                elif fixed: stage = [f"{c} != Stage.{to[0]}", f"not ({c} == Stage.Gone)", f"(.id != {id} or {c} == Stage.Old)", *[f"{c} == none"] * (c == ".later")]
                return f"{c} = {value}", stage
            made = [of(c) for c in r.sample([".stage", ".later"], r.choice([1, 1, 2]))]
            if table == "Box" and r.random() < .3: made.append((f".noted = {r.choice(['.stage', '.later', '.later ?? .stage', 'form.stage', 'form.later', 'none', 'Stage.Fresh'])}", [f".noted == Stage.{r.choice([*after])}"]))
            where = [r.choice([f".id == {id}", f"{id} == .id"])] + [r.choice(ways) for _, ways in made if r.random() < .6] + r.sample([".n / 2 > 3" if table == "Box" else ".score * 2 > 3", f".{'text' if table == 'Box' else 'name'} contains {s.e('Text', 1)}"], r.choice([0, 0, 1, 2]))
            r.shuffle(where)
            return f"db.update({table} where {' and '.join(where)} set {', '.join(v for v, _ in made)})"
        ways = [change] * 3 + [lambda: "form.stage.next().len()", lambda: f"[x for x in Stage.{r.choice([*after])}.next() if x != form.stage].len()", lambda: "db.insert(Label2 { staged: Staged { stage: form.stage, stages: Stage.all() }, stage: form.stage }).stage == form.stage",
                               lambda: f"db.insert(Box {{ text: \"x\", item: form.item, stage: if form.ok {{ Stage.Fresh }} else {{ Stage.Old }}{r.choice(['', ', later: none', ', later: Stage.Gone'])}{r.choice(['', ', noted: form.later', ', noted: form.stage'])} }}).id == id"]
        does = "\n  ".join(f"let v{i} = {r.choice(ways)()}" for i in range(4)) + "\n  return json([v0 == v0])"
        form = "stage: Stage, later: Stage?, ok: Bool, owner: Id<Owner>, shop: Id<Shop>, item: Id<Item>"
        return f'route POST "/stepped/{n}/{{id: Id<Box>}}" access public form {{ {form} }}{" uses db.write" * ("db." in does)} {{\n  {s.every("form", names(form), does)}\n}}'
    def shown(s, n):
        """What people see of others, by columns, by what their account is like, and by a code."""
        r, open = s.r, s.r.random() < .4
        me = "visitor" if open else "me"
        number, text = lambda: s.e("Int", 1), lambda: s.e("Text", 1)
        types = [f"type Shown{n} {{ title: Text n: Int nick: Text? }}", f"type Nick{n} {{ nick: Text n: Int }}"]
        line, nick = f"into Shown{n} {{ title: .title, n: .n, nick: .who.nick }}", f"into Nick{n} {{ nick: .nick, n: .points }}"
        code = lambda: r.choice(["", "", " with form.code"])
        some = lambda: r.choice(["", f" where .n > {number()}", f" where .title contains {text()}", " where .box.item.flag == true", f" where .who.nick == {text()}", f" where .n * {number()} > 3 and .box.land.name != none", f" where (.n == {number()} or .title == {text()}) and .n / 2 > {number()}"])
        reads = [lambda: f"db.count(Sheet for {me}{code()}{some()})", lambda: f"db.all(Sheet for {me}{code()} {line}{some()} order .title, .n desc limit 9).len()", lambda: f"db.one(Sheet for {me} with form.code {line} where .see == form.code).is_some()",
                 lambda: f"db.one(Sheet with form.code where .edit == form.code).is_some()", lambda: f"db.count(Row for {me}{code()} where .sheet == id)", lambda: f"db.all(Row for {me} with form.code where .sheet == id order .id limit 9).len()",
                 lambda: f"db.count(Row for {me} where .who.nick == {text()} and .sheet == id)", lambda: f"db.all(User for {me} {nick}{r.choice(['', f' where .points > {number()}'])} order .nick limit 9).len()", lambda: f"db.one(User for {me} where .id == form.who).is_some()",
                 lambda: f"db.count(User for everyone where .nick == {text()})", lambda: f"(if let sheet = db.one(Sheet for {me} where .id == id) {{ db.count(Row for {me} where .sheet == sheet.id) }} else {{ 0 }})", lambda: "db.count(Row with form.code where .sheet == id)",
                 lambda: f"[p.n for p in db.group(Row for {me} into PerWord {{ text: .text, n: count() }} where .sheet == id limit 9)].sum()"]
        writes = [lambda: f"db.update(Sheet for {me}{code()} where .id == id set .title = {text()})", lambda: "db.update(Sheet with form.code where .edit == form.code set .n = .n + 1, .title = .title)", lambda: "db.delete(Sheet with form.code where .edit == form.code)",
                  lambda: f"db.update(User for {me} where .id == form.who set .admin = {s.condition(1)}, .nick = .nick)", lambda: f"db.delete(User for {me} where .id == form.who)", lambda: f"db.insert(Row for {me} with form.code {{ sheet: id, text: {text()} }}).n",
                  lambda: f"db.update(Row for {me} with form.code where .sheet == id and .n > {number()} set .text = {text()})", lambda: f"db.update(Sheet for {me} where .id == id set .title = {text()}, .secret = \"\")"]
        if not open: writes.append(lambda: f"(db.insert(Sheet for me {{ who: me.id, title: {text()}, see: random.token(), edit: random.token() }}) == none)")
        does = "\n  ".join(f"let v{i} = {way()}" for i, way in enumerate(r.sample(r.choice([reads, writes]), 4))) + "\n  return json(1)"
        uses = ["db.read", *["db.write"] * any(w in does for w in ["db.insert(", "db.update(", "db.delete("]), *["random"] * ("random." in does)]
        return "\n".join([*types, f'route POST "/shown/{n}/{{id: Id<Sheet>}}" access {"public(visitor)" if open else "signed_in(me)"} form {{ code: Text max 60, who: Id<User> }} uses {", ".join(uses)} {{\n  {s.every("form", ["code", "who"], does)}\n}}'])

    def clubs(s, n):
        """The same with rows in the other database, for people whose accounts are in ours."""
        r, open = s.r, s.r.random() < .4
        me = "visitor" if open else "me"
        number, text = lambda: s.e("Int", 1), lambda: s.e("Text", 1)
        line, code = f"into Club{n} {{ title: .title, n: .n, town: .town.name }}", lambda: r.choice(["", "", " with form.code"])
        some = lambda: r.choice(["", f" where .n > {number()}", f" where .title contains {text()}", " where .town.upper.kind == Color.Red", f" where .n * {number()} > 3 and .town.name != none", " where .n == 1 or .title == \"x\"", f" where (.n == {number()} or .title == \"x\") and .n / 2 > 3"])
        reads = [lambda: f"db.count(Club for {me}{code()}{some()})", lambda: f"db.all(Club for {me}{code()} {line}{some()} order .title, .n desc limit 9).len()", lambda: f"db.one(Club for {me} with form.code {line} where .see == form.code).is_some()", lambda: "db.one(Club with form.code where .edit == form.code).is_some()",
                 lambda: f"db.count(Talk for {me}{code()} where .club == id)", lambda: f"db.all(Talk for {me} with form.code where .club == id order .id limit 9).len()", lambda: f"db.count(Talk for {me} where .club.title == {text()} and .club == id)", lambda: f"db.count(Guest for {me} where .club == id and .may)",
                 lambda: f"(if let club = db.one(Club for {me} {line} where .id == id) {{ club.n }} else {{ 0 }})", lambda: f"db.sum(Talk for {me} .n where .club == id)", lambda: f"[p.n for p in db.group(Talk for {me} into PerWord {{ text: .text, n: count() }} where .club == id limit 9)].sum()"]
        writes = [lambda: f"db.update(Club for {me}{code()} where .id == id set .title = {text()})", lambda: "db.update(Club with form.code where .edit == form.code set .n = .n + 1, .title = .title)", lambda: "db.delete(Club with form.code where .edit == form.code)", lambda: f"db.delete(Club for {me} where .id == id)",
                  lambda: f"db.insert(Talk for {me} with form.code {{ club: id, text: {text()} }}).n", lambda: f"db.update(Talk for {me} with form.code where .club == id and .n > {number()} set .text = {text()})", lambda: f"db.update(Club for {me} where .id == id set .title = {text()}, .secret = \"\")", lambda: f"db.delete(Guest for {me} where .club == id)"]
        if not open: writes += [lambda: f"(db.insert(Club for me {{ who: me.id, title: {text()}, see: random.token(), edit: random.token() }}) == none)", lambda: f"(db.insert(Guest for me {{ club: id, person: me.id, may: {s.condition(1)} }}) == none)", lambda: "db.delete(Guest where .person == me.id)"]
        does = "\n  ".join(f"let v{i} = {way()}" for i, way in enumerate(r.sample(r.choice([reads, writes]), 4))) + "\n  return json(1)"
        uses = ["db.read", *["db.write"] * any(w in does for w in ["db.insert(", "db.update(", "db.delete("]), *["random"] * ("random." in does)]
        return f'type Club{n} {{ title: Text n: Int town: Text? }}\nroute POST "/clubs/{n}/{{id: Id<Club>}}" access {"public(visitor)" if open else "signed_in(me)"} form {{ code: Text max 60 }} uses {", ".join(uses)} {{\n  {s.every("form", ["code"], does)}\n}}'

    def jobs(s, n):
        """Jobs that people start, that start others or themselves, and one that runs by itself."""
        r, word = s.r, lambda t: "Id<" in t or "Email" in t or t == "SignedIn"  # these come from somewhere, nobody writes them
        def takes():
            some = r.sample(["Id<Item>", "[Id<Item>]", "Email", "[Email]", "Email?", "Line", "[Line]", "Line?", *BASE, *(f"[{t}]" for t in BASE), *(f"{t}?" for t in BASE)], r.randrange(5))
            return [(s.name(), t) for t in some] + [("me", "SignedIn")] * (r.random() < .3)
        jobs = [(f"job{n}{i}", takes()) for i in range(3)]
        def start(otherwise="return", rests=False):
            fit = [j for j in jobs if all(s.having(t) for _, t in j[1] if word(t))]
            if not fit: return otherwise
            (name, given), when = r.choice(fit), r.choice(["", ", " + s.e("Time", 1)])
            text = f"jobs.start({name}({', '.join(r.choice(s.having(t)) if word(t) else s.e(t, 2, True) for _, t in given)}){when})"
            # A job that always starts itself, and at once, would never rest.
            return f"if {s.condition(1)} {{ {text} }}" if rests and not when else text
        # What a route saves and then answers is only saved here.
        def here(text):
            text, own = re.sub(r"return json\(", lambda _: f"let {s.name()} = (", text), s.name()
            return re.sub(r"(?<![.\w])(item|found)\b", rf"\1_{own}", text)
        def body():
            out, before = [], len(s.scope)
            def new(t, value): v = s.name(); s.scope.append((v, t)); out.append(f"let {v}: {t} = {value}")
            kept = lambda value: f"let {s.name()} = {value}"
            t = r.choice(BASE)
            ways = [lambda: out.append(f"if {s.condition(1)} {{ return }}"), lambda: out.append(f"if {s.condition(1)} {{ return try_later({s.e('Text', 1)}) }}"), lambda: new(t, s.e(t, 2, True)), lambda: new(t, s.e(t + "?", 1) + "?"),
                    lambda: out.append(kept(s.read())), lambda: out.append(here(s.write())), lambda: out.append(here(s.locked())), lambda: out.append(here(s.there(s.write)())), lambda: out.append(start(rests=True)),
                    lambda: out.append(f"log.info({s.e('Text', 1)})"), lambda: out.append(f"mail.send({r.choice(['settings.mail', *s.having('Email')])}, {s.e('Text', 1)}, <p>{{{s.e('Text', 1)}}}</p>)"),
                    lambda: out.append(f"if not near.post(\"/a\", {s.e(r.choice(TYPES), 1)}).ok() {{ return try_later({s.e('Text', 1)}) }}"),
                    *[lambda: out.append(kept(f"db.count({r.choice(['Mine', 'Word', 'Letter', 'Sheet'])} for me)")), lambda: out.append(f"mail.send(me.email, me.nick, <p>{{{s.e('Text', 1)}}}</p>)")] * bool(s.having("SignedIn"))]
            for _ in range(r.randrange(1, 6)): r.choice(ways)()
            del s.scope[before:]
            return out[:out.index("return")] or ["return"] if "return" in out else out
        def uses(text):
            all = {"db.read": r"\bdb\.(one|all|count|sum|avg|min|max|group)\(", "db.write": r"\bdb\.(insert|update|delete)\(| lock\)", "jobs": r"\bjobs\.start\(", "mail": r"\bmail\.send\(", "log": r"\blog\.info\(", "http.write": r"\bnear\.post\("}
            found = [e for e, looks in all.items() if re.search(looks, text)]
            return f" uses {', '.join(found)}" if found else ""
        def code(new, start): text = "\n  ".join(s.within(new, body) if new else body()); return f"{start}{uses(text)} {{\n  {text}\n}}"
        at = lambda: f"at {r.choice(['settings.noon', *PLAIN['TimeOfDay']])} in {r.choice(['settings.home', *PLAIN['Zone']])}"
        often = r.choice([lambda: r.choice(["minute", "hour"]), lambda: f"{r.randrange(1, 1441)} minutes", lambda: f"{r.randrange(1, 25)} hours", lambda: f"month on day {r.randrange(1, 29)} {at()}", lambda: f"{r.choice(['day', 'weekday', 'monday', 'sunday'])} {at()}"])()
        made = [code(new, f"job {name}" + (f"({', '.join(f'{v}: {t}' for v, t in new)})" if new else r.choice(["", "()"]))) for name, new in jobs] + [code([], f"job by_itself{n} every {often}")]
        form = [("l", "Id<Item>"), ("m", "[Id<Item>]"), ("o", "Email"), ("q", "[Email]"), ("r", "Email?"), ("b", "Text")]
        signed = r.random() < .6
        there = [(f"form.{i}", t) for i, t in form] + [("me", "SignedIn")] * signed
        alone = f"jobs.start(by_itself{n}())"
        one = lambda: start(alone)
        many = lambda: f"{(loop := s.loops(1))[0]} {{ {s.within(loop[1], one)} }}"
        begin = "\n  ".join(s.within(there, lambda: [f"if {s.condition(1)} {{ {one()} }}", many(), one(), one(), alone]))
        begin = s.every("form", [i for i, _ in form], begin)
        return "\n".join(made) + f'\nroute POST "/start/{n}" access {"signed_in(me)" if signed else "public"} form {{ {", ".join(f"{i}: {INPUTS[i]}" for i, _ in form)} }} uses jobs {{\n  {begin}\n  return json(1)\n}}'

    def starts(s, n):
        """A program of the server that a job starts, with arguments that a visitor cannot make into an option."""
        r, there = s.r, [("t", "Text"), ("k", "Int"), ("o", "Text?")]
        def argument(after):
            free = lambda: r.choice([s.e("Text", 1), f'"{{{s.e("Text", 1)}}}"', f'"-{{{s.e("Text", 1)}}}"'])
            sure = [lambda: f'"--{r.choice(["", "x", "é"])}{n}"', lambda: s.e("Int", 1), lambda: f'"--a={{{s.e("Text", 1)}}} {{{s.e("Int", 1)}}}"', lambda: f'"a{{{s.e("Text", 1)}}}"', lambda: f'"-{{{s.e("Int", 1)}}}"', lambda: "id", lambda: "settings.mail", lambda: f'if {s.condition(1)} {{ "-a" }} else {{ settings.mail }}']
            return free() if after and r.random() < .6 else r.choice(sure)()
        def begin():
            some = [argument(False) for _ in range(r.randrange(4))] + (['"--"'] + [argument(True) for _ in range(r.randrange(4))]) * (r.random() < .7)
            files = r.choice(["", "", ', { "in.txt": kept.file }', ', { "in.txt": kept.more?, "b_2": kept.file }'])
            start = f"tool.start(id, [{', '.join(some)}], heard{n}, ended{n}{files})"
            more = r.sample([f"tool.tell(id, {s.e('Text', 1)})", f"if {s.condition(1)} {{ tool.close(id) }}"], r.randrange(3))
            return [r.choice([start, f"if {s.condition(1)} {{ {start} }} else {{ tool.stop(id) }}"]), *more]
        ends = ["how.ok()", "how.stopped()", "how.lost()", "how.code() == none", "how.parts() > 0", 'how.file("out.txt") == none']
        def ended(): return [f"if tool.again(how, id, [{', '.join(argument(False) for _ in range(r.randrange(3)))}], heard{n}, ended{n}) {{ return }}"] * (r.random() < .5) + ["let _n = how.tries()", f"log.info({r.choice(['how.why()', 'how.errors()', s.e('Text', 1)])})", f"let _x = [{', '.join(r.sample(ends, 3))}]"]
        nl = "\n  "
        return f"""job begin{n}(id: Id<Item>, t: Text, k: Int, o: Text?, f: Id<Kept>?) uses db.read, programs {{\n  let kept = db.one(Kept where .id == f?)?\n  {nl.join(s.within(there, begin))}\n}}
job heard{n}(id: Id<Item>, part: Int, lines: [Text]) uses log {{ log.info("{{id}} {{part}} {{lines.len()}}") }}
job ended{n}(id: Id<Item>, how: Ended) uses db.read, log, programs {{\n  {nl.join(ended())}\n}}
route POST "/run/{n}/{{id: Id<Item>}}" access signed_in(me) form {{ t: Text max 60 }} uses jobs {{ jobs.start(begin{n}(id, form.t, 1, none, none)) return json(1) }}"""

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
        if "settings.mail" in text or any(f"{n}(" in text for n in s.unset): s.unset.add(name)
        return text
    def route(s, n, kind, uses, write):
        inputs = s.r.sample(sorted(INPUTS), s.r.randrange(1, 5))
        types = [(f"{kind}.{i}", re.sub(r" (min|max) [-\d._]+", "", INPUTS[i])) for i in inputs]
        method = "GET" if kind == "query" else "POST"
        def other(i): return f' as "{s.r.choice(["type", "a b", "é[]"])}-{i}"' if s.r.random() < .2 else ""
        often = f" limit {s.r.randrange(1, 1000)} per {s.r.choice(['minute', 'hour', 'day'])}" if s.r.random() < .2 else ""
        return f'route {method} "/{kind}/{n}" access public{often} {kind} {{ {", ".join(f"{i}: {INPUTS[i]}{other(i)}" for i in inputs)} }}{" uses " + uses if uses else ""} {{\n  {s.every(kind, inputs, s.within(types, write))}\n}}'
    def every(s, kind, inputs, text):
        """These lines, after some that use what they do not: a route has to do something with all that it takes."""
        left = [i for i in inputs if not re.search(rf"\b{kind}\.{i}\b", text)]
        return "".join(f"let {s.name()} = {kind}.{i}\n  " for i in left) + text
    def page(s):
        takes = [("lines", "[Line]"), ("counts", "Map<Text, Int>"), ("on", "Bool"), ("tags", "[Text]")]
        def body():
            loop, new = s.loops(1)
            cells = s.within(new, lambda: "".join(f"<td>{{{n}}}</td>" for n, t in new if t in PLAIN and t not in ("Bool", "Time")) or "<td/>")
            link = f'<a href="/find?q={{{s.e("Text", 1)}}}&n={{{s.e("Int", 1)}}}&day={{{s.e("Date", 1)}}}&tags={{{s.e("[Text]", 1)}}}&kinds={{{s.e("[Color]", 1)}}}">x</a>'
            form = f"""<form action="/find"{s.r.choice(['', ' live'])}><label>q {{{s.e("Text", 1)}}} <input name="q" value={{{s.e("Text", 1)}}}/></label> <label for="n{{{s.e("Int", 0)}}}">n</label> <input name="n" type="number" aria-label="n {{{s.e("Text", 1)}}}"/>
    {{for c in Color.all() {{ <label><input type="checkbox" name="kinds" value={{c}} checked={{{s.condition(1)}}}/> {{c}}</label> }}}} <button>{{{s.e("Int", 1)}}}</button></form>"""
            bars = lambda: f'[Bar {{ label: {s.e("Text", 1)}, value: {s.e("Decimal<2>", 1)}, line: {s.e("Text?", 1, True)} }}]'
            live = s.r.choice(['', ' id="c" live'])
            cage = s.pick(lambda: "", lambda: f'<guest is="chart" title="x {{{s.e("Text", 1)}}}" hidden={{{s.condition(1)}}} takes={{{bars()}}}{live}/>',
                          lambda: f'<form action="/find"><guest is="editor" title="x" takes={{{s.e("Text", 1)}.markup()}} name="q" value={{{s.e("Text", 1)}}}/></form>',
                          lambda: f'<iframe src="https://www.youtube-nocookie.com/embed/{{{s.e("Text", 1)}}}?start={{{s.e("Int", 1)}}}" title={{{s.e("Text", 1)}}}/><p>{{{s.e("Text", 1)}.markup()}}</p>')
            size = lambda: s.e(s.r.choice(["Int", "Float", "Decimal<2>"]), 1)
            shape = lambda: s.pick(lambda: f'<path d="M0 0 {{{size()}}} 9" stroke="currentColor" stroke-width={{{size()}}}/>', lambda: f'<circle cx={{{size()}}} r="1.5" fill="{{{s.e("Text", 1)}}}"/>', lambda: f'<text x="{{{size()}}}">{{{s.e("Text", 1)}}}<tspan fill="#{{{s.e("Text", 1)}}}">x</tspan></text>',
                                   lambda: f'<g class="{{{s.e("Text", 1)}}}" transform="scale({{{size()}}})"><rect width="1" height="2"/></g>')
            again, more = s.loops(1)
            both = lambda: f'{{{again} {{ {s.within(more, shape)} }}}}{{if {s.condition(1)} {{ {shape()} }} else {{ {shape()} }}}}'
            is_live = s.r.choice(['', ' id="d" live', ' role="img"'])
            drawn = s.pick(lambda: "", lambda: f'<svg viewBox="0 0 {{{size()}}} 9"{is_live} aria-label="x {{{s.e("Text", 1)}}}">{shape()}{both()}</svg>',
                           lambda: f'<svg>{{match {s.e("Color", 1)} {{ Color.Red => {shape()}, else => <>{shape()}{shape()}</> }}}}</svg>',
                           lambda: f'<label>x <input list="l1"/></label><datalist id="l{{{s.e("Int", 1)}}}">{{for x in {s.e("[Text]", 1)} {{ <option value={{x}} label="a {{x}}"/> }}}}</datalist>')
            return f"""<>{form}{cage}{drawn}<ul{s.r.choice(['', ' id="all" live'])} class="a {{{s.e("Text", 1)}}}">{{for l in lines {{ <li title={{l.name}} hidden={{{s.condition(1)}}} aria-current={{{s.condition(1)}}}>{{l.price}} {{if let x = l.note {{ x }} else {{ <b>{{l.color}}</b> }}}}</li> }}}}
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
        key = lambda: r.choice(["settings.link_key", "settings.job_key", *(f"({a} ?? settings.link_key)" for a in s.having("SecretKey?")), *s.having("SecretKey"),
            f'settings.app_key.token({{"iss": {t()}, "a/b": {s.e(r.choice([k for k in TYPES if k != "Time"]), 1)}}}, {r.randrange(1, 60)})'])
        ones = lambda: {"authorization": f'"Bearer {{{key()}}}"', "x-api-key": key(), "x-a": f"{t()}.trim()", "x-b-1": f'"n {{{s.e("Int", 1)}}} of {{{t()}}}"', "idempotency-key": f"{t()}.trim()", "x-none": '""'}
        own = lambda: ", {" + ", ".join(f'"{k}": {v}' for k, v in r.sample(sorted((k, v) for k, v in ones().items() if k != "authorization" or not hubs[-1]), r.randrange(4))) + "}" if r.random() < .5 else ""
        hubs = []
        def ask():
            hubs.append(r.random() < .5)  # `hub` says who asks in every call
            if r.random() < .2:
                to, more = f'"to": {r.choice(["form.b", "settings.shop"])}', f'"a b": {t()}'
                return f"talk.{r.choice(['post', 'post_form'])}({path()}, {{{', '.join(r.sample([to, more], 2))}}}{own()})"
            return ("hub" if hubs[-1] else "near") + s.pick(lambda: f".get({path()}{own()})", lambda: f".delete({path()}{own()})", lambda: f".{r.choice(['post', 'put', 'patch'])}({path()}, {s.e(r.choice(TYPES), 1)}{own()})", lambda: f".post_form({path()}, {s.e('Map<Text, Text>', 1)}{own()})")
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
            if answers and r.random() < .5: v = s.name(); out.append(f"let {v} = {answers[0]}.read(Access)?.token"); s.scope.append((v, "SecretKey")); called()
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
        uses = [e for e, words in {"db.read": ["db.one(", "file("], "db.write": ["db.insert(", "db.update("], "http.read": ["hub.get(", "near.get("], "http.write": [f"{h}.{m}(" for h in ("hub", "near", "talk") for m in ("post", "post_form", "put", "patch", "delete")],
                                   "mail": ["mail.send("], "request": ["request.", "cookie.get("], "cookies": ["cookie.set(", "cookie.remove("], "secrets": ["_key.equals(", "settings.link_key", "settings.job_key", "settings.app_key"]}.items() if any(re.search(r"(?<![\w.])" + re.escape(w) if w == "file(" else re.escape(w), text) for w in words)]
        ways = ["stripe", "slack", "standard", '"x-sig"', '"x-sig", "x-time"']
        access = "public" if files or r.random() < .5 else f'signed_by({r.choice(ways)}, settings.{r.choice(["link_key", "job_key"])})'
        takes, name = "{ " + ", ".join(['o: Email as "e-mail"', "b: Text max 9", *files]) + " }", f"Outside{n}"
        text = s.every("form", ["o", "b", *[f.split(":")[0] for f in files]], text)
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
                lambda: f"look{n}({me}, {number()})", lambda: f"db.count(Mine any_owner where {more()})", lambda: f"db.count(Team where {team()})", lambda: f"db.count(Clue where .n == {number()})", lambda: f"db.one(User where .id == {me}.id)?.email",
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
        return [HEAD] + [s.function() for _ in range(8)] + [s.route(n, "query", "db.read", lambda: f"return json({s.read()})") for n in range(5)] + [s.route(n, "query", "db.read", s.several) for n in (5, 6)] + [s.route(n, "form", "db.write", s.write) for n in range(3)] + [s.route(9, "form", "db.read, db.write", s.locked), s.route(9, "query", "", s.reply), s.feed(), s.page(), s.signed(), *map(s.outside, range(3)), *map(s.owned, range(3)), *map(s.allowed, range(3)), *map(s.linked, range(3)), *map(s.stepped, range(2)), *map(s.shown, range(2)),
            *[s.route(n, "query", "db.read", s.there(lambda: f"return json({s.read()})")) for n in range(10, 14)], s.route(14, "query", "db.read", s.there(s.several)), *[s.route(n, "form", "db.write", s.there(s.write)) for n in (10, 11)],
            s.route(12, "form", "db.read, db.write", s.there(s.locked)), s.linked(3, True), s.linked(4, True), *map(s.clubs, range(2)), *map(s.jobs, range(2)), s.starts(0), s.opened()]
    def opened(s):
        """A test that opens pages. Only the compiler looks at these."""
        def step():
            who = s.r.choice(["ann", "bob"])
            return f"as {who} " + s.pick(lambda: "get leads_to", lambda: f'get "/find?q={{{s.e("Text", 1)}}}&n={{{s.e("Int", 1)}}}"', lambda: f'post "/signed" {{ x: {s.e("Text", 1)} }}',
                lambda: f'post "/sent" {{ "e-mail": "a@example.com", parcel: Parcel {{ a: {s.e("Text", 1)}, b: {s.e("Decimal<2>", 1, True)}, c: {s.e("[Color]", 1, True)} }}, all: {s.e("[Int]", 1)}, k: {s.e("Color", 1)}{s.r.choice(["", ", note: none", ", note: " + s.e("Text", 1)])} }}')
        def line(): return s.r.choice(["assert status == 200", "assert text contains html", 'assert leads_to != "" or status < 400'])
        # What only a server sets has no value in a test, also not through a function.
        before, s.scope, all_of_them = s.scope, [], s.functions
        s.functions = [f for f in all_of_them if f[0] not in s.unset]
        # Rows that are there before a page is opened, and values for them.
        fields = {"note": "Text?", "kind": "Color", "days": "[Date]", "zone": "Zone?", "at": "Time", "lang": "Language"}
        def row(): return f"db.insert(Part {{ name: {s.e('Text', 2)}, price: {s.e('Decimal<2>', 2, True)}" + "".join(f", {k}: {s.e(fields[k], 1, True)}" for k in s.r.sample(sorted(fields), s.r.randrange(4))) + " })"
        def new(t): v, value = s.name(), s.e(t, 2, True); s.scope.append((v, t)); return f"let {v}: {t} = {value}"
        def turns(): again, more = s.loops(2); return f"{again} {{ {s.within(more, row)}? }}"
        def person():
            v, mail, word = s.name(), s.r.choice(['"A@example.com"', f'"{{{s.e("Text", 1)}}}@example.com"']), s.r.choice(["none()", f"hash({s.e('Text', 1)})"])
            return f"let {v} = db.insert(User {{ email: {mail}, password: password.{'none()' if s.first else word}, stage: {s.r.choice(['Stage.Old', 'Stage.Gone'])} }})?\n  db.insert(Mine {{ who: {v}.id, name: {s.e('Text', 1)}, n: {s.e('Int', 1)} }})"
        def file(): return s.pick(lambda: f"sample_file({s.e('Text', 1)}, {s.e('Text', 1)})", lambda: f"sample_image({s.e('Text', 1)})")
        def kept(): return f"db.insert(Kept {{ title: {s.e('Text', 1)}, file: {file()}{s.r.choice(['', ', more: ' + file(), ', more: none'])} }})"
        def adds(new_site=False):
            return s.pick(*[kept] * (not new_site), lambda: row() + "?", lambda: new(s.r.choice(TYPES)), turns, person, lambda: f"if {s.condition(1)} {{ {row()}? }} else {{ {row()}? }}", lambda: f"if let {s.name()} = {row()} {{ {row()}? }}",
                          lambda: (lambda v: f"var {v} = {s.e('Int', 1)}\n  {v} = {v} + {s.e('Int', 1)}")(s.name()))
        out = [adds() for _ in range(s.r.randrange(4))] + [step()] + [s.r.choice([step, line])() for _ in range(s.r.randrange(5))]
        if s.r.random() < .3: out += [adds(), step()]
        # What a new site starts with, and a test that has it.
        s.scope, s.first = [], True
        first = [person()] + [adds(True) for _ in range(s.r.randrange(4))]
        s.scope, s.functions, s.first = before, all_of_them, False
        if s.r.random() < .5: out.insert(0, "first_rows")
        return "first_rows {\n  " + "\n  ".join(first) + '\n}\ntest "opened" {\n  ' + "\n  ".join(out) + "\n}"

# ---- judging them ----
def run(args, **more): return subprocess.run(args, capture_output=True, encoding="utf-8", errors="replace", **more)

# How often a condition was made narrower, because no index helps with it. Then it is another program than the one that was meant.
NARROWED = [0]
def judge(dir, text, public=None, indexes=False):
    """What is wrong with a program that should be right, or None. With `indexes`, it gets
    those that the compiler proposes. That advice has to be right too."""
    os.makedirs(dir, exist_ok=True)
    shutil.rmtree(dir + "/public", ignore_errors=True)
    if public: shutil.copytree(public, dir + "/public")
    with open(dir + "/main.opl", "w", encoding="utf-8") as f: f.write(text)
    while True:
        try:
            if indexes: run(["oplang", "check", "--fix", dir], timeout=30)
            r = run(["oplang", "check", "--json", dir], timeout=30)
        except subprocess.TimeoutExpired: return "The compiler does not come to an end."
        with open(dir + "/main.opl", encoding="utf-8") as f: text = f.read()
        if r.returncode not in (0, 1): return "The compiler crashed: " + r.stderr[:900]
        problems = json.loads(r.stdout)["problems"]
        # No index helps with an `or` over several tables. With `and`, one of them is enough.
        lines, before = text.split("\n"), text.split("\n")
        for p in problems:
            # With a text over several lines in it, the `or` is on one of the next, up to where something else starts.
            first = p["start"]["line"] - 1
            i = next((i for i in range(first, len(before)) if " or " in before[i] or i > first and re.match(r"\s*(?:(?:let|return|if|for|route|job|fn)\b|\})", before[i])), 0)
            if indexes and "knows what is in" in p["message"]: lines[i] = lines[i].replace(" or ", " and ")
        if "\n".join(lines) == text: break
        NARROWED[0] += 1
        with open(dir + "/main.opl", "w", encoding="utf-8") as f: f.write("\n".join(lines))
    for p in problems:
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

# What another program can have where ours has this.
THEIRS = {"bigint": ["integer", "bigint", "smallint"], "text": ["varchar(200)", "text", "citext"], "uuid": ["uuid"], "double precision": ["real", "double precision"], "jsonb": ["json", "jsonb"],
          "timestamp with time zone": ["timestamp", "timestamptz"], "text[]": ["varchar(200)[]", "text[]"], "bigint[]": ["integer[]", "bigint[]"], **{f"numeric(38,{n})": [f"numeric(10,{n})", "numeric"] for n in range(13)}}

def tables(code):
    """The SQL that makes the tables like `migrate` does, and what comes after that."""
    out, later, person = [], [], "bigint"
    IDS = {"bigint": "bigint GENERATED ALWAYS AS IDENTITY", "uuid": "uuid DEFAULT gen_random_uuid()", "text": 'text COLLATE "C"'}
    for line in code[code.index("const NEEDS"):].split("\n], gone: ")[0].split("\n"):
        if t := re.match(rf"Table {{ name: {TEXT}, theirs: (\w+), key: Ids {{ name: {TEXT}, sql: {TEXT}, check: (?:None|Some\({TEXT}\)) }}, columns: &\[$", line):
            theirs, key, rule = t[2] == "true", t[4], t[5]
            table = '"' + read(t[1]).replace(".", '"."') + '"'
            if theirs and "." in t[1]: out.append(f"CREATE SCHEMA IF NOT EXISTS {table.split('.')[0]};")
            out.append(f'CREATE TABLE {table} (' + (f'"{read(t[3])}" {THEIRS[key][0] if theirs else IDS[key]} PRIMARY KEY' if key else "") + ");")
            if rule and not theirs: later.append(f"ALTER TABLE {table} ADD CHECK ({read(rule)});")
        elif c := re.match(rf"Column {{ name: {TEXT}, says: {TEXT}, sql: {TEXT}, email: \w+, null: (\w+), unique: (\w+), default: (?:None|Some\({TEXT}\)), check: (?:None|Some\({TEXT}\)), choices: &\[(.*)\], refs: (?:None|Some\((?:Refs {{ table: {TEXT}, id: {TEXT}, theirs: (\w+), cascade: (\w+) }}|OWN_FILE)\)), writes: \w+ }},$", line):
            name, says, kind, null, unique, default, rule, choices, to, id, other, cascade = [x and read(x) for x in c.groups()]
            sql = kind if kind != "text" or other == "true" else 'text COLLATE "C"'
            if theirs: sql = THEIRS[kind][(len(name) + len(table)) % len(THEIRS[kind])] if kind in THEIRS else kind
            if theirs and choices and kind == "text" and len(name) % 2:
                sql = f'"{len(out)} of {name}"'
                out.append(f"CREATE TYPE {sql} AS ENUM ({', '.join(chr(39) + read(x).replace(chr(39), chr(39) * 2) + chr(39) for x in re.findall(TEXT, c[8]))});")
            out.append(f'ALTER TABLE {table} ADD COLUMN "{name}" {sql}{"" if null == "true" else " NOT NULL"}{f" DEFAULT {default}" if default and not theirs else ""};')
            if unique == "true": later.append(f'CREATE UNIQUE INDEX ON {table} ("{name}");')
            if theirs:
                if rule: later.append(f"SELECT count(*) FILTER (WHERE NOT ({rule})) FROM {table} \\g /dev/null")
                continue
            if rule: later.append(f'ALTER TABLE {table} ADD CHECK ({rule});')
            if "OWN_FILE" in line: to, id = "op_file", "id"
            if to and (other != "true" or cascade == "true"): later.append(f'ALTER TABLE {table} ADD FOREIGN KEY ("{name}") REFERENCES "{to}"("{id}");')
            # A default has to follow the rule of its own column.
            if rule and default: later.append(f'SELECT 1 / (CASE WHEN {rule} THEN 1 ELSE 0 END) AS "default of {name}" FROM (SELECT ({default})::{kind} AS "{name}") x \\g /dev/null')
        elif x := re.match(r"\], indexes: &\[(.*)\], uniques: &\[(.*)\], gone: &\[.*\], inserts: \w+, user: .* },$", line):
            later += [f'CREATE INDEX ON {table} {read(i)};' for i in re.findall(TEXT, x[1])] + [f'CREATE UNIQUE INDEX ON {table} ({read(u)});' for u in re.findall(TEXT, x[2])]
            if "user: None" not in line: person = key
        elif not line.startswith(("const NEEDS", "rt::")): return "This test cannot read: " + line
    # Rules look up names and look into lists with functions, which tests/live.py tries out.
    takes = {f: ("text", "text[]", "jsonb") for f in re.findall(r"\bop_(?:zones|languages)_[0-9a-f]{16}\b", code)}
    takes |= {"op_lengths_1": ("text[], low bigint, high bigint", "jsonb, low bigint, high bigint"), "op_addresses_1": ("text[]",), "op_amounts_1": ("jsonb, low numeric, high numeric",)}
    out[:0] = [f"CREATE FUNCTION {f}(v {kind}) RETURNS boolean LANGUAGE sql IMMUTABLE AS 'SELECT true';" for f in sorted(takes) if f in code for kind in takes[f]]
    # The tables of the runtime itself, which tests/live.py and tests/outside.py use.
    out[:0] = [f"CREATE TABLE op_session (token bytea, user_id {person}, expires timestamptz, password bytea);", f"CREATE TABLE op_token (id bigint, hash bytea, user_id {person}, purpose text, expires timestamptz, account bytea);",
                "CREATE TABLE op_file (id bigint PRIMARY KEY, name text, kind text, created timestamptz, data bytea);", "CREATE TABLE op_mail (recipient text, subject text, html text, due timestamptz);",
                "CREATE TABLE op_job (id bigint, name text, input jsonb, starter text, due timestamptz);", "CREATE TABLE op_program (id bigint, name text, whose text, args text[], heard text[], ended text[], starter text, called text[], files bigint[], input text[], closed boolean, parts bigint, tries integer, UNIQUE (name, whose));"]
    return out, later

# What a table in MySQL or MariaDB can have where a program has this.
FOREIGN = {"bigint": ["int", "bigint", "mediumint unsigned"], "text": ["varchar(90)", "varchar(200) character set latin1", "enum('fresh', 'long ago; it''s', 'Gone')"], "uuid": ["char(36)"], "boolean": ["tinyint(1)", "bit(1)"], "double precision": ["double", "float"],
           "date": ["date"], "time without time zone": ["time"], "timestamp with time zone": ["datetime", "timestamp(6)"], **{f"numeric(38,{n})": [f"decimal(12,{n})"] for n in range(13)}}
def abroad(code):
    """The same for tables in other databases: what makes each, and the parts of every query there, by its number."""
    out, table, columns = [], "", []
    if "const AWAY" not in code: return [], {}
    for line in code[code.index("const AWAY"):].split("\n];")[0].split("\n"):
        if t := re.match(rf"Table {{ name: {TEXT}, theirs: true, key: Ids {{ name: {TEXT}, sql: {TEXT}, check: ", line):
            table, columns = '"' + read(t[1]).replace(".", '"."') + '"', [f'"{read(t[2])}" {"bigint auto_increment" if t[3] == "bigint" else FOREIGN[t[3]][0]} primary key'] if t[3] else []
        elif c := re.match(rf"Column {{ name: {TEXT}, says: {TEXT}, sql: {TEXT}, email: \w+, null: (\w+), unique: (\w+), .*choices: &\[(.*)\], refs: ", line):
            name, kinds = read(c[1]), FOREIGN.get(c[3], ["json"])
            kind = kinds[(len(name) + len(table)) % (len(kinds) - (c[3] == "text" and not c[6]))]
            columns.append(f'"{name}" {kind} {"null" if c[4] == "true" else "not null"}{" unique" * (c[5] == "true")}')
        elif x := re.match(r"\], indexes: &\[(.*)\], uniques: &\[(.*)\], gone: &\[.*\], inserts: \w+, user: None },$", line):
            columns += [f"key ({read(i).strip('()')})" for i in re.findall(TEXT, x[1])] + [f"unique key ({read(u)})" for u in re.findall(TEXT, x[2])]
            out.append(f"create table {table} ({', '.join(columns)})")
        elif not line.startswith(("const AWAY", "Away {", "], asks:")): return "This test cannot read: " + line, {}
    return out, {int(q): parts(p) for q, p in re.findall(r"static Q(\d+): Ask = Ask { id: \d+, parts: &\[(.*)\] };", code)}
def parts(text):
    """Text, or what is in its place: `("value", 0)`, `("list", 0)`, `("it",)`, or `("each", 0, any, parts)`."""
    open = [[]]
    for sql, one, list, it, each, any, end in re.findall(rf"Part::Sql\({TEXT}\), |Part::Value\((\d+)\), |Part::List\((\d+)\), |Part::(It), |Part::Each {{ list: (\d+), any: (\w+), parts: &\[|(\] }}, )", text):
        if each: open.append([("each", int(each), any == "true")]); open.append([])
        elif end: inside = open.pop(); open[-2].append((*open.pop()[0], inside))
        else: open[-1].append(("value", int(one)) if one else ("list", int(list)) if list else ("it",) if it else read(sql))
    return open[0]
def written(parts, one, many, it=None):
    """The text of such a query. `one` writes a value, and `many` each value of a list."""
    def write(p):
        if isinstance(p, str): return p
        if p[0] == "value": return one(p[1])
        if p[0] == "it": return it
        if p[0] == "list": return ", ".join(many(p[1])) or "NULL"
        return "(" + ((" OR " if p[2] else " AND ").join(written(p[3], one, many, v) for v in many(p[1])) or str(not p[2])) + ")"
    return "".join(map(write, parts))
def client(which, lines, file):
    """Runs these there, and gives what the database says, and what is wrong: the number for that, the words, and the line."""
    (host, port), lines = MYSQLS[which].split(":"), [f"SET sql_mode = '{SQL_MODE}';", *lines]
    with open(file, "w", encoding="utf-8") as f: f.write("\n".join(lines))
    with open(file, encoding="utf-8") as f: r = run(["mariadb", "--no-defaults", "--comments", "-h", host, "-P", port, "-uroot", "-ptest", "-NB", "--force", "--default-character-set=utf8mb4"], stdin=f)
    wrong = [(int(code), words, lines[int(line) - 1]) for code, line, words in re.findall(r"^ERROR (\d+) (?:\(\w+\) )?at line (\d+)[^:]*: (.*)", r.stderr, re.M)]
    return r.stdout, wrong or ([(0, r.stderr[:500], "")] if r.returncode else [])
MADE = {}  # The tables that this process made last in each of those databases.
def foreign(dir, code):
    """Has both databases look at every query for tables that another program has in there."""
    made, asks = abroad(code)
    if isinstance(made, str): return made
    if len(asks) != code.count(": Ask = Ask {"): return "This test cannot read every query for another database."
    for which in MYSQLS if asks else []:
        name, lines = f"random{os.getpid()}", []
        # Nearly every program has the same ones.
        if MADE.get(which) != made: lines = [f"DROP DATABASE IF EXISTS {name};", f"CREATE DATABASE {name};", f"USE {name};", *[m + ";" for m in made]]
        lines += [f"USE {name};"] + ["PREPARE q FROM '" + written(p, lambda _: "?", lambda _: ["?", "?"], "?").replace("'", "''") + "';" for p in asks.values()]
        # Some name another one that their table is in.
        for other in {m.group(1) for m in (re.match(r'create table "(\w+)"\.', m) for m in made) if m}:
            lines = [f'DROP DATABASE IF EXISTS {name}{other};', f'CREATE DATABASE {name}{other};'] * (len(lines) > 1 + len(asks)) + [l.replace(f'"{other}"."', f'"{name}{other}"."') for l in lines]
        _, wrong = client(which, lines, dir + "/there.sql")
        if wrong: MADE.pop(which, 0); return f"Wrong SQL for {which}: {wrong[0][0]} {wrong[0][1]}\n    {wrong[0][2][:900]}"
        MADE[which] = made

def sql(dir):
    """Makes the tables, and prepares every query."""
    with open(dir + "/.oplang/src/main.rs", encoding="utf-8") as f: code = f.read()
    if isinstance(made := tables(code), str): return made
    if wrong := foreign(dir, code): return wrong
    queries = re.findall(rf"Query = Query {{ id: \d+, sql: {TEXT}, reads: &\[[^\]]*\], writes: &\[[^\]]*\] }};", code)
    if len(queries) != code.count("Query = Query {"): return "This test cannot read every query."
    out = ["BEGIN;", f"CREATE SCHEMA random{os.getpid()}; SET LOCAL search_path = random{os.getpid()}, public;", *made[0], *made[1], *[f"PREPARE q{i} AS {read(q)};" for i, q in enumerate(queries)], "ROLLBACK;"]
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
        if name.startswith("ok"): yield name, shared * (not name.endswith(" (alone)")) + text, None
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
    # Three scripts share it, and run at the same time. While one writes it, no other can start it, and while one
    # runs it, no other can write it. So it is made once, under another name, and gets this name when it is whole.
    if not os.path.exists(stand_in := HOME + "/no-cargo/cargo"):
        with open(mine := f"{stand_in}.{os.getpid()}", "w") as f: f.write("#!/bin/sh\nexit 1\n")
        os.chmod(mine, 0o755); os.replace(mine, stand_in)
    for _ in range(100):
        if run(["psql", "-qd", "postgres", "-c", f"drop database if exists {name}", "-c", f"create database {name}", "-c", f"\\c {name}", "-c", "create extension citext"], env=ENV).returncode == 0: return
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
    for what, check, a, b in [("column", sql, r'sum(\"total\")', r'sum(\"totall\")'), ("column of a row", sql, r'SELECT id, \"code\"', r'SELECT id, \"codee\"'), ("type in a query", sql, r'\"total\" > $1', r'\"code\" > $1'), ("rule", sql, r'(\"code\") <= 20', r'(\"code\") <= '),
                              ("default", sql, "Some(\"'Small'\")", "Some(\"'Smalll'\")"), ("type in Rust", rust, "c_total: Decimal<2>", "c_total: Decimal<3>")]:
        with open(main, "w", encoding="utf-8") as f: f.write(code.replace(a, b, 1))
        if a not in code or not (check(dir) or "").startswith("Wrong"): missed.append(f"A planted mistake was not found: a wrong {what}.")
    # The same with the tables that every random program has.
    if wrong := judge(HOME + "/first", HEAD + '\nroute GET "/far" access public uses db.read { return json(db.count(Shop where .name contains "x" and any(.name contains w for w in ["y", "z"]))) }'): return missed + [f"HEAD: {wrong}"]
    with open(HOME + "/first/.oplang/src/main.rs", encoding="utf-8") as f: code = f.read()
    for a, b in [(r'LOWER(\"full_name\")', r'LOWER(\"full_nam\")'), (r"count(*) FROM \"shops\"", r"count(* FROM \"shops\""), (r'> 0)) IS TRUE)")', r'> 0)) IS TRUE")')]:
        if a not in code or not (foreign(HOME + "/first", code.replace(a, b, 1)) or "").startswith("Wrong SQL for"): missed.append(f"A planted mistake was not found: {b}")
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
    count, found, narrowed, dir = 0, {}, 0, f"{HOME}/{os.getpid()}"
    for n in range(first, sys.maxsize, WORKERS):
        if time.time() > end: return count, found, narrowed
        parts = Writer(random.Random(f"{seed}-{n}")).program()
        count += 1; before = NARROWED[0]
        try: wrong = judge(dir, "\n".join(parts), indexes=True)
        except Exception as e: raise RuntimeError(f"This happened with seed {seed}-{n}") from e
        narrowed += NARROWED[0] > before
        if wrong and about(wrong) not in found: found[about(wrong)] = shorter(dir, parts, wrong)

if __name__ == "__main__":
    seconds, seed = float((sys.argv + ["10"])[1]), (sys.argv + ["", "1"])[2]
    rustc = prepare()
    ready()
    bad = plant()
    # Each of them has databases of its own, and those are empty.
    with Pool(WORKERS, MADE.clear) as pool:
        programs = [] if bad else list(good())
        bad += [f"{name}\n{wrong}" for name, wrong in pool.imap_unordered(check_good, programs) if wrong]
        found, count, narrowed = {}, 0, 0
        if not bad:
            for n, some, less in pool.imap_unordered(check_random, [(n, seed, time.time() + seconds) for n in range(WORKERS)]):
                count, found, narrowed = count + n, {**some, **found}, narrowed + less
    for wrong in bad + list(found.values()): print("FAIL", wrong, "\n")
    if bad: sys.exit("Something is wrong with programs that are not random. Those come first.")
    print(f"{len(programs)} good programs and {count} random ones (seed {seed}, {narrowed} of them with a condition made narrower for an index): " + (f"{len(found)} kinds of problems. The programs above come after HEAD in tests/random_programs.py." if found else "all fine"))
    sys.exit(bool(found))
