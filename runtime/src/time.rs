//! Moments, days, times of day, and time zones.
use crate::{parse, percent, Buf, Ctx, Put};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::LazyLock;

const SECOND: i64 = 1_000_000;
const DAY: i64 = 86_400 * SECOND;
/// The first day of the year 1 and the last one of 9999, in days since 1970.
/// Nothing that a program works out leaves these years: a browser, a mail and
/// most other programs could not read such a date.
const FIRST_DAY: i64 = -719_162;
const LAST_DAY: i64 = 2_932_896;
const OUTSIDE: &str = "this date is outside the years 1 to 9999";

/// Microseconds since 1970-01-01 UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time(pub i64);

pub fn now() -> Time {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    Time(d.map(|d| d.as_micros() as i64).unwrap_or(0))
}

/// A moment that a calculation gave, if it is in those years.
#[track_caller]
fn inside(t: Option<i64>) -> Time {
    Time(t.filter(|t| (FIRST_DAY * DAY..(LAST_DAY + 1) * DAY).contains(t)).expect(OUTSIDE))
}

impl Time {
    #[track_caller]
    pub fn plus_seconds(self, n: i64) -> Time {
        inside(n.checked_mul(SECOND).and_then(|n| self.0.checked_add(n)))
    }
    #[track_caller]
    pub fn plus_days(self, n: i64) -> Time {
        self.plus_seconds(n.checked_mul(86_400).expect(OUTSIDE))
    }
    pub fn date(self) -> Date {
        Date(self.0.div_euclid(DAY))
    }
    pub fn hour(self) -> i64 {
        self.time().hour()
    }
    pub fn minute(self) -> i64 {
        self.time().minute()
    }
    pub fn time(self) -> TimeOfDay {
        TimeOfDay(self.0.rem_euclid(DAY))
    }
    pub fn seconds_until(self, t: Time) -> i64 {
        (t.0 - self.0) / SECOND
    }
    pub fn iso<'a>(self, cx: &Ctx<'a>) -> &'a str {
        let s = self.0.rem_euclid(DAY) / SECOND;
        let mut o = cx.buf();
        self.date().text(&mut o);
        let _ = write!(o, "T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60);
        crate::done(o)
    }
    /// `Wed, 23 Dec 2026 14:30:00 +0000`, for feeds and emails.
    pub fn rfc2822<'a>(self, cx: &Ctx<'a>) -> &'a str {
        let mut o = cx.buf();
        self.write_rfc2822(&mut o);
        crate::done(o)
    }
    pub(crate) fn write_rfc2822(self, o: &mut Buf) {
        let ((y, m, d), s) = (self.date().civil(), self.0.rem_euclid(DAY) / SECOND);
        let (day, month) = (&self.date().weekday_name()[..3], &MONTHS[m as usize - 1][..3]);
        let _ = write!(o, "{day}, {d:02} {month} {y:04} {:02}:{:02}:{:02} +0000", s / 3600, s / 60 % 60, s % 60);
    }
    /// The last day of 9999 is over in Tokyo when it still has hours to go here.
    #[track_caller]
    pub fn date_in(self, z: Zone) -> Date {
        inside(self.0.checked_add(z.ahead(self.0))).date()
    }
    pub fn time_in(self, z: Zone) -> TimeOfDay {
        Time(self.0 + z.ahead(self.0)).time()
    }
}

