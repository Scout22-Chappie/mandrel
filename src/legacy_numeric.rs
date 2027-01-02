//! Exact JSON scalars and a conservative precision check for raster input.
//! The latter never changes a mesh coordinate or an exported UV.
use crate::fixed::*;
use bnum::{n, types::I256};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub(crate) trait Measure {
    fn fixed_value(&self) -> Option<Q>;
}
impl Measure for Value {
    fn fixed_value(&self) -> Option<Q> {
        match self {
            Value::Number(n) => Some(n.to_string().parse().expect("numeric report in Q range")),
            Value::Null => None,
            _ => panic!("invalid numeric report field {self}"),
        }
    }
}
// Test whether a renderer with 24 significant bits can preserve the
// orientation of a feature. Round the signed integer numerator directly
// to the nearest multiple of its resolution, with ties to the even cell.
// This is a rejection predicate only. MGB always stores all 256 bits.
fn raster_grid(v: Q) -> Q {
    if v == INVALID {
        return INVALID;
    }
    let magnitude = v.0.abs();
    let shift = 256u32.saturating_sub(magnitude.leading_zeros() + 24);
    if shift == 0 {
        return v;
    }
    let cell = magnitude >> shift;
    let discarded = magnitude - (cell << shift);
    let midpoint = n!(1I256) << (shift - 1);
    let up = discarded > midpoint || (discarded == midpoint && cell & n!(1I256) == n!(1I256));
    let result = (cell + I256::from(up)) << shift;
    if result == INVALID.0 {
        return INVALID;
    }
    Q(if v < ZERO { -result } else { result })
}
impl V3 {
    pub fn stored_position(self) -> Self {
        Self::from_array(self.to_array().map(raster_grid))
    }
}

impl V2 {
    pub fn stored_uv(self) -> Self {
        Self::from_array(self.to_array().map(raster_grid))
    }
}

