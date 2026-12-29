//! Numbers with many more digits than are ever seen, so that what is seen is exact: `0.1 + 0.2` is `0.3`.

use astro_float_num::{BigFloat, Consts, Radix, RoundingMode, Sign};
use std::cell::RefCell;
use std::cmp::Ordering;

/// Bits of every number: about seventy-seven digits.
const BITS: usize = 256;
const ROUND: RoundingMode = RoundingMode::ToEven;
/// Digits that are lost on the way before a difference counts as nothing.
const NOISE: i32 = 60;

thread_local! {
    static CONSTS: RefCell<Consts> = RefCell::new(Consts::new().expect("there is memory for the constants"));
}

fn with<T>(f: impl FnOnce(&mut Consts) -> T) -> T {
    CONSTS.with_borrow_mut(f)
}

/// Why something has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Something divided by zero.
    Zero,
    /// Zero divided by zero, and the like.
    Undefined,
    /// The logarithm of a negative number, and the like.
    Invalid,
    /// It has too many digits.
    Overflow,
}

pub type Answer = Result<Num, Trouble>;

#[derive(Clone, Debug)]
pub struct Num(BigFloat);

impl Default for Num {
    fn default() -> Self {
        Self::from(0)
    }
}

impl From<i64> for Num {
    fn from(n: i64) -> Self {
        Self(BigFloat::from_i64(n, BITS))
    }
}

impl From<i32> for Num {
    fn from(n: i32) -> Self {
        Self::from(n as i64)
    }
}

impl PartialEq for Num {
    fn eq(&self, other: &Self) -> bool {
        self.order(other) == Ordering::Equal
    }
}

/// Numbers beyond this are too large to be worth anything, as in the calculator of Windows.
const LARGEST: i32 = 9999;

impl Num {
    pub fn parse(text: &str) -> Option<Self> {
        let n = with(|c| BigFloat::parse(text, Radix::Dec, BITS, ROUND, c));
        (!n.is_nan() && !n.is_inf()).then_some(Self(n))
    }

    pub fn from_f64(n: f64) -> Self {
        // By its shortest decimal form: 0.1 is one tenth and not the nearest binary number.
        Self::parse(&format!("{n:e}")).unwrap_or_default()
    }

    pub fn to_f64(&self) -> f64 {
        let (negative, digits, power) = self.digits(20);
        let text: String = digits.iter().map(|d| (b'0' + d) as char).collect();
        let n: f64 = format!("0.{text}e{power}").parse().unwrap_or(f64::NAN);
        if negative { -n } else { n }
    }

    pub fn pi() -> Self {
        Self(with(|c| c.pi(BITS, ROUND)))
    }

    pub fn e() -> Self {
        Self(with(|c| c.e(BITS, ROUND)))
    }

    fn check(n: BigFloat) -> Answer {
        if n.is_nan() {
            return Err(Trouble::Invalid);
        }
        let n = Self(n);
        if n.0.is_inf() || (!n.is_zero() && n.power() > LARGEST + 1) {
            return Err(Trouble::Overflow);
        }
        Ok(n)
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    pub fn is_negative(&self) -> bool {
        self.0.is_negative() && !self.is_zero()
    }

    pub fn is_whole(&self) -> bool {
        self.0.is_int() || self.is_zero()
    }

    pub fn order(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0).map_or(Ordering::Equal, |o| o.cmp(&0))
    }

    /// The first `count` digits, and the power of ten of the point before them: 12.3 is `[1, 2, 3]` and 2.
    pub fn digits(&self, count: usize) -> (bool, Vec<u8>, i32) {
        if self.is_zero() {
            return (false, vec![0], 1);
        }
        let Ok((sign, mut digits, mut power)) = with(|c| self.0.convert_to_radix(Radix::Dec, ROUND, c)) else { return (false, vec![0], 1) };
        if digits.len() > count {
            let up = digits[count] >= 5;
            digits.truncate(count);
            if up {
                let last = digits.iter().rposition(|d| *d < 9);
                match last {
                    Some(at) => {
                        digits[at] += 1;
                        digits[at + 1..].fill(0);
                    }
                    None => {
                        digits.fill(0);
                        digits[0] = 1;
                        power += 1;
                    }
                }
            }
        }
        while digits.len() > 1 && digits.last() == Some(&0) {
            digits.pop();
        }
        (sign == Sign::Neg, digits, power)
    }

