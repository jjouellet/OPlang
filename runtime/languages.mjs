// Writes src/languages.txt: how dates, times and amounts look in each language.
//
//   node runtime/languages.mjs > runtime/src/languages.txt
//
// The data is that of the Unicode CLDR, which Node.js has built in. Before it
// writes a language, this formats thousands of values with what it is about to
// write, and compares each of them with what Node.js makes of it.
//
// With `samples`, it writes values with their right answers instead, for a
// test: node runtime/languages.mjs samples > file
const TAGS = `af ar az be bg bn bs ca cs cy da de de-AT de-CH el en en-AU en-CA en-GB en-IE en-IN en-NZ en-ZA es es-AR es-MX es-US et eu fa fi fil fr fr-BE
  fr-CA fr-CH ga gl gu he hi hr hu hy id is it it-CH ja ka kk km kn ko ky lo lt lv mk ml mn mr ms my nb ne nl nl-BE nn pa pl pt pt-PT ro ru si sk sl sq sr sv
  sw ta te th tr uk ur uz vi zh zh-HK zh-TW zu`.split(/\s+/);
const RIGHT_TO_LEFT = ["ar", "fa", "he", "ur"];
const CURRENCIES = Intl.supportedValuesOf("currency");
const UTC = { timeZone: "UTC" };

// The Gregorian calendar and the digits 0 to 9, everywhere.
const plain = (tag) => `${tag}-u-ca-gregory-nu-latn`;
const day = (y, m, d) => new Date(Date.UTC(y, m - 1, d));
// In dates, `format` has a normal space where the data has a narrow one. So do
// all browsers, and that is what people compare with.
const parts = (format, value) => format.formatToParts(value).map((p) => (format instanceof Intl.DateTimeFormat ? { ...p, value: p.value.replaceAll("\u202f", " ") } : p));
const text = (parts) => parts.map((p) => p.value).join("");

function dates(tag) {
  const styles = Object.fromEntries(["full", "long", "short"].map((s) => [s, new Intl.DateTimeFormat(plain(tag), { ...UTC, dateStyle: s })]));
  const alone = (o) => new Intl.DateTimeFormat(plain(tag), { ...UTC, ...o });
  const months = [...Array(12).keys()].map((m) => alone({ month: "long" }).format(day(2026, m + 1, 5)));
  const days = [...Array(7).keys()].map((d) => alone({ weekday: "long" }).format(day(2026, 6, d + 1))); // 1 June 2026 is a Monday.
  const inside = (style, type, value) => parts(styles[style], value).find((p) => p.type === type)?.value;
  const monthsInside = [...Array(12).keys()].map((m) => inside("long", "month", day(2026, m + 1, 5)));
  const daysInside = [...Array(7).keys()].map((d) => inside("full", "weekday", day(2026, 6, d + 1)));
  const patterns = Object.fromEntries(Object.entries(styles).map(([name, f]) => [name, parts(f, day(2026, 3, 5)).map((p) => {
    const digits = /^\d+$/.test(p.value);
    if (p.type === "day") return p.value === "05" ? "{dd}" : "{d}";
    if (p.type === "month") return !digits ? "{M}" : p.value === "03" ? "{mm}" : "{m}";
    if (p.type === "year") return p.value === "2026" ? "{y}" : "{yy}";
    if (p.type === "weekday") return "{W}";
    return p.value;
  }).join("")]));
  const write = (pattern, y, m, d) => {
    const w = (new Date(Date.UTC(y, m - 1, d)).getUTCDay() + 6) % 7, two = (n) => String(n % 100).padStart(2, "0");
    const values = { d, dd: two(d), m, mm: two(m), M: monthsInside[m - 1], y, yy: two(y), W: daysInside[w] };
    return pattern.replace(/\{(\w+)\}/g, (_, k) => values[k]);
  };
  for (let n = 0; n < 1100; n++) {
    const at = new Date(Date.UTC(2023, 0, 1 + n)), [y, m, d] = [at.getUTCFullYear(), at.getUTCMonth() + 1, at.getUTCDate()];
    for (const [name, f] of Object.entries(styles)) same(tag, write(patterns[name], y, m, d), f.format(at));
  }
  return { months, monthsInside, days, daysInside, patterns };
}

