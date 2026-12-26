//! Languages, and how dates, times, numbers and amounts are written in them.
use crate::{parse, Buf, Ctx, Date, Put, TimeOfDay};
use std::sync::LazyLock;

/// A language, like `nl` or `pt-PT`, by its place in languages.txt. That is in
/// the order of their names, so this sorts like text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Language(pub u16);

type Text = &'static str;
struct Words {
    tag: Text,
    right_to_left: bool,
    name: Text,
    /// Of a month on its own, and in a date: many languages change the word.
    months: Vec<Text>,
    months_inside: Vec<Text>,
    days: Vec<Text>,
    days_inside: Vec<Text>,
    /// Dates in full, long and short. `{d}` and so on stand for the values.
    dates: [Text; 3],
    clock: Text,
    /// AM and PM, or a word for each hour. Empty if hours go up to 23.
    periods: Vec<Text>,
    number: Digits,
    money: Digits,
    /// Signs of currencies that do not just use their code.
    signs: Vec<(Text, Text)>,
}
struct Digits {
    point: Text,
    group: Text,
    /// Digits in each group but the last one, which has three.
    size: usize,
    /// How many digits there are at least before the first group is split off.
    least: usize,
    /// For more and for less than zero. `#` is the number, and `¤` a currency.
    /// Then the same for a currency with a letter beside the number.
    ways: Vec<Text>,
}

static ALL: LazyLock<Vec<Words>> = LazyLock::new(|| parse::language_lines().map(words).collect());

fn words(line: Text) -> Words {
    let f: Vec<Text> = line.split('\t').collect();
    let list = |n: usize| f[n].split('|').filter(|s| !s.is_empty()).collect::<Vec<_>>();
    // Left out if it is the same as the list before it.
    let inside = |n: usize| if f[n].is_empty() { list(n - 1) } else { list(n) };
    let digits = |n: usize| {
        let d: Vec<Text> = f[n].split('|').collect();
        Digits { point: d[0], group: d[1], size: d[2].parse().unwrap_or(3), least: d[3].parse().unwrap_or(1), ways: d[4..].to_vec() }
    };
    Words {
        tag: f[0],
        right_to_left: f[1] == "rtl",
        name: f[2],
        months: list(3),
        months_inside: inside(4),
        days: list(5),
        days_inside: inside(6),
        dates: [f[7], f[8], f[9]],
        clock: f[10],
        periods: list(11),
        number: digits(12),
        money: digits(13),
        signs: list(14).iter().filter_map(|s| s.split_once('=')).collect(),
    }
}

/// Finds a language by its name. What browsers send can say more than we know:
/// `nl-NL` is `nl`.
pub fn parse_language(s: &str) -> Option<Language> {
    parse::language(s).map(Language)
}

/// Writes a pattern, with values for the names in braces.
fn fill<'a>(cx: &Ctx<'a>, pattern: &str, value: impl Fn(&mut Buf, &str)) -> &'a str {
    let (mut o, mut rest) = (cx.buf(), pattern);
    while let Some((before, (name, after))) = rest.split_once('{').and_then(|(b, r)| Some((b, r.split_once('}')?))) {
        o.push_str(before);
        value(&mut o, name);
        rest = after;
    }
    o.push_str(rest);
    crate::done(o)
}
fn two(o: &mut Buf, n: i64) {
    // Also for a year before 0, which a database can hold.
    let n = n.rem_euclid(100);
    o.push((b'0' + (n / 10) as u8) as char);
    o.push((b'0' + (n % 10) as u8) as char);
}

impl Language {
    fn words(self) -> &'static Words {
        &ALL[usize::from(self.0)]
    }
    /// What its own speakers call it.
    pub fn name(self) -> &'static str {
        self.words().name
    }
    pub(crate) fn tag(self) -> &'static str {
        self.words().tag
    }
    pub(crate) fn right_to_left(self) -> bool {
        self.words().right_to_left
    }
}