    /// The power of ten of its first digit, plus one.
    fn power(&self) -> i32 {
        if self.is_zero() { i32::MIN / 2 } else { self.digits(1).2 }
    }

    /// Nothing, when it is only what was lost by rounding something of the size of `scale`.
    fn without_noise(self, scale: i32) -> Self {
        if !self.is_zero() && self.power() < scale - NOISE { Self::default() } else { self }
    }

    pub fn add(&self, other: &Self) -> Answer {
        Self::check(self.0.add(&other.0, BITS, ROUND)).map(|n| n.without_noise(self.power().max(other.power())))
    }

    pub fn sub(&self, other: &Self) -> Answer {
        self.add(&other.negated())
    }

    pub fn mul(&self, other: &Self) -> Answer {
        Self::check(self.0.mul(&other.0, BITS, ROUND))
    }

    pub fn div(&self, other: &Self) -> Answer {
        if other.is_zero() {
            return Err(if self.is_zero() { Trouble::Undefined } else { Trouble::Zero });
        }
        Self::check(self.0.div(&other.0, BITS, ROUND))
    }

    pub fn negated(&self) -> Self {
        Self(self.0.neg())
    }

    pub fn abs(&self) -> Self {
        Self(self.0.abs())
    }

    pub fn floor(&self) -> Self {
        Self(self.settled().0.floor())
    }

    pub fn ceil(&self) -> Self {
        Self(self.settled().0.ceil())
    }

    /// Without what is after the point.
    pub fn whole(&self) -> Self {
        if self.is_negative() { self.ceil() } else { self.floor() }
    }

    /// The nearest whole number when it is almost there, which is what it would be without rounding.
    fn settled(&self) -> Self {
        let near = Self(self.0.round(0, ROUND));
        let away = Self(self.0.sub(&near.0, BITS, ROUND));
        if away.without_noise(self.power().max(1)).is_zero() { near } else { self.clone() }
    }

    /// What is left of a division, with the sign of the first.
    pub fn rem(&self, other: &Self) -> Answer {
        if other.is_zero() {
            return Err(Trouble::Undefined);
        }
        let times = self.div(other)?.whole();
        self.sub(&times.mul(other)?)
    }

    pub fn square(&self) -> Answer {
        self.mul(self)
    }

    pub fn sqrt(&self) -> Answer {
        if self.is_negative() {
            return Err(Trouble::Invalid);
        }
        Self::check(self.0.sqrt(BITS, ROUND))
    }

    pub fn cbrt(&self) -> Answer {
        Self::check(self.0.cbrt(BITS, ROUND)).map(|n| n.settled())
    }

    pub fn pow(&self, other: &Self) -> Answer {
        if self.is_zero() {
            return match other.order(&Self::default()) {
                Ordering::Less => Err(Trouble::Zero),
                Ordering::Equal => Ok(Self::from(1)),
                Ordering::Greater => Ok(Self::default()),
            };
        }
        // Whole powers one by one, which is exact and takes negative numbers.
        if other.is_whole()
            && let Some(times) = other.to_i128().filter(|t| t.unsigned_abs() <= 100_000)
        {
            let (mut out, mut base, mut left) = (Self::from(1), self.clone(), times.unsigned_abs());
            while left > 0 {
                if left & 1 == 1 {
                    out = out.mul(&base)?;
                }
                left >>= 1;
                if left > 0 {
                    base = base.mul(&base)?;
                }
            }
            return if times < 0 { Self::from(1).div(&out) } else { Ok(out) };
        }
        if self.is_negative() {
            // An odd root of a negative number has an answer.
            let turned = Self::from(1).div(other)?.settled();
            if turned.is_whole() && turned.to_i128().is_some_and(|n| n % 2 != 0) {
                return self.negated().pow(other).map(|n| n.negated());
            }
            return Err(Trouble::Invalid);
        }
        Self::check(with(|c| self.0.pow(&other.0, BITS, ROUND, c))).map(|n| n.settled())
    }

