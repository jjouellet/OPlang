//! Exact numbers, for money.
use crate::{quoted, Buf, Ctx, Order, Put, ToJson};
use bytes::{BufMut, BytesMut};
use std::error::Error;
use std::fmt;
use std::ops::{Add, Neg, Sub};
use tokio_postgres::types::{to_sql_checked, FromSql, IsNull, ToSql, Type};

/// A number with `N` decimals, counted in its smallest unit. The compiler keeps
/// track of `N`, so nothing is ever rounded without being asked for.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decimal<const N: u32>(pub i128);

const fn unit(n: u32) -> i128 {
    10i128.pow(n)
}

/// `a / b`, rounded to a whole number. Halves go away from zero.
#[track_caller]
fn divide(a: i128, b: i128) -> i128 {
    let (whole, rest) = (a / b, (a % b).abs());
    whole + if rest >= b.abs() - rest { a.signum() * b.signum() } else { 0 }
}

impl<const N: u32> Decimal<N> {
    /// The same number with more decimals.
    #[track_caller]
    pub fn to<const M: u32>(self) -> Decimal<M> {
        Decimal(self.0 * unit(M - N))
    }
    #[track_caller]
    pub fn round<const M: u32>(self) -> Decimal<M> {
        if M >= N { self.to() } else { Decimal(divide(self.0, unit(N - M))) }
    }
    /// The compiler makes sure that `R` is `N + M`.
    #[track_caller]
    pub fn times<const M: u32, const R: u32>(self, by: Decimal<M>) -> Decimal<R> {
        Decimal(self.0 * by.0)
    }
    /// Keeps `R` decimals. Only for what cannot be zero.
    #[track_caller]
    pub fn divide<const M: u32, const R: u32>(self, by: Decimal<M>) -> Decimal<R> {
        Decimal(if R + M >= N { divide(self.0 * unit(R + M - N), by.0) } else { divide(self.0, by.0 * unit(N - R - M)) })
    }
    /// The same for what can be zero. Then there is no answer.
    #[track_caller]
    pub fn over<const M: u32, const R: u32>(self, by: Decimal<M>) -> Option<Decimal<R>> {
        if by.0 == 0 { None } else { Some(self.divide(by)) }
    }
    /// The Float that is closest.
    pub fn to_float(self) -> f64 {
        // A Float holds both of these exactly, so only the result is rounded.
        if self.0.unsigned_abs() <= 1 << 53 && N <= 22 { self.0 as f64 / unit(N) as f64 } else { self.to_string().parse().expect("a number") }
    }
}
impl Decimal<0> {
    #[track_caller]
    pub fn to_int(self) -> i64 {
        self.0.try_into().expect("this number is too large for an Int")
    }
}
/// Rounds like the database does: it goes by the 15 digits that every Float
/// holds, so 1.005 becomes 1.01, although the Float is a little less than that.
#[track_caller]
pub fn float_to_decimal<const N: u32>(f: f64) -> Decimal<N> {
    assert!(f.is_finite(), "this number is too large for a Decimal");
    let text = format!("{f:.14e}");
    let (digits, exponent) = text.split_once('e').expect("a number");
    let digits = digits.bytes().filter(u8::is_ascii_digit).fold(0, |n, b| n * 10 + i128::from(b - b'0'));
    // The 15 digits stand for `digits` times ten to the power of this.
    let shift = exponent.parse::<i64>().expect("a number") - 14 + i64::from(N);
    let n = match shift {
        _ if digits == 0 => 0,
        0..=22 => digits * unit(shift as u32),
        23.. => panic!("this number is too large for a Decimal"),
        -15..=-1 => divide(digits, unit(-shift as u32)),
        _ => 0,
    };
    assert!(n < unit(37), "this number is too large for a Decimal");
    Decimal(if f < 0.0 { -n } else { n })
}
pub fn int_to_decimal<const N: u32>(n: i64) -> Decimal<N> {
    Decimal(i128::from(n) * unit(N))
}
pub fn parse_decimal<const N: u32>(s: &str) -> Option<Decimal<N>> {
    crate::parse::decimal(s, N).ok().map(Decimal)
}

impl<const N: u32> Add for Decimal<N> {
    type Output = Self;
    #[track_caller]
    fn add(self, o: Self) -> Self {
        Decimal(self.0 + o.0)
    }
}
impl<const N: u32> Sub for Decimal<N> {
    type Output = Self;
    #[track_caller]
    fn sub(self, o: Self) -> Self {
        Decimal(self.0 - o.0)
    }
}
impl<const N: u32> Neg for Decimal<N> {
    type Output = Self;
    #[track_caller]
    fn neg(self) -> Self {
        Decimal(-self.0)
    }
}