impl Date {
    pub fn month_in(self, l: Language) -> &'static str {
        l.words().months[self.civil().1 as usize - 1]
    }
    pub fn weekday_in(self, l: Language) -> &'static str {
        l.words().days[self.weekday() as usize - 1]
    }
    /// `style` is 0 for full, 1 for long and 2 for short.
    pub fn written<'a>(self, cx: &Ctx<'a>, l: Language, style: usize) -> &'a str {
        let ((y, m, d), w) = (self.civil(), l.words());
        fill(cx, w.dates[style], |o, name| match name {
            "d" => d.text(o),
            "dd" => two(o, d),
            "m" => m.text(o),
            "mm" => two(o, m),
            "M" => o.push_str(w.months_inside[m as usize - 1]),
            "W" => o.push_str(w.days_inside[self.weekday() as usize - 1]),
            "yy" => two(o, y),
            _ => y.text(o),
        })
    }
}
impl TimeOfDay {
    pub fn written<'a>(self, cx: &Ctx<'a>, l: Language) -> &'a str {
        let (h, w) = (self.hour(), l.words());
        let twelve = (h + 11) % 12 + 1;
        fill(cx, w.clock, |o, name| match name {
            "h" => twelve.text(o),
            "h2" => two(o, twelve),
            "H" => h.text(o),
            "H2" => two(o, h),
            "p" => o.push_str(w.periods[if w.periods.len() == 2 { usize::from(h >= 12) } else { h as usize }]),
            _ => two(o, self.minute()),
        })
    }
}

impl Digits {
    /// Writes a number with its groups, but without a minus sign.
    fn put(&self, o: &mut Buf, whole: &str, part: Option<&str>) {
        for (i, c) in whole.char_indices() {
            let left = whole.len() - i;
            if i > 0 && left >= 3 && (left - 3).is_multiple_of(self.size) && whole.len() >= 3 + self.least {
                o.push_str(self.group);
            }
            o.push(c);
        }
        if let Some(p) = part {
            o.push_str(self.point);
            o.push_str(p);
        }
    }
    fn write<'a>(&self, cx: &Ctx<'a>, n: impl Put, currency: &str) -> &'a str {
        // What is made last can give back its room, so the answer comes first.
        let (mut o, mut s) = (cx.buf(), cx.buf());
        n.text(&mut s);
        let (minus, digits) = s.strip_prefix('-').map_or((0, s.as_str()), |d| (1, d));
        let (whole, part) = digits.split_once('.').map_or((digits, None), |(w, p)| (w, Some(p)));
        let first = self.ways[0];
        let beside = if first.find('¤') < first.find('#') { currency.chars().next_back() } else { currency.chars().next() };
        let letter = beside.is_some_and(|c| c.is_alphanumeric() || c == '.');
        for c in self.ways[minus + if letter { 2 } else { 0 }].chars() {
            match c {
                '#' => self.put(&mut o, whole, part),
                '¤' => o.push_str(currency),
                c => o.push(c),
            }
        }
        drop(s);
        crate::done(o)
    }
}
/// `1234567.5` in German is `1.234.567,5`.
pub fn format<'a>(cx: &Ctx<'a>, n: impl Put, l: Language) -> &'a str {
    l.words().number.write(cx, n, "")
}
/// An amount in a currency, which is a code like `EUR`. One that is not known
/// stands beside the number as it is.
pub fn money<'a>(cx: &Ctx<'a>, n: impl Put, currency: &str, l: Language) -> &'a str {
    let w = l.words();
    w.money.write(cx, n, w.signs.iter().find(|s| s.0 == currency).map_or(currency, |s| s.1))
}

impl Put for Language {
    fn text(&self, o: &mut Buf) {
        o.push_str(self.tag())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_date, parse_time_of_day, Decimal};

    /// Values with their right answers, which languages.mjs has from Node.js.
    /// A larger set is in the file that OP_SAMPLES names.
    const SAMPLES: &str = include_str!("samples.txt");

    /// A database can hold a day before the year 0, also if no program makes one.
    #[test]
    fn years_before_0() {
        crate::testing(|cx| {
            for l in parse::languages().map(|tag| parse_language(tag).unwrap()) {
                for (day, style) in [(-719_162 - 400, 2), (-719_162 - 40_000, 2), (-719_162 - 400, 0), (3_000_000, 2)] {
                    assert!(!Date(day).written(cx, l, style).is_empty());
                }
            }
        });
    }

    #[test]
    fn writes_like_others_do() {
        let more = std::env::var("OP_SAMPLES").map(|f| std::fs::read_to_string(f).unwrap()).unwrap_or_default();
        let mut wrong = vec![];
        crate::testing(|cx| {
            for line in SAMPLES.lines().chain(more.lines()) {
                let f: Vec<&str> = line.split('\t').collect();
                let l = parse_language(f[0]).unwrap();
                let number = |places: &str, currency: Option<&str>| {
                    let (whole, cents) = (parse::decimal(f[2], 0).map(Decimal::<0>), parse::decimal(f[2], 2).map(Decimal::<2>));
                    let s = match (places == "0", currency) {
                        (true, None) => format(cx, whole.unwrap(), l),
                        (true, Some(c)) => money(cx, whole.unwrap(), c, l),
                        (false, None) => format(cx, cents.unwrap(), l),
                        (false, Some(c)) => money(cx, cents.unwrap(), c, l),
                    };
                    String::from(s)
                };
                let (mine, right): (Vec<String>, &[&str]) = match f[1] {
                    "date" => {
                        let d = parse_date(f[2]).unwrap();
                        ([0, 1, 2].map(|s| d.written(cx, l, s)).into_iter().chain([d.month_in(l), d.weekday_in(l)]).map(String::from).collect(), &f[3..])
                    }
                    "time" => (vec![parse_time_of_day(f[2]).unwrap().written(cx, l).into()], &f[3..]),
                    "number" => (vec![number(f[3], None)], &f[4..]),
                    _ => (vec![number(f[3], Some(f[4]))], &f[5..]),
                };
                if mine != right {
                    wrong.push(format!("{line}\n    made {mine:?}"));
                }
            }
        });
        assert!(wrong.is_empty(), "{} are wrong:\n{}", wrong.len(), wrong[..wrong.len().min(20)].join("\n"));
    }