function clock(tag) {
  const f = new Intl.DateTimeFormat(plain(tag), { ...UTC, timeStyle: "short" });
  const at = (h, m) => new Date(Date.UTC(2026, 0, 1, h, m));
  const get = (h, type) => parts(f, at(h, 5)).find((p) => p.type === type)?.value;
  const half = parts(f, at(9, 5)).some((p) => p.type === "dayPeriod");
  const pattern = parts(f, at(9, 5)).map((p) => {
    if (p.type === "hour") return (half ? "{h" : "{H") + (p.value === "09" ? "2}" : "}");
    return p.type === "minute" ? "{min}" : p.type === "dayPeriod" ? "{p}" : p.value;
  }).join("");
  // Some languages have more names for parts of the day than two.
  const periods = half ? [...Array(24).keys()].map((h) => get(h, "dayPeriod")) : [];
  for (let n = 0; n < 1440; n++) {
    const h = Math.floor(n / 60), two = (n) => String(n).padStart(2, "0"), twelve = ((h + 11) % 12) + 1;
    const values = { h: twelve, h2: two(twelve), H: h, H2: two(h), min: two(n % 60), p: periods[h] };
    same(tag, pattern.replace(/\{(\w+)\}/g, (_, k) => values[k]), f.format(at(h, n % 60)));
  }
  const simple = periods.every((p, h) => p === periods[h < 12 ? 0 : 12]);
  return { pattern, periods: simple && half ? [periods[0], periods[12]] : periods };
}

// How digits are put into groups, with or without a currency beside them.
function digits(tag, options) {
  const f = (n) => parts(new Intl.NumberFormat(plain(tag), { ...options, minimumFractionDigits: 1, maximumFractionDigits: 1 }), n);
  const find = (n, type) => f(n).find((p) => p.type === type)?.value;
  const whole = f(1234567.5).filter((p) => p.type === "integer").map((p) => p.value.length);
  return { point: find(1.5, "decimal"), group: find(1234567, "group"), minus: find(-1, "minusSign"), second: whole.at(-2), least: find(1234, "group") ? 1 : 2 };
}
const VALUES = [0, 1, -1, 0.05, 12.5, -12.34, 999.99, 1000, -1234.5, 9999.99, 10000, 12345.67, -100000, 123456.7, 1234567.89, -98765432.1, 1234567890.12];
function write(d, value, places) {
  const [whole, part] = Math.abs(value).toFixed(places).split(".");
  let out = whole;
  if (whole.length >= 3 + d.least) {
    const groups = [whole.slice(-3)];
    for (let rest = whole.slice(0, -3); rest; rest = rest.slice(0, -d.second)) groups.unshift(rest.slice(-d.second));
    out = groups.join(d.group);
  }
  return part ? out + d.point + part : out;
}
const negative = (value, places) => value < 0 && Number(Math.abs(value).toFixed(places)) !== 0;

function numbers(tag) {
  const d = digits(tag, {});
  const pattern = parts(new Intl.NumberFormat(plain(tag)), -1).map((p) => (p.type === "integer" ? "#" : p.value)).join("");
  const start = parts(new Intl.NumberFormat(plain(tag)), 1).map((p) => (p.type === "integer" ? "#" : p.value)).join("");
  for (const places of [0, 1, 2, 4]) for (const f = new Intl.NumberFormat(plain(tag), { minimumFractionDigits: places, maximumFractionDigits: places }), rest = [...VALUES]; rest.length;) {
    const value = rest.pop();
    same(tag, (negative(value, places) ? pattern : start).replace("#", write(d, value, places)), f.format(negative(value, places) ? value : Math.abs(value)));
  }
  return { ...d, start, pattern };
}

const letter = (c) => /[\p{L}\p{N}\p{M}.]/u.test(c ?? "");
function money(tag) {
  const d = digits(tag, { style: "currency", currency: "EUR" });
  const symbols = {}, counts = {};
  const all = CURRENCIES.map((currency) => {
    const formats = Object.fromEntries([0, 2].map((n) => [n, new Intl.NumberFormat(plain(tag), { style: "currency", currency, minimumFractionDigits: n, maximumFractionDigits: n })]));
    const f = (value, places = 2) => parts(formats[places], value);
    const pattern = (value) => f(value, 0).map((p) => (p.type === "integer" ? "#" : p.type === "currency" ? "¤" : p.value)).join("");
    return { currency, f, symbol: f(1).find((p) => p.type === "currency").value, up: pattern(1), down: pattern(-1) };
  });
  // Next to a letter there is a space, next to a sign like $ often not.
  const kind = (c) => (letter(c.up.indexOf("¤") < c.up.indexOf("#") ? [...c.symbol].at(-1) : [...c.symbol][0]) ? "letters" : "sign");
  const usual = (which) => {
    const some = all.filter((c) => kind(c) === which);
    // Every symbol can end in a letter, and then there is only one way.
    for (const c of some.length ? some : all) (counts[which] ??= {})[c.up + "\t" + c.down] = (counts[which][c.up + "\t" + c.down] ?? 0) + 1;
    return Object.entries(counts[which]).sort((a, b) => b[1] - a[1])[0][0].split("\t");
  };
  const patterns = { sign: usual("sign"), letters: usual("letters") };
  for (const c of all) {
    // A mark for the writing direction that only this one has is part of it.
    const [before, after] = patterns[kind(c)][0].split("¤");
    c.symbol = c.up.slice(before.length, c.up.length - after.length).replace("¤", c.symbol);
    if (c.symbol !== c.currency) symbols[c.currency] = c.symbol;
    const [up, down] = patterns[kind(c)];
    for (const value of VALUES) for (const places of [0, 2]) {
      const minus = negative(value, places);
      const mine = (minus ? down : up).replace("#", () => write(d, value, places)).replace("¤", () => c.symbol);
      same(`${tag} ${c.currency}`, mine, text(c.f(minus ? value : Math.abs(value), places)));
    }
  }
  return { ...d, symbols, patterns };
}