/// `1234.5` becomes `1,234.5`.
pub fn with_commas<'a>(cx: &Ctx<'a>, n: impl Put) -> &'a str {
    let (mut o, mut s) = (cx.buf(), cx.buf());
    n.text(&mut s);
    let whole = s.find('.').unwrap_or(s.len());
    for (i, c) in s.char_indices() {
        if i < whole && (whole - i).is_multiple_of(3) && i > 0 && !s[..i].ends_with('-') {
            o.push(',');
        }
        o.push(c);
    }
    drop(s);
    crate::done(o)
}

impl<const N: u32> fmt::Display for Decimal<N> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (n, unit) = (self.0.unsigned_abs(), unit(N) as u128);
        let sign = if self.0 < 0 { "-" } else { "" };
        match N {
            0 => write!(f, "{sign}{n}"),
            _ => write!(f, "{sign}{}.{:0w$}", n / unit, n % unit, w = N as usize),
        }
    }
}
impl<const N: u32> fmt::Debug for Decimal<N> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{self}")
    }
}
impl<const N: u32> Put for Decimal<N> {
    fn text(&self, o: &mut Buf) {
        let _ = fmt::Write::write_fmt(o, format_args!("{self}"));
    }
}
/// As text, because many programs would read a number as an inexact one.
impl<const N: u32> ToJson for Decimal<N> {
    fn json(&self, o: &mut Buf, _: bool) {
        quoted(self, o)
    }
}
impl<const N: u32> Order for Decimal<N> {
    fn order(&self, o: &Self) -> std::cmp::Ordering {
        self.cmp(o)
    }
}

// ---- database ---------------------------------------------------------------