    /// The root of a number, of any degree.
    pub fn root(&self, degree: &Self) -> Answer {
        if degree.is_zero() {
            return Err(Trouble::Invalid);
        }
        self.pow(&Self::from(1).div(degree)?)
    }

    pub fn exp(&self) -> Answer {
        Self::check(with(|c| self.0.exp(BITS, ROUND, c)))
    }

    pub fn ln(&self) -> Answer {
        if self.is_negative() || self.is_zero() {
            return Err(Trouble::Invalid);
        }
        Self::check(with(|c| self.0.ln(BITS, ROUND, c)))
    }

    pub fn log10(&self) -> Answer {
        if self.is_negative() || self.is_zero() {
            return Err(Trouble::Invalid);
        }
        Self::check(with(|c| self.0.log10(BITS, ROUND, c))).map(|n| n.settled())
    }

    pub fn log(&self, base: &Self) -> Answer {
        self.ln()?.div(&base.ln()?).map(|n| n.settled())
    }

    /// `n!`, also for what is not whole, through the gamma function.
    pub fn factorial(&self) -> Answer {
        if self.is_whole() {
            if self.is_negative() {
                return Err(Trouble::Invalid);
            }
            // The next one has more digits than are allowed.
            let Some(n) = self.to_i128().filter(|n| *n <= 3248) else { return Err(Trouble::Overflow) };
            let mut out = Self::from(1);
            for i in 2..=n as i64 {
                out = out.mul(&Self::from(i))?;
            }
            return Ok(out);
        }
        if self.order(&Self::from(3249)) == Ordering::Greater {
            return Err(Trouble::Overflow);
        }
        if self.order(&Self::from(-1000)) == Ordering::Less {
            return Err(Trouble::Invalid);
        }
        // Γ(z) = Γ(z + n) / (z (z + 1) … (z + n - 1)), and far from zero the series of Stirling is exact enough.
        let mut z = self.add(&Self::from(1))?;
        let mut below = Self::from(1);
        while z.order(&Self::from(60)) == Ordering::Less {
            below = below.mul(&z)?;
            z = z.add(&Self::from(1))?;
        }
        const BERNOULLI: [(i64, i64); 15] = [
            (1, 6), (-1, 30), (1, 42), (-1, 30), (5, 66), (-691, 2730), (7, 6), (-3617, 510), (43867, 798), (-174611, 330), (854513, 138),
            (-236364091, 2730), (8553103, 6), (-23749461029, 870), (8615841276005, 14322),
        ];
        let half = Self::from(1).div(&Self::from(2))?;
        let mut ln = z.sub(&half)?.mul(&z.ln()?)?.sub(&z)?.add(&Self::from(2).mul(&Self::pi())?.ln()?.mul(&half)?)?;
        let (square, mut power) = (z.square()?, z);
        for (i, (over, under)) in BERNOULLI.into_iter().enumerate() {
            let k = 2 * (i as i64 + 1);
            ln = ln.add(&Self::from(over).div(&Self::from(under).mul(&Self::from(k * (k - 1)))?.mul(&power)?)?)?;
            power = power.mul(&square)?;
        }
        ln.exp()?.div(&below)
    }

    pub fn to_i128(&self) -> Option<i128> {
        let whole = self.whole();
        if whole.is_zero() {
            return Some(0);
        }
        let (negative, digits, power) = whole.digits(60);
        if !(0..=38).contains(&power) {
            return None;
        }
        let mut n: i128 = 0;
        for i in 0..power as usize {
            n = n.checked_mul(10)?.checked_add(*digits.get(i).unwrap_or(&0) as i128)?;
        }
        Some(if negative { -n } else { n })
    }

