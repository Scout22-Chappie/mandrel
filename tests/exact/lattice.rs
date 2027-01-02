//! Independent fixture arithmetic, twenty decimal places, exact integer
//! products and quotients until rounding. Never link the scene solver.
use num_bigint::BigInt;
use serde_json::Value;
use std::{fmt, ops::*};
const SCALE: i128 = 100_000_000_000_000_000_000;
#[derive(Copy, Clone, Default, Eq, PartialEq, PartialOrd, Ord, Debug)]
pub struct D(i128);
pub const ZERO: D = D(0);
pub const ONE: D = D(SCALE);
pub const PI: D = D(314_159_265_358_979_323_846);
pub fn d(n: i128, e: u32) -> D {
    D(n.checked_mul(10i128.pow(20 - e)).unwrap())
}
fn round(n: BigInt, d: BigInt) -> BigInt {
    assert!(d > BigInt::from(0));
    let sign = n.sign();
    let v = (n.magnitude() + (d.magnitude() >> 1usize)) / d.magnitude();
    BigInt::from_biguint(sign, v)
}
impl D {
    fn from_number(token: &str) -> Self {
        let (body, exp) = token
            .split_once(['e', 'E'])
            .map_or((token, 0), |(a, b)| (a, b.parse::<i32>().unwrap()));
        let (a, b) = body.split_once('.').unwrap_or((body, ""));
        let digits = format!("{a}{b}").parse::<BigInt>().unwrap();
        let power = 20 + exp - i32::try_from(b.len()).unwrap();
        let magnitude = BigInt::from(10).pow(power.unsigned_abs());
        Self(
            if power < 0 {
                round(digits, magnitude)
            } else {
                digits * magnitude
            }
            .try_into()
            .unwrap(),
        )
    }
    pub fn abs(self) -> Self {
        Self(self.0.abs())
    }
    pub fn sqrt(self) -> Self {
        let n = BigInt::from(self.0) * SCALE;
        assert!(n >= BigInt::from(0));
        // Digit-by-digit reference independent of production Newton iteration.
        let mut root = BigInt::from(0);
        for bit in (0..n.bits().div_ceil(2)).rev() {
            let candidate = &root + (BigInt::from(1) << bit);
            if &candidate * &candidate <= n {
                root = candidate;
            }
        }
        Self(i128::try_from(&root).unwrap() + i128::from(n - &root * &root > root))
    }
    pub fn sin_cos(self) -> (Self, Self) {
        let x = Self((self.0 + PI.0).rem_euclid(2 * PI.0) - PI.0);
        let mut term = ONE;
        let mut sums = [ONE, ZERO];
        for i in 1..=42 {
            term = term * x / d(i, 0);
            sums[i as usize % 2] += if i & 2 == 0 { term } else { -term };
        }
        (sums[1], sums[0])
    }
    pub fn raw(self) -> BigInt {
        round(BigInt::from(self.0) << 128usize, BigInt::from(SCALE))
    }
    pub fn bytes(self) -> [u8; 32] {
        let mut v = self.raw().to_signed_bytes_le();
        assert!(v.len() <= 32);
        v.resize(32, if self < ZERO { 255 } else { 0 });
        v.try_into().unwrap()
    }
    pub fn read(bytes: &[u8]) -> Self {
        assert_eq!(bytes.len(), 32);
        let raw = BigInt::from_signed_bytes_le(bytes);
        Self(
            round(raw * SCALE, BigInt::from(1) << 128usize)
                .try_into()
                .unwrap(),
        )
    }
}
impl Add for D {
    type Output = Self;
    fn add(self, r: Self) -> Self {
        Self(self.0.checked_add(r.0).unwrap())
    }
}
impl AddAssign for D {
    fn add_assign(&mut self, r: Self) {
        *self = *self + r
    }
}
impl Sub for D {
    type Output = Self;
    fn sub(self, r: Self) -> Self {
        Self(self.0.checked_sub(r.0).unwrap())
    }
}
impl Neg for D {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.checked_neg().unwrap())
    }
}
impl Mul for D {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        Self(
            round(BigInt::from(self.0) * r.0, SCALE.into())
                .try_into()
                .unwrap(),
        )
    }
}
impl Div for D {
    type Output = Self;
    fn div(self, r: Self) -> Self {
        Self(
            round(
                BigInt::from(self.0) * SCALE * r.0.signum(),
                r.0.abs().into(),
            )
            .try_into()
            .unwrap(),
        )
    }
}
impl<'de> serde::Deserialize<'de> for D {
    fn deserialize<T: serde::Deserializer<'de>>(deserializer: T) -> Result<Self, T::Error> {
        let n = serde_json::Number::deserialize(deserializer)?;
        Ok(Self::from_number(&n.to_string()))
    }
}
impl serde::Serialize for D {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        super::exact::decimal(self.0, 20).serialize(s)
    }
}
impl fmt::Display for D {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let n = self.0.unsigned_abs();
        let k = SCALE as u128;
        let sign = if self.0 < 0 { "-" } else { "" };
        let full = format!("{sign}{}.{:020}", n / k, n % k);
        f.write_str(full.trim_end_matches('0').trim_end_matches('.'))
    }
}
pub trait Measurement {
    fn measured(&self) -> D;
}
impl Measurement for Value {
    fn measured(&self) -> D {
        D::from_number(&self.as_number().unwrap().to_string())
    }
}
impl PartialEq<D> for Value {
    fn eq(&self, d: &D) -> bool {
        self.measured() == *d
    }
}
pub fn header(value: &mut Value) {
    match value {
        Value::Number(n) if n.to_string().contains(['.', 'e', 'E']) => {
            *value = serde_json::json!({"$q128":D::from_number(&n.to_string()).raw().to_string()});
        }
        Value::Array(a) => a.iter_mut().for_each(header),
        Value::Object(m) => m.values_mut().for_each(header),
        _ => {}
    }
}
#[test]
fn independent_roundtrip() {
    for sign in [ONE, -ONE] {
        for v in [ZERO, ONE, PI, d(1, 20), d(123456789, 4)] {
            let x = sign * v;
            assert_eq!(D::read(&x.bytes()), x);
            assert_eq!(serde_json::json!(x).measured(), x);
        }
    }
    assert_eq!(d(4, 0).sqrt(), d(2, 0));
    assert!(PI.sin_cos().0.abs() <= d(1, 17));
}