/// A calendar day, as days since 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(pub i64);

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl Date {
    pub fn civil(self) -> (i64, i64, i64) {
        parse::civil(self.0)
    }
    /// Monday is 1, Sunday is 7.
    pub fn weekday(self) -> i64 {
        (self.0 + 3).rem_euclid(7) + 1
    }
    pub fn month_name(self) -> &'static str {
        MONTHS[self.civil().1 as usize - 1]
    }
    pub fn weekday_name(self) -> &'static str {
        WEEKDAYS[self.weekday() as usize - 1]
    }
    #[track_caller]
    pub fn plus_days(self, n: i64) -> Date {
        Date(self.0.checked_add(n).filter(|d| (FIRST_DAY..=LAST_DAY).contains(d)).expect(OUTSIDE))
    }
    /// The same day of another month, or its last day if it is shorter.
    #[track_caller]
    pub fn plus_months(self, n: i64) -> Date {
        let (y, m, d) = self.civil();
        let months = (y * 12 + m - 1).checked_add(n).filter(|m| (12..10_000 * 12).contains(m)).expect(OUTSIDE);
        let (y, m) = (months.div_euclid(12), months.rem_euclid(12) + 1);
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        Date((parse::days(y, m, 1) + d - 1).min(parse::days(ny, nm, 1) - 1))
    }
    pub fn days_until(self, d: Date) -> i64 {
        d.0 - self.0
    }
    /// Midnight UTC at the start of the day.
    pub fn start(self) -> Time {
        Time(self.0 * DAY)
    }
    /// The moment when clocks in `z` show this day and time. On the first day and
    /// the last one, that can be in a year that no program has.
    #[track_caller]
    pub fn at(self, t: TimeOfDay, z: Zone) -> Time {
        let clock = self.start().0 + t.0;
        // No zone is a whole day away from UTC, so these are on both sides of
        // any change of the clocks that matters here.
        let (before, after) = (z.ahead(clock - DAY), z.ahead(clock + DAY));
        // When clocks go back, a time comes twice, and the first one counts.
        // When they go forward, one is skipped: 02:30 becomes 03:30.
        let real = [before, after].into_iter().map(|a| clock - a).filter(|t| t + z.ahead(*t) == clock);
        inside(Some(real.min().unwrap_or(clock - before)))
    }
}

pub fn parse_date(s: &str) -> Option<Date> {
    parse::date(s).map(Date)
}

/// What a clock shows, as microseconds since midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TimeOfDay(pub i64);

impl TimeOfDay {
    pub const fn seconds(n: i64) -> TimeOfDay {
        TimeOfDay(n * SECOND)
    }
    pub fn hour(self) -> i64 {
        self.0 / (3600 * SECOND)
    }
    pub fn minute(self) -> i64 {
        self.0 / (60 * SECOND) % 60
    }
    /// After midnight it starts again at 00:00.
    pub fn plus_minutes(self, n: i64) -> TimeOfDay {
        TimeOfDay((self.0 + n % 1440 * 60 * SECOND).rem_euclid(DAY))
    }
    pub fn minutes_until(self, t: TimeOfDay) -> i64 {
        (t.0 - self.0) / (60 * SECOND)
    }
    pub fn am_pm<'a>(self, cx: &Ctx<'a>) -> &'a str {
        let (h, mut o) = (self.hour(), cx.buf());
        let _ = write!(o, "{}:{:02} {}", (h + 11) % 12 + 1, self.minute(), if h % 24 < 12 { "AM" } else { "PM" });
        crate::done(o)
    }
}

pub fn parse_time_of_day(s: &str) -> Option<TimeOfDay> {
    parse::time_of_day(s).map(TimeOfDay::seconds)
}

/// A time zone, with every change of its clocks, past and planned.
#[derive(Clone, Copy)]
pub struct Zone {
    name: &'static str,
    rules: &'static tz::TimeZoneRef<'static>,
}

impl Zone {
    /// A zone that the compiler has checked.
    pub const fn known(name: &'static str) -> Zone {
        match tzdb_data::find_tz(name.as_bytes()) {
            Some(rules) => Zone { name, rules },
            None => panic!("unknown time zone"),
        }
    }
    pub fn name(self) -> &'static str {
        self.name
    }
    /// How far its clocks are ahead of UTC at a moment, in microseconds.
    fn ahead(self, at: i64) -> i64 {
        let now = self.rules.find_local_time_type(at.div_euclid(SECOND)).expect("no rules for this moment");
        i64::from(now.ut_offset()) * SECOND
    }
}
impl PartialEq for Zone {
    fn eq(&self, o: &Zone) -> bool {
        self.name == o.name
    }
}
impl Eq for Zone {}
impl PartialOrd for Zone {
    fn partial_cmp(&self, o: &Zone) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Zone {
    fn cmp(&self, o: &Zone) -> Ordering {
        self.name.cmp(o.name)
    }
}

/// Old names lead to the zone of today, because not every database knows them.
pub fn parse_zone(s: &str) -> Option<Zone> {
    static ALL: LazyLock<HashMap<&str, Zone>> = LazyLock::new(|| parse::zones().map(|(n, to)| (n, Zone::known(to))).collect());
    ALL.get(s.trim()).copied()
}

/// The zones to choose from.
pub fn zones<'a>(cx: &Ctx<'a>) -> &'a [Zone] {
    let mut l = cx.list();
    l.extend(parse::ZONES.lines().take_while(|n| !n.is_empty()).filter_map(parse_zone));
    l.into_bump_slice()
}

