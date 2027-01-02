//! Compare parsed measurements by cross multiplication. A decimal or
//! exponent in a legacy report never goes through binary arithmetic.
use num_bigint::BigInt;
use serde_json::Value;
use std::cmp::Ordering;

#[derive(Debug, Clone)]
pub struct Amount(BigInt, BigInt);
impl PartialEq for Amount {
    fn eq(&self, b: &Self) -> bool {
        self.0.clone() * &b.1 == b.0.clone() * &self.1
    }
}
impl PartialOrd for Amount {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some((&self.0 * &b.1).cmp(&(&b.0 * &self.1)))
    }
}
impl PartialEq<i128> for Amount {
    fn eq(&self, b: &i128) -> bool {
        self.0 == &self.1 * b
    }
}
impl PartialOrd<i128> for Amount {
    fn partial_cmp(&self, b: &i128) -> Option<Ordering> {
        Some(self.0.cmp(&(&self.1 * b)))
    }
}
pub trait Measure {
    fn scaled(&self, multiplier: i128) -> Amount;
}
impl Measure for Value {
    fn scaled(&self, multiplier: i128) -> Amount {
        if let Some(raw) = self.get("$q128") {
            assert_eq!(self.as_object().unwrap().len(), 1);
            let value = raw.as_str().unwrap().parse::<BigInt>().unwrap();
            assert_eq!(raw.as_str().unwrap(), value.to_string());
            let bound = BigInt::from(1) << 255usize;
            assert!(value.magnitude() < bound.magnitude());
            return Amount(value * multiplier, BigInt::from(1) << 128usize);
        }
        let text = self.as_number().expect("numeric measurement").to_string();
        let (body, e) = text
            .split_once(['e', 'E'])
            .map_or((text.as_str(), 0), |(b, e)| (b, e.parse::<i32>().unwrap()));
        let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
        let n = format!("{whole}{fraction}").parse::<BigInt>().unwrap() * multiplier;
        let power = e - i32::try_from(fraction.len()).unwrap();
        assert!(power.unsigned_abs() <= 1024);
        let base = BigInt::from(10).pow(power.unsigned_abs());
        if power < 0 {
            Amount(n, base)
        } else {
            Amount(n * base, BigInt::from(1))
        }
    }
}

impl From<i128> for Amount {
    fn from(x: i128) -> Self {
        Self(x.into(), 1.into())
    }
}
impl From<(BigInt, BigInt)> for Amount {
    fn from((n, d): (BigInt, BigInt)) -> Self {
        assert!(d > 0.into());
        Self(n, d)
    }
}
impl std::ops::Add for Amount {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 * &rhs.1 + rhs.0 * &self.1, self.1 * rhs.1)
    }
}
impl std::ops::Sub for Amount {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 * &rhs.1 - rhs.0 * &self.1, self.1 * rhs.1)
    }
}
impl std::ops::Mul for Amount {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self(self.0 * rhs.0, self.1 * rhs.1)
    }
}