function same(tag, mine, right) {
  if (mine !== right) throw Error(`${tag}: made ${JSON.stringify(mine)}, not ${JSON.stringify(right)}`);
}
const own = (tag) => {
  const name = new Intl.DisplayNames([tag], { type: "language" }).of(tag);
  // Large letters are only for whole words there, and few fonts have them.
  if (/^\p{Script=Georgian}/u.test(name)) return name;
  return name.charAt(0).toLocaleUpperCase(tag) + name.slice(1);
};
const list = (a) => a.join("|");
const or = (a, b) => (list(a) === list(b) ? "" : list(a));

if (process.argv[2] === "samples") {
  const pick = (all, n) => all[n % all.length];
  let n = 0;
  for (const tag of TAGS) {
    const styles = ["full", "long", "short"].map((s) => new Intl.DateTimeFormat(plain(tag), { ...UTC, dateStyle: s }));
    for (let i = 0; i < 366; i++) {
      const at = new Date(Date.UTC(2024, 0, 1 + i));
      console.log([tag, "date", at.toISOString().slice(0, 10), ...styles.map((f) => f.format(at)), new Intl.DateTimeFormat(plain(tag), { ...UTC, month: "long" }).format(at),
        new Intl.DateTimeFormat(plain(tag), { ...UTC, weekday: "long" }).format(at)].join("\t"));
    }
    const time = new Intl.DateTimeFormat(plain(tag), { ...UTC, timeStyle: "short" });
    for (let i = 0; i < 1440; i += 7) console.log([tag, "time", new Date(i * 60000).toISOString().slice(11, 16), time.format(new Date(i * 60000))].join("\t"));
    for (const value of VALUES) for (const places of [0, 2]) {
      const currency = pick(CURRENCIES, (n += 7)), sure = negative(value, places) ? value : Math.abs(value);
      const f = (o) => new Intl.NumberFormat(plain(tag), { ...o, minimumFractionDigits: places, maximumFractionDigits: places }).format(sure);
      console.log([tag, "number", sure.toFixed(places), places, f({})].join("\t"));
      for (const c of [currency, "EUR", "USD", "CHF", "JPY"]) console.log([tag, "money", sure.toFixed(places), places, c, f({ style: "currency", currency: c })].join("\t"));
    }
  }
} else {
  console.log(`# Made by languages.mjs from the Unicode CLDR ${process.versions.cldr}. Copyright © 1991-2025 Unicode, Inc., see LICENSE-UNICODE.`);
  for (const tag of TAGS) {
    if (Intl.DateTimeFormat.supportedLocalesOf([tag])[0] !== tag) throw Error(`Node.js does not know ${tag}`);
    const [d, c, n, m] = [dates(tag), clock(tag), numbers(tag), money(tag)];
    const how = (x) => [x.point, x.group, x.second, x.least];
    const line = [tag, RIGHT_TO_LEFT.includes(tag) ? "rtl" : "ltr", own(tag), list(d.months), or(d.monthsInside, d.months), list(d.days), or(d.daysInside, d.days),
      d.patterns.full, d.patterns.long, d.patterns.short, c.pattern, list(c.periods), list([...how(n), n.start, n.pattern]), list([...how(m), ...m.patterns.sign, ...m.patterns.letters]),
      Object.entries(m.symbols).map((s) => s.join("=")).join("|")];
    if (line.some((f) => /[\t\n]/.test(f)) || Object.values(m.symbols).some((s) => /[|=]/.test(s))) throw Error(`${tag} has a separator in it`);
    console.log(line.join("\t"));
  }
}