impl Put for Date {
    fn text(&self, o: &mut Buf) {
        let (y, m, d) = self.civil();
        let _ = write!(o, "{y:04}-{m:02}-{d:02}");
    }
}
/// `14:30`. The seconds only show if there are any.
impl Put for TimeOfDay {
    fn text(&self, o: &mut Buf) {
        let _ = write!(o, "{:02}:{:02}", self.hour(), self.minute());
        match self.0 / SECOND % 60 {
            0 => {}
            s => _ = write!(o, ":{s:02}"),
        }
    }
}
impl Put for Zone {
    fn text(&self, o: &mut Buf) {
        o.push_str(self.name)
    }
    fn url(&self, o: &mut Buf) {
        percent(o, self.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_leaves_the_years_1_to_9999() {
        let (first, last) = (parse_date("0001-01-01").unwrap(), parse_date("9999-12-31").unwrap());
        assert_eq!((first.0, last.0), (FIRST_DAY, LAST_DAY));
        assert_eq!((first.plus_days(LAST_DAY - FIRST_DAY), last.plus_days(FIRST_DAY - LAST_DAY)), (last, first));
        assert_eq!((last.plus_months(-9998 * 12 - 11).civil(), first.plus_months(9999 * 12 - 1).civil()), ((1, 1, 31), (9999, 12, 1)));
        assert_eq!((first.start().plus_seconds(0).date(), last.start().plus_seconds(86_399).date(), first.start().plus_days(LAST_DAY - FIRST_DAY).date()), (first, last, last));
        let days: [fn(Date, Date) -> Date; 6] = [|f, _| f.plus_days(-1), |_, l| l.plus_days(1), |f, _| f.plus_months(-1), |_, l| l.plus_months(1), |_, l| l.plus_days(i64::MAX), |f, _| f.plus_months(i64::MIN)];
        let times: [fn(Time, Time) -> Time; 5] = [|f, _| f.plus_seconds(-1), |_, l| l.plus_seconds(86_400), |_, l| l.plus_days(1), |f, _| f.plus_days(i64::MIN), |f, _| f.plus_seconds(i64::MAX)];
        for (n, f) in days.iter().enumerate() {
            assert!(std::panic::catch_unwind(|| f(first, last)).is_err(), "day {n}");
        }
        for (n, f) in times.iter().enumerate() {
            assert!(std::panic::catch_unwind(|| f(first.start(), last.start())).is_err(), "time {n}");
        }
    }

    #[test]
    fn every_zone_is_known() {
        for (name, to) in parse::zones() {
            assert_eq!(parse_zone(name).map(Zone::name), Some(to));
            assert!(parse_zone(to).is_some_and(|z| z.name() == to), "{to}");
            // The library knows the old name too, and has the same rules for it.
            for day in (0..parse::days(2045, 1, 1)).step_by(91) {
                assert_eq!(Zone::known(name).ahead(day * DAY), Zone::known(to).ahead(day * DAY), "{name} {day}");
            }
        }
        // Names without a place, like EST, ignore daylight saving time.
        let all = tzdb_data::TZ_NAMES.iter().filter(|n| n.contains('/') || **n == "UTC").count();
        assert_eq!(all, parse::zones().count(), "zones.txt does not match the library");
        for n in ["EST", "GMT", "Factory", "", "Europe", "Europe/Nowhere", "europe/paris", "Asia/Calcutta Asia/Kolkata", "../etc/passwd"] {
            assert!(parse_zone(n).is_none(), "{n}");
        }
    }

    #[test]
    fn clocks_change() {
        let ny = Zone::known("America/New_York");
        let at = |d: &str, t: &str, z: Zone| parse_date(d).unwrap().at(parse_time_of_day(t).unwrap(), z);
        let utc = |d: &str, t: &str| at(d, t, Zone::known("UTC"));
        for (day, clock, moment) in [
            ("2026-01-15", "12:00", "17:00"),
            ("2026-07-15", "12:00", "16:00"),
            // Skipped, so it moves along: 03:30 summer time.
            ("2026-03-08", "02:30", "07:30"),
            ("2026-03-08", "03:00", "07:00"),
            // Comes twice. The first is still summer time.
            ("2026-11-01", "01:30", "05:30"),
            ("2026-11-01", "02:00", "07:00"),
        ] {
            assert!(at(day, clock, ny) == utc(day, moment), "{day} {clock}");
        }
        // Samoa skipped a whole day.
        let apia = at("2011-12-30", "12:00", Zone::known("Pacific/Apia"));
        assert_eq!((apia.date_in(Zone::known("Pacific/Apia")), apia.date()), (parse_date("2011-12-31").unwrap(), parse_date("2011-12-30").unwrap()));
        let kathmandu = utc("2026-12-31", "20:00").date_in(Zone::known("Asia/Kathmandu"));
        assert_eq!(kathmandu, parse_date("2027-01-01").unwrap());
        assert!(utc("2026-12-31", "20:00").time_in(Zone::known("Asia/Kathmandu")) == parse_time_of_day("01:45").unwrap());
    }

    /// The first and the last days that a program can read, and all others.
    #[test]
    fn clocks_work_in_every_year() {
        for (_, name) in parse::zones() {
            let z = Zone::known(name);
            for day in [(1, 1, 1), (1, 1, 2), (1582, 10, 15), (1850, 6, 15), (9999, 12, 30), (9999, 12, 31)].map(|(y, m, d)| Date(parse::days(y, m, d))) {
                for clock in [0, 12 * 3600 * SECOND, DAY - 1].map(TimeOfDay) {
                    // On the first and the last day, that moment can be in a year before or
                    // after them, and then there is none.
                    let real = Some(day.0 * DAY + clock.0 - z.ahead(day.0 * DAY)).filter(|t| (FIRST_DAY * DAY..(LAST_DAY + 1) * DAY).contains(t));
                    assert!(real.is_some() || [FIRST_DAY, LAST_DAY].contains(&day.0), "{name}");
                    let t = std::panic::catch_unwind(|| day.at(clock, z)).ok();
                    assert_eq!(t, real.map(Time), "{name}");
                    assert!(t.is_none_or(|t| (t.date_in(z), t.time_in(z)) == (day, clock)), "{name}");
                }
            }
            for far in [i64::MIN, i64::MAX] {
                assert!(z.ahead(far).abs() < DAY, "{name}");
            }
        }
    }

    #[test]
    fn zones_stay_in_the_years_1_to_9999_too() {
        let (first, last) = (Date(FIRST_DAY), Date(LAST_DAY));
        let (tokyo, ny) = (Zone::known("Asia/Tokyo"), Zone::known("America/New_York"));
        // Tokyo was 9:18:59 ahead then, and New York will be 5 hours behind.
        let (early, late) = (TimeOfDay::seconds(9 * 3600 + 18 * 60 + 59), TimeOfDay::seconds(19 * 3600));
        assert_eq!((first.at(early, tokyo), last.at(late.plus_minutes(-1), ny)), (first.start(), last.start().plus_seconds(86_340)));
        assert_eq!((first.start().date_in(tokyo), last.start().plus_seconds(86_399).date_in(ny)), (first, last));
        assert_eq!((first.start().plus_seconds(4 * 3600 + 56 * 60 + 2).date_in(ny), last.start().plus_seconds(15 * 3600 - 1).date_in(tokyo)), (first, last));
        let moments: [&dyn Fn() -> Time; 4] = [&|| first.at(TimeOfDay(0), tokyo), &|| first.at(TimeOfDay(early.0 - 1), tokyo), &|| last.at(late, ny), &|| last.at(TimeOfDay::seconds(23 * 3600), ny)];
        let days: [&dyn Fn() -> Date; 3] = [&|| first.start().date_in(ny), &|| first.start().plus_seconds(4 * 3600 + 56 * 60 + 1).date_in(ny), &|| last.start().plus_seconds(15 * 3600).date_in(tokyo)];
        for (n, f) in moments.iter().enumerate() {
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err(), "moment {n}");
        }
        for (n, f) in days.iter().enumerate() {
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err(), "day {n}");
        }
    }

    /// There and back again, for every zone, at every hour around its changes.
    #[test]
    fn clocks_agree_both_ways() {
        for (_, name) in parse::zones() {
            let z = Zone::known(name);
            for day in (parse::days(1965, 1, 1)..parse::days(2045, 1, 1)).step_by(29) {
                let t = Time(day * DAY + day % 24 * 3600 * SECOND);
                let back = t.date_in(z).at(t.time_in(z), z);
                // Only a time that comes twice can lead to an earlier moment.
                let same = back.0 + z.ahead(back.0) == t.0 + z.ahead(t.0);
                assert!(back == t || back < t && same, "{name} {day}");
            }
        }
    }
}
