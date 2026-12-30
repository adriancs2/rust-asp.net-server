//! System.Decimal: a scaled 128-bit integer that keeps its scale, as .NET does.
use std::cmp::Ordering;

/// 96 bits of magnitude and one word with sign and scale, the layout of .NET.
#[derive(Debug, Clone, Copy)]
pub struct Decimal([u32; 4]);

const MAX: i128 = 79_228_162_514_264_337_593_543_950_335;

impl Decimal {
    /// Digits that do not fit are rounded away, half away from zero.
    pub fn new(mut mant: i128, mut scale: u32) -> Self {
        while (mant.abs() > MAX || scale > 28) && scale > 0 {
            let r = mant % 10;
            mant /= 10;
            scale -= 1;
            if mant.abs() <= MAX && scale <= 28 && r.abs() >= 5 {
                mant += r.signum();
            }
        }
        let m = mant.unsigned_abs().min(MAX as u128);
        Decimal([m as u32, (m >> 32) as u32, (m >> 64) as u32, scale | ((mant < 0) as u32) << 31])
    }

    pub fn mant(&self) -> i128 {
        let m = (self.0[0] as i128) | (self.0[1] as i128) << 32 | (self.0[2] as i128) << 64;
        if self.0[3] >> 31 != 0 { -m } else { m }
    }

    pub fn scale(&self) -> u32 { self.0[3] & 0xFF }

    pub fn from_f64(v: f64) -> Self {
        // .NET keeps 15 significant digits when it converts from double.
        Self::parse(&crate::format::double_to_string(v)).unwrap_or(Decimal::new(0, 0))
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().replace(['$', ','], "");
        let (s, neg) = match s.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
            Some(x) => (x.to_string(), true),
            None => match s.strip_prefix('-') {
                Some(x) => (x.to_string(), true),
                None => (s.trim_start_matches('+').to_string(), false),
            },
        };
        let (num, exp) = match s.split_once(['e', 'E']) {
            Some((n, e)) => (n.to_string(), e.parse::<i32>().ok()?),
            None => (s, 0),
        };
        let (int, frac) = num.split_once('.').unwrap_or((&num, ""));
        if int.is_empty() && frac.is_empty() || !int.chars().chain(frac.chars()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut mant: i128 = format!("{}{}", int, frac).parse().ok()?;
        let mut scale = frac.len() as i32 - exp;
        while scale < 0 {
            mant = mant.checked_mul(10)?;
            scale += 1;
        }
        Some(Decimal::new(if neg { -mant } else { mant }, scale as u32))
    }

    fn align(a: Self, b: Self) -> (i128, i128, u32) {
        let s = a.scale().max(b.scale());
        (a.mant().saturating_mul(10i128.pow(s - a.scale())), b.mant().saturating_mul(10i128.pow(s - b.scale())), s)
    }

    pub fn add(self, o: Self) -> Self {
        let (a, b, s) = Self::align(self, o);
        Decimal::new(a + b, s)
    }

    pub fn sub(self, o: Self) -> Self {
        self.add(o.neg())
    }

    pub fn neg(self) -> Self {
        Decimal::new(-self.mant(), self.scale())
    }

    pub fn mul(self, o: Self) -> Self {
        Decimal::new(self.mant().saturating_mul(o.mant()), self.scale() + o.scale())
    }

    pub fn div(self, o: Self) -> Option<Self> {
        if o.mant() == 0 {
            return None;
        }
        let (mut a, b, _) = Self::align(self, o);
        let mut scale = 0;
        let mut q = a / b;
        a %= b;
        while a != 0 && scale < 28 && q.abs() < MAX / 10 {
            a *= 10;
            q = q * 10 + a / b;
            a %= b;
            scale += 1;
        }
        if (a * 2).abs() >= b.abs() && a != 0 {
            q += if (a < 0) != (b < 0) { -1 } else { 1 };
        }
        Some(Decimal::new(q, scale))
    }

    pub fn rem(self, o: Self) -> Option<Self> {
        let (a, b, s) = Self::align(self, o);
        if b == 0 { None } else { Some(Decimal::new(a % b, s)) }
    }

    pub fn cmp(self, o: Self) -> Ordering {
        let (a, b, _) = Self::align(self, o);
        a.cmp(&b)
    }

    pub fn to_f64(self) -> f64 {
        self.to_string().parse().unwrap_or(0.0)
    }

    pub fn trunc(self) -> i128 {
        self.mant() / 10i128.pow(self.scale())
    }

    /// Rounds to `digits` decimals; `even` selects banker's rounding (Math.Round), otherwise away from zero.
    pub fn round(self, digits: u32, even: bool) -> Self {
        if self.scale() <= digits {
            return self;
        }
        let p = 10i128.pow(self.scale() - digits);
        let (mut q, r) = (self.mant() / p, self.mant() % p);
        let twice = (r * 2).abs();
        if twice > p || twice == p && (!even || q % 2 != 0) {
            q += self.mant().signum();
        }
        Decimal::new(q, digits)
    }
}

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digits = self.mant().unsigned_abs().to_string();
        let s = self.scale() as usize;
        let padded = if digits.len() <= s { format!("{}{}", "0".repeat(s + 1 - digits.len()), digits) } else { digits };
        let sign = if self.mant() < 0 { "-" } else { "" };
        let (i, d) = padded.split_at(padded.len() - s);
        if s == 0 { write!(f, "{}{}", sign, i) } else { write!(f, "{}{}.{}", sign, i, d) }
    }
}