impl Q {
    pub(crate) fn from_bits(sign: bool, exponent: i32, significand: u64) -> Self {
        use bnum::cast::As;
        if significand == 0 {
            return ZERO;
        }
        let shift = exponent + 128;
        let raw = significand.as_::<I256>();
        let v = if shift >= 0 {
            if shift as u32 + 64 - significand.leading_zeros() > 255 {
                return INVALID;
            }
            raw << shift as u32
        } else {
            let n = (-shift) as u32;
            if n > 64 {
                return INVALID;
            }
            let q = (raw + (n!(1I256) << (n - 1))) >> n;
            if q == n!(0I256) {
                return INVALID;
            }
            q
        };
        Self(if sign { -v } else { v })
    }
    pub(crate) fn bits(self, mantissa: u32, bias: u64) -> u64 {
        use bnum::cast::As;
        if self == ZERO {
            return 0;
        }
        let sign = u64::from(self < ZERO) << (mantissa + if mantissa == 23 { 8 } else { 11 });
        let inf = (2 * bias + 1) << mantissa;
        if self == INVALID {
            return inf | 1;
        }
        let v = self.0.abs();
        let e = 255 - v.leading_zeros();
        let shift = (e as i32 - mantissa as i32).max(129 - bias as i32 - mantissa as i32);
        let code = if shift > 0 {
            let k = shift as u32;
            let head = v >> k;
            let rest = v - (head << k);
            let mid = n!(1I256) << (k - 1);
            head + I256::from(rest > mid || rest == mid && head & n!(1I256) == n!(1I256))
        } else {
            v << (-shift) as u32
        };
        let power = (shift - 128 + mantissa as i32 + bias as i32 - 1) as u64;
        sign | ((power << mantissa) + code.as_::<u64>())
    }
    pub fn encode_component(self) -> [u8; 4] {
        (self.bits(23, 127) as u32).to_le_bytes()
    }
    pub fn decode_component(bytes: [u8; 4]) -> Self {
        let b = u32::from_le_bytes(bytes);
        let e = (b >> 23) & 255;
        if e == 255 {
            return INVALID;
        }
        Self::from_bits(
            b >> 31 != 0,
            e.max(1) as i32 - 150,
            u64::from((b & 0x7fffff) | (u32::from(e != 0) << 23)),
        )
    }
}
impl Serialize for Q {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if !self.is_finite() {
            return Err(serde::ser::Error::custom("undefined fixed-point value"));
        }
        if self.fract() == ZERO && self.int().unsigned_abs() <= 9_007_199_254_740_991 {
            s.serialize_i64(self.int() as i64)
        } else {
            self.compact()
                .parse::<serde_json::Number>()
                .map_err(serde::ser::Error::custom)?
                .serialize(s)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_json_replays_decimal_tokens_in_buffered_visitors() {
        use crate::params::Parameter;
        #[derive(Deserialize)]
        #[serde(tag = "kind")]
        enum Input {
            Scalar { value: Q, raw: Value },
        }

        for text in [
            "-0",
            "0.1",
            "-2.500",
            "1e-31",
            "1.25e+3",
            "9007199254740993.125",
            "1.00000000000000000000000000000000000001",
            "-0.000000000000000000000000000000000000003",
        ] {
            let expected = text.parse::<Q>().unwrap();
            let token: Value = serde_json::from_str(text).unwrap();
            assert_eq!(serde_json::from_str::<Q>(text).unwrap(), expected);
            assert_eq!(
                serde_json::from_value::<Q>(token.clone()).unwrap(),
                expected
            );
            assert_eq!(Q::deserialize(&token).unwrap(), expected);
            let Parameter::Number(n) = serde_json::from_value(token.clone()).unwrap() else {
                panic!("expected an untagged decimal for {text}")
            };
            assert_eq!(n, expected);
            let doc = format!(r#"{{"value":{text},"raw":{text},"kind":"Scalar"}}"#);
            let buffered = serde_json::from_str::<Value>(&doc).unwrap();
            let Input::Scalar { value, raw } = serde_json::from_str(&doc).unwrap();
            assert_eq!(value, expected);
            assert_eq!(raw, token);
            let Input::Scalar { value, raw } = serde_json::from_value(buffered).unwrap();
            assert_eq!(value, expected);
            // Value dispatch has always parsed signed integer zero as i64.
            assert_eq!(raw, if text == "-0" { Value::from(0) } else { token });
        }
    }

    #[test]
    fn exact_json_typed_integer_fields_and_keys_reject_nonintegers() {
        use std::collections::BTreeMap;
        type Keys = BTreeMap<i64, bool>;
        for n in [i64::MIN, -1, 0, 1, i64::MAX] {
            let doc = format!(r#"{{"{n}":true}}"#);
            let keys: Keys = serde_json::from_str(&doc).unwrap();
            assert_eq!(keys, BTreeMap::from([(n, true)]));
            let buffered: Value = serde_json::from_str(&doc).unwrap();
            assert_eq!(serde_json::from_value::<Keys>(buffered).unwrap(), keys);
        }
        assert_eq!(
            serde_json::from_str::<u64>("18446744073709551615").unwrap(),
            u64::MAX
        );
        for text in [
            "-0",
            "0.0",
            "1e0",
            "1e9999",
            "-9223372036854775809",
            "18446744073709551616",
        ] {
            let error = serde_json::from_str::<i64>(text).unwrap_err();
            assert!(error.is_data());
            assert_eq!((error.line(), error.column()), (1, text.len()));
            let doc = format!(r#"{{"{text}":true}}"#);
            assert!(serde_json::from_str::<Keys>(&doc).is_err());
            let buffered: Value = serde_json::from_str(&doc).unwrap();
            assert!(serde_json::from_value::<Keys>(buffered).is_err());
        }
        for text in ["1.", "01", "1e+", "-", "1e-9999", "1e9999", "1e-100"] {
            assert!(serde_json::from_str::<Q>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn raster_grid_matches_reference_at_midpoints() {
        for exponent in -99..90 {
            let step = Q(n!(1I256) << ((128 + exponent - 23) as u32));
            let anchor = Q(n!(1I256) << ((128 + exponent) as u32));
            for i in 0..9 {
                let x = anchor + step * q(i) / q(2);
                for signed in [x, -x] {
                    assert_eq!(
                        raster_grid(signed),
                        Q::decode_component(signed.encode_component())
                    );
                }
            }
        }
    }
    #[test]
    fn round_trip_normal_and_subnormal_boundaries() {
        for sign in [0u32, 1 << 31] {
            for e in 1..254 {
                for mantissa in [0, 1, 123456, 0x7fffff] {
                    let x = (sign | (e << 23) | mantissa).to_le_bytes();
                    if e >= 22 || mantissa == 0 {
                        assert_eq!(Q::decode_component(x).encode_component(), x);
                        assert_eq!(raster_grid(Q::decode_component(x)), Q::decode_component(x));
                    }
                }
            }
            for mantissa in [1 << 21, 1 << 22, 3 << 21] {
                let x = (sign | mantissa).to_le_bytes();
                assert_eq!(Q::decode_component(x).encode_component(), x);
            }
        }
        for e in 950..1150 {
            for bits in [0u64, 1, 0xFFFFFFFFFFFFF, 1 << 63, 0x8000_1111_2222_3333] {
                let code = e << 52 | bits;
                let v = Q::from_bits(
                    code >> 63 != 0,
                    e as i32 - 1075,
                    (code & ((1 << 52) - 1)) | (1 << 52),
                );
                assert_eq!(v.bits(52, 1023), code);
            }
        }
    }
}

macro_rules! vector_serde {
    ($name:ident,$n:literal) => {
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                self.to_array().serialize(s)
            }
        }
    };
}
vector_serde!(V2, 2);
vector_serde!(V3, 3);
vector_serde!(V4, 4);

impl<'de> Deserialize<'de> for Q {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde_json::Number::deserialize(d)?
            .to_string()
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