/// Postgres sends groups of four digits. `weight` says how many groups after
/// the first one come before the decimal point.
impl<const N: u32> ToSql for Decimal<N> {
    fn to_sql(&self, _: &Type, out: &mut BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        let (n, unit) = (self.0.unsigned_abs(), unit(N) as u128);
        let (mut whole, mut part) = (n / unit, n % unit * 10u128.pow((4 - N % 4) % 4));
        let mut groups = Vec::with_capacity(16);
        for _ in 0..N.div_ceil(4) {
            groups.push((part % 10_000) as i16);
            part /= 10_000;
        }
        let after = groups.len();
        while whole > 0 {
            groups.push((whole % 10_000) as i16);
            whole /= 10_000;
        }
        out.put_i16(groups.len() as i16);
        out.put_i16(groups.len() as i16 - after as i16 - 1);
        out.put_u16(if self.0 < 0 { 0x4000 } else { 0 });
        out.put_u16(N as u16);
        groups.iter().rev().for_each(|g| out.put_i16(*g));
        Ok(IsNull::No)
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::NUMERIC
    }
    to_sql_checked!();
}
impl<'r, const N: u32> FromSql<'r> for Decimal<N> {
    fn from_sql(_: &Type, raw: &'r [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        let mut all = raw.as_chunks().0.iter().map(|b| i16::from_be_bytes(*b));
        let (Some(count), Some(weight), Some(sign), Some(_)) = (all.next(), all.next(), all.next(), all.next()) else {
            return Err("a number is cut off".into());
        };
        if !matches!(sign, 0 | 0x4000) || all.len() != usize::try_from(count)? {
            return Err("this is not a normal number".into());
        }
        let mut n = 0i128;
        for (i, group) in (0..).zip(all) {
            // What one of this group is worth, as a power of ten of our unit.
            let power = 4 * (i32::from(weight) - i) + N as i32;
            let (by, group) = (10i128.checked_pow(power.unsigned_abs()), i128::from(group));
            let part = match by {
                _ if group == 0 => Some(0),
                Some(by) if power >= 0 => group.checked_mul(by),
                Some(by) if group % by == 0 => Some(group / by),
                _ => return Err(format!("a number has more than {N} decimals").into()),
            };
            n = part.and_then(|p| n.checked_add(p)).ok_or("a number is too large")?;
        }
        Ok(Decimal(if sign == 0 { n } else { -n }))
    }
    fn accepts(t: &Type) -> bool {
        *t == Type::NUMERIC
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d<const N: u32>(s: &str) -> Decimal<N> {
        parse_decimal(s).unwrap()
    }

    #[test]
    fn floats_round_like_the_database() {
        let cents = |f: f64| float_to_decimal::<2>(f).0;
        let got = [1.005, 0.285, 2.675, -1.005, 0.1 + 0.2, 1e-20, -0.0, 0.005, 0.004999, 123456789.125, 1e15, 0.2849999999999999].map(cents);
        assert_eq!(got, [101, 29, 268, -101, 30, 0, 0, 1, 0, 12345678913, 10i128.pow(17), 29]);
        assert_eq!((float_to_decimal::<0>(2.5).0, float_to_decimal::<0>(-0.5).0, float_to_decimal::<0>(0.49).0, float_to_decimal::<6>(1.0000005).0), (3, -1, 0, 1_000_001));
        assert_eq!((cents(1e34), cents(-1e34), float_to_decimal::<38>(0.05).0), (10i128.pow(36), -(10i128.pow(36)), 5 * 10i128.pow(36)));
        for too_large in [1e35, -1e35, f64::NAN, f64::INFINITY, f64::MAX] {
            assert!(std::panic::catch_unwind(|| cents(too_large)).is_err(), "{too_large}");
        }
    }

    #[test]
    fn sums_are_exact() {
        assert_eq!((0..1000).fold(d::<2>("0"), |a, _| a + d("0.10")), d("100"));
        assert_eq!(d::<2>("19.99").times::<2, 4>(d("0.21")), d("4.1979"));
        assert_eq!(d::<2>("19.99").times::<0, 2>(int_to_decimal(3)), d("59.97"));
        assert_eq!((d::<2>("-0.05").to_string(), d::<0>("-12").to_string(), d::<3>("0").to_string()), ("-0.05".into(), "-12".into(), "0.000".into()));
        assert_eq!((d::<2>("0.29").to_float(), float_to_decimal::<2>(-2.5), int_to_decimal::<2>(-3)), (0.29, d("-2.50"), d("-3.00")));
        for s in ["-43195545904.22555", "910317764672.003", "9007199254.740993", "0.000001", "99999999999999999999999999999999.999999"] {
            assert_eq!(d::<6>(s).to_float(), s.parse::<f64>().unwrap(), "{s}");
        }
    }

    #[test]
    fn halves_go_away_from_zero() {
        for (n, to) in [("2.345", "2.35"), ("-2.345", "-2.35"), ("2.344", "2.34"), ("-2.344", "-2.34"), ("0.005", "0.01"), ("-0.004", "0.00"), ("9.995", "10.00")] {
            assert_eq!(d::<3>(n).round::<2>().to_string(), to);
        }
        assert_eq!((d::<1>("0.5").round::<0>().to_int(), d::<2>("1.5").round::<4>().to_string()), (1, "1.5000".into()));
        for (a, b, to) in [("10", "3", "3.33"), ("20", "3", "6.67"), ("-20", "3", "-6.67"), ("20", "-3", "-6.67"), ("0.01", "2", "0.01"), ("1", "-8", "-0.13")] {
            assert_eq!(d::<2>(a).divide::<0, 2>(d(b)).to_string(), to, "{a} / {b}");
        }
        assert_eq!((d::<6>("1.000001").divide::<0, 2>(d("1")), d::<0>("1").divide::<4, 3>(d("0.0003"))), (d::<2>("1"), d::<3>("3333.333")));
        assert_eq!((d::<2>("20").over::<0, 2>(d("3")), d::<2>("20").over::<2, 2>(d("-0.00")), d::<2>("0").over::<0, 0>(d("0"))), (Some(d::<2>("6.67")), None, None));
        assert_eq!(divide(i128::MAX, i128::MAX - 1), 1);
    }

    #[test]
    fn as_postgres_sends_it() {
        fn both<const N: u32>(s: &str) -> Vec<u8> {
            let mut out = BytesMut::new();
            let n = d::<N>(s);
            n.to_sql(&Type::NUMERIC, &mut out).unwrap();
            assert_eq!(Decimal::<N>::from_sql(&Type::NUMERIC, &out).unwrap(), n);
            out.to_vec()
        }
        assert_eq!(both::<2>("19.99"), [0, 2, 0, 0, 0, 0, 0, 2, 0, 19, 0x26, 0xac]);
        assert_eq!(both::<1>("-10000.5"), [0, 3, 0, 1, 0x40, 0, 0, 1, 0, 1, 0, 0, 0x13, 0x88]);
        let largest = "9".repeat(26);
        for s in ["0", "0.0001", "-0.9999", "1", "9999", "10000", "123456789.000000000001", &format!("{largest}.999999999999"), &format!("-{largest}")] {
            both::<12>(s);
        }
        both::<0>(&"9".repeat(38));
        both::<5>("-12345.6789");
        let read = |raw: &[u8]| Decimal::<2>::from_sql(&Type::NUMERIC, raw).map_err(|e| e.to_string());
        // How Postgres writes 0, and 1.5 from a column with more decimals.
        assert_eq!(read(&[0; 8]), Ok(d("0")));
        assert_eq!(read(&[0, 2, 0, 0, 0, 0, 0, 9, 0, 1, 0x13, 0x88]), Ok(d("1.5")));
        assert!(read(&[0, 1, 0xff, 0xff, 0, 0, 0, 4, 0, 1]).unwrap_err().contains("more than 2 decimals"));
        for raw in [&[0, 0, 0, 0, 0xc0, 0, 0, 0][..], &[0, 0, 0, 0, 0xd0, 0, 0, 0], &[0, 2, 0, 0, 0, 0, 0, 0, 0, 1], &[0, 1, 0x7f, 0xff, 0, 0, 0, 0, 0, 1], &[0, 1], &[]] {
            assert!(read(raw).is_err(), "{raw:?}");
        }
    }
}