    #[cfg(test)]
    pub fn from_i128(n: i128) -> Self {
        Self::parse(&n.to_string()).unwrap_or_default()
    }
}

/// What the angles are measured in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Angle {
    #[default]
    Degrees,
    Radians,
    Gradians,
}

impl Angle {
    fn half_turn(self) -> Num {
        match self {
            Self::Degrees => Num::from(180),
            Self::Radians => Num::pi(),
            Self::Gradians => Num::from(200),
        }
    }

    fn to_radians(self, n: &Num) -> Answer {
        if self == Self::Radians { Ok(n.clone()) } else { n.mul(&Num::pi())?.div(&self.half_turn()) }
    }

    fn of_radians(self, n: Num) -> Answer {
        if self == Self::Radians { Ok(n) } else { n.mul(&self.half_turn())?.div(&Num::pi()).map(|n| n.settled()) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trig {
    Sin,
    Cos,
    Tan,
    Sec,
    Csc,
    Cot,
}

/// Rounded as what comes from an angle that was rounded: sines of half a turn are nothing.
fn clean(n: BigFloat) -> Answer {
    Num::check(n).map(|n| n.without_noise(1).settled())
}

pub fn trig(what: Trig, n: &Num, angle: Angle) -> Answer {
    // Whole turns are taken out first, where they are exact.
    let turn = angle.half_turn().mul(&Num::from(2))?;
    let x = angle.to_radians(&n.rem(&turn)?)?.0;
    let sin = || clean(with(|c| x.sin(BITS, ROUND, c)));
    let cos = || clean(with(|c| x.cos(BITS, ROUND, c)));
    let over = |a: Num, b: Num| if b.is_zero() { Err(Trouble::Invalid) } else { a.div(&b).map(|n| n.settled()) };
    match what {
        Trig::Sin => sin(),
        Trig::Cos => cos(),
        Trig::Tan => over(sin()?, cos()?),
        Trig::Sec => over(Num::from(1), cos()?),
        Trig::Csc => over(Num::from(1), sin()?),
        Trig::Cot => over(cos()?, sin()?),
    }
}

pub fn arc(what: Trig, n: &Num, angle: Angle) -> Answer {
    let one = Num::from(1);
    let turned = || one.div(n).map_err(|_| Trouble::Invalid);
    let radians = match what {
        Trig::Sin | Trig::Cos if n.abs().order(&one) == Ordering::Greater => return Err(Trouble::Invalid),
        Trig::Sin => Num::check(with(|c| n.0.asin(BITS, ROUND, c)))?,
        Trig::Cos => Num::check(with(|c| n.0.acos(BITS, ROUND, c)))?,
        Trig::Tan => Num::check(with(|c| n.0.atan(BITS, ROUND, c)))?,
        Trig::Sec => return arc(Trig::Cos, &turned()?, angle),
        Trig::Csc => return arc(Trig::Sin, &turned()?, angle),
        Trig::Cot if n.is_zero() => Num::pi().div(&Num::from(2))?,
        Trig::Cot => return arc(Trig::Tan, &turned()?, angle),
    };
    angle.of_radians(radians)
}

pub fn hyperbolic(what: Trig, n: &Num) -> Answer {
    let one = Num::from(1);
    let sinh = || Num::check(with(|c| n.0.sinh(BITS, ROUND, c)));
    let cosh = || Num::check(with(|c| n.0.cosh(BITS, ROUND, c)));
    match what {
        Trig::Sin => sinh(),
        Trig::Cos => cosh(),
        Trig::Tan => Num::check(with(|c| n.0.tanh(BITS, ROUND, c))),
        Trig::Sec => one.div(&cosh()?),
        Trig::Csc => one.div(&sinh()?).map_err(|_| Trouble::Invalid),
        Trig::Cot => one.div(&hyperbolic(Trig::Tan, n)?).map_err(|_| Trouble::Invalid),
    }
}

pub fn arc_hyperbolic(what: Trig, n: &Num) -> Answer {
    let turned = || Num::from(1).div(n).map_err(|_| Trouble::Invalid);
    match what {
        Trig::Sin => Num::check(with(|c| n.0.asinh(BITS, ROUND, c))),
        Trig::Cos => Num::check(with(|c| n.0.acosh(BITS, ROUND, c))),
        Trig::Tan => Num::check(with(|c| n.0.atanh(BITS, ROUND, c))).map_err(|_| Trouble::Invalid),
        Trig::Sec => arc_hyperbolic(Trig::Cos, &turned()?),
        Trig::Csc => arc_hyperbolic(Trig::Sin, &turned()?),
        Trig::Cot => arc_hyperbolic(Trig::Tan, &turned()?),
    }
}

/// Degrees, minutes and seconds written one after another: 12.5 is 12.3.
pub fn to_dms(n: &Num) -> Answer {
    let (sign, n) = (n.is_negative(), n.abs());
    let degrees = n.floor();
    let minutes = n.sub(&degrees)?.mul(&Num::from(60))?;
    let whole = minutes.floor();
    let seconds = minutes.sub(&whole)?.mul(&Num::from(60))?;
    let out = degrees.add(&whole.div(&Num::from(100))?)?.add(&seconds.div(&Num::from(10_000))?)?;
    Ok(if sign { out.negated() } else { out })
}

pub fn from_dms(n: &Num) -> Answer {
    let (sign, n) = (n.is_negative(), n.abs());
    let degrees = n.floor();
    let rest = n.sub(&degrees)?.mul(&Num::from(100))?;
    let minutes = rest.floor();
    let seconds = rest.sub(&minutes)?.mul(&Num::from(100))?;
    let out = degrees.add(&minutes.div(&Num::from(60))?)?.add(&seconds.div(&Num::from(3600))?)?;
    Ok(if sign { out.negated() } else { out })
}

/// How numbers are written in the country of the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub point: String,
    pub group: String,
    /// Digits in each group, from the point to the left. The last one repeats.
    pub sizes: Vec<usize>,
}

impl Default for Style {
    fn default() -> Self {
        Self { point: ".".into(), group: ",".into(), sizes: vec![3] }
    }
}

impl Style {
    /// Puts the separators in a row of digits.
    pub fn grouped(&self, digits: &str) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let (mut rest, mut i) = (digits, 0);
        while let Some(size) = self.sizes.get(i.min(self.sizes.len().saturating_sub(1))).copied().filter(|s| *s > 0 && rest.len() > *s) {
            let at = rest.len() - size;
            parts.push(&rest[at..]);
            rest = &rest[..at];
            i += 1;
        }
        parts.push(rest);
        parts.reverse();
        parts.join(&self.group)
    }

    /// What someone is typing, exactly as it is but with separators.
    pub fn typed(&self, text: &str) -> String {
        let (sign, text) = text.strip_prefix('-').map_or(("", text), |t| ("-", t));
        let (number, power) = text.split_once('e').map_or((text, String::new()), |(n, p)| (n, format!("e{p}")));
        let (whole, part) = number.split_once('.').map_or((number, String::new()), |(w, p)| (w, format!("{}{p}", self.point)));
        format!("{sign}{}{part}{power}", self.grouped(whole))
    }

    /// A number with up to `count` digits. `powers` writes it always with a power of ten.
    pub fn write(&self, n: &Num, count: usize, powers: bool) -> String {
        let (negative, digits, power) = n.digits(count);
        let text: String = digits.iter().map(|d| (b'0' + d) as char).collect();
        let sign = if negative { "-" } else { "" };
        // Small ones have as many zeros as still leave room for their digits.
        let small = power <= 0 && (digits.len() as i32 - power) as usize > count;
        let small = small && !n.is_zero() && power < -(count as i32 / 4);
        if powers || power > count as i32 || small {
            let exponent = if n.is_zero() { 0 } else { power - 1 };
            let part = if text.len() > 1 { &text[1..] } else { "" };
            return format!("{sign}{}{}{part}e{}{}", &text[..1], self.point, if exponent < 0 { "-" } else { "+" }, exponent.abs());
        }
        if power <= 0 {
            // What does not fit is not seen.
            let zeros = (-power) as usize;
            let room = count.saturating_sub(zeros).max(1);
            let (_, digits, now) = n.digits(room.min(count));
            if now > power {
                return self.write(&Self::rebuilt(negative, &digits, now), count, powers);
            }
            let text: String = digits.iter().map(|d| (b'0' + d) as char).collect();
            return if n.is_zero() { "0".into() } else { format!("{sign}0{}{}{text}", self.point, "0".repeat(zeros)) };
        }
        let whole: String = text.chars().chain(std::iter::repeat('0')).take(power as usize).collect();
        let part = text.get(power as usize..).unwrap_or_default();
        let part = if part.is_empty() { String::new() } else { format!("{}{part}", self.point) };
        format!("{sign}{}{part}", self.grouped(&whole))
    }

    fn rebuilt(negative: bool, digits: &[u8], power: i32) -> Num {
        let text: String = digits.iter().map(|d| (b'0' + d) as char).collect();
        let n = Num::parse(&format!("0.{text}e{power}")).unwrap_or_default();
        if negative { n.negated() } else { n }
    }

    /// A number someone wrote elsewhere, with its separators or without them.
    pub fn read(&self, text: &str) -> Option<String> {
        let clean: String = text.trim().chars().filter(|c| !c.is_whitespace() && *c != '\u{A0}' && *c != '\u{202F}').collect();
        let clean = if self.group.trim().is_empty() { clean } else { clean.replace(self.group.trim(), "") };
        let clean = clean.replace(&self.point, ".").replace('−', "-").replace('E', "e").replace("e+", "e");
        let good = clean.chars().any(|c| c.is_ascii_digit()) && clean.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'e'));
        (good && Num::parse(&clean).is_some()).then_some(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(text: &str) -> Num {
        Num::parse(text).unwrap()
    }

    fn show(a: Answer) -> String {
        a.map_or_else(|e| format!("{e:?}"), |n| Style::default().write(&n, 32, false))
    }

    #[test]
    fn tenths_are_exact() {
        assert_eq!(show(n("0.1").add(&n("0.2"))), "0.3");
        assert!(n("0.1").add(&n("0.2")).unwrap().sub(&n("0.3")).unwrap().is_zero());
        let third = n("1").div(&n("3")).unwrap();
        assert_eq!(show(third.mul(&n("3"))), "1");
        assert_eq!(Style::default().write(&third, 16, false), "0.3333333333333333");
        assert_eq!(show(Ok(third)), "0.33333333333333333333333333333333");
    }

    #[test]
    fn impossible_things_say_why() {
        assert_eq!(n("5").div(&n("0")), Err(Trouble::Zero));
        assert_eq!(n("0").div(&n("0")), Err(Trouble::Undefined));
        assert_eq!(n("-4").sqrt(), Err(Trouble::Invalid));
        assert_eq!(n("-1").ln(), Err(Trouble::Invalid));
        assert_eq!(n("9e9999").mul(&n("10")), Err(Trouble::Overflow));
        assert_eq!(n("3249").factorial(), Err(Trouble::Overflow));
    }

    #[test]
    fn angles_of_the_school_are_exact() {
        let d = Angle::Degrees;
        assert_eq!(show(trig(Trig::Sin, &n("30"), d)), "0.5");
        assert_eq!(show(trig(Trig::Cos, &n("60"), d)), "0.5");
        assert_eq!(show(trig(Trig::Tan, &n("45"), d)), "1");
        assert_eq!(show(trig(Trig::Sin, &n("180"), d)), "0");
        assert_eq!(show(trig(Trig::Sin, &n("3600000000030"), d)), "0.5");
        assert_eq!(trig(Trig::Tan, &n("90"), d), Err(Trouble::Invalid));
        assert_eq!(show(trig(Trig::Sin, &Num::pi(), Angle::Radians)), "0");
        assert_eq!(show(arc(Trig::Sin, &n("0.5"), d)), "30");
        assert_eq!(show(arc(Trig::Tan, &n("1"), Angle::Gradians)), "50");
        assert_eq!(show(arc_hyperbolic(Trig::Sin, &hyperbolic(Trig::Sin, &n("2")).unwrap())).len(), show(Ok(n("2"))).len());
    }

    #[test]
    fn powers_and_roots() {
        assert_eq!(show(n("2").pow(&n("0.5"))), "1.4142135623730950488016887242097");
        assert_eq!(show(n("-8").root(&n("3"))), "-2");
        assert_eq!(show(n("27").cbrt()), "3");
        assert_eq!(show(n("-2").pow(&n("3"))), "-8");
        assert_eq!(show(n("2").pow(&n("-2"))), "0.25");
        assert_eq!(n("-4").pow(&n("0.5")), Err(Trouble::Invalid));
        assert_eq!(show(n("1000").log10()), "3");
        assert_eq!(show(n("8").log(&n("2"))), "3");
    }

    #[test]
    fn factorials_also_of_what_is_not_whole() {
        assert_eq!(show(n("5").factorial()), "120");
        assert_eq!(show(n("25").factorial()), "15,511,210,043,330,985,984,000,000");
        // Half the root of pi.
        assert_eq!(show(n("0.5").factorial()), "0.88622692545275801364908374167057");
        assert_eq!(show(n("-3").factorial()), "Invalid");
    }

    #[test]
    fn numbers_are_written_as_in_the_country() {
        let s = Style { point: ",".into(), group: ".".into(), sizes: vec![3] };
        assert_eq!(s.write(&n("1234567.891"), 16, false), "1.234.567,891");
        assert_eq!(s.typed("-1234567.500"), "-1.234.567,500");
        assert_eq!(s.typed("0."), "0,");
        assert_eq!(s.read("1.234,5").as_deref(), Some("1234.5"));
        assert_eq!(s.read("hello"), None);
        let india = Style { sizes: vec![3, 2], ..Style::default() };
        assert_eq!(india.write(&n("12345678"), 16, false), "1,23,45,678");
        let e = Style::default();
        assert_eq!(e.write(&n("12345678901234567890"), 16, false), "1.234567890123457e+19");
        assert_eq!(e.write(&n("9999999999999999"), 16, false), "9,999,999,999,999,999");
        assert_eq!(e.write(&n("0.000001"), 16, false), "0.000001");
        assert_eq!(e.write(&n("1e-20"), 16, false), "1.e-20");
        assert_eq!(e.write(&n("1500"), 16, true), "1.5e+3");
        assert_eq!(e.write(&n("0.99999999999999999999"), 16, false), "1");
    }

    #[test]
    fn whole_numbers_go_both_ways() {
        assert_eq!(n("-170141183460469231731687303715884105").to_i128(), Some(-170141183460469231731687303715884105));
        assert_eq!(n("12.9").to_i128(), Some(12));
        assert_eq!(n("-12.9").to_i128(), Some(-12));
        assert_eq!(n("1e50").to_i128(), None);
        assert_eq!(Num::from_i128(-42), n("-42"));
        assert_eq!(n("7").rem(&n("-3")), Ok(n("1")));
        assert_eq!(n("-7").rem(&n("3")), Ok(n("-1")));
        assert!((n("1.5e-7").to_f64() - 1.5e-7).abs() < 1e-20);
        assert_eq!(show(to_dms(&n("12.5"))), "12.3");
        assert_eq!(show(from_dms(&n("12.3"))), "12.5");
    }
}