    #[test]
    fn knows_languages() {
        let tags: Vec<&str> = parse::languages().collect();
        assert!(tags.is_sorted() && tags.len() > 90);
        for (n, tag) in tags.iter().enumerate() {
            let l = parse_language(tag).unwrap();
            let w = l.words();
            assert!(usize::from(l.0) == n && l.tag() == *tag && !l.name().is_empty());
            assert!([w.months.len(), w.months_inside.len()] == [12, 12] && [w.days.len(), w.days_inside.len()] == [7, 7], "{tag}");
            assert!(w.money.ways.len() == 4 && w.number.ways.len() == 2 && [0, 2, 24].contains(&w.periods.len()), "{tag}");
        }
        for (given, tag) in [("NL", "nl"), ("nl-NL", "nl"), ("pt-pt", "pt-PT"), ("pt-BR", "pt"), ("en_GB", "en-GB"), ("zh-Hant-TW", "zh-TW"), ("zh-Hant", "zh-TW"), ("zh-Hans-CN", "zh"), (" fr-ca ", "fr-CA"), ("no", "nb"),
            ("zh-HK", "zh-HK"), ("zh-MO", "zh-HK"), ("zh-Hant-HK", "zh-HK"), ("zh_Hant_MO", "zh-HK"), ("zh-Hans-HK", "zh"), ("zh-SG", "zh"), ("yue-Hant", "zh-TW"),
            ("iw", "he"), ("iw-IL", "he"), ("in-ID", "id"), ("tl", "fil"), ("tl-PH", "fil"), ("mo", "ro"), ("no-NO", "nb"), ("nn-NO", "nn")] {
            assert_eq!(parse_language(given).map(Language::tag), Some(tag), "{given}");
        }
        for given in ["", "-", "xx", "xx-NL", "english", "n", "nl\0", "é", "nl,en;q=0.5"] {
            assert_eq!(parse_language(given), None, "{given}");
        }
        // Few fonts have the large letters of Georgian, which are only for whole words.
        assert_eq!(parse_language("ka").unwrap().name(), "ქართული");
    }

    /// Amounts and dates fill tables with thousands of rows, so what is needed to
    /// make one must not stay behind.
    #[test]
    fn leaves_nothing_behind() {
        let (nl, day, at) = (parse_language("nl").unwrap(), parse_date("2026-12-24").unwrap(), parse_time_of_day("14:30").unwrap());
        type Make<'m> = &'m dyn Fn(&Ctx) -> usize;
        let all: [(&str, Make); 11] = [
            ("format", &|cx| format(cx, Decimal::<2>(123_456_789), nl).len()),
            ("money", &|cx| money(cx, Decimal::<2>(-123_456_789), "EUR", nl).len()),
            ("with_commas", &|cx| crate::with_commas(cx, 123_456_789i64).len()),
            ("a date", &|cx| day.written(cx, nl, 0).len()),
            ("a time", &|cx| at.written(cx, nl).len() + at.am_pm(cx).len()),
            ("iso", &|cx| crate::now().iso(cx).len()),
            ("rfc2822", &|cx| crate::now().rfc2822(cx).len()),
            ("lower", &|cx| crate::lower(cx, "ABC").len()),
            ("upper", &|cx| crate::upper(cx, "abc").len()),
            ("replace", &|cx| crate::replace(cx, "abc", "b", "x").len()),
            ("join", &|cx| crate::join(cx, &["a", "b"], ", ").len()),
        ];
        for (name, make) in all {
            crate::testing(|cx| {
                let length: usize = (0..10_000).map(|_| make(cx)).sum();
                // The arena grows in steps, each twice as large as the one before.
                let took = cx.arena.allocated_bytes();
                assert!(took < 4 * length + 4096, "{name}: {took} bytes for {length}");
            });
        }
    }
}
