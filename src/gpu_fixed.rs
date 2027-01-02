//! Sign-magnitude Q127.128 wire values. One sign bit is available because
//! the most negative two's-complement code is not a valid model quantity.
//! Each scalar occupies exactly two D3D constant registers.
use crate::{
    error::{Error, Result as Outcome},
    fixed::{Q, ZERO},
};
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Wide(pub [u32; 8]);

impl Wide {
    pub fn value(self) -> Q {
        let mut words = self.0;
        let sign = words[7] >> 31;
        words[7] &= 0x7fffffff;
        let magnitude = Q(bnum::types::I256::from_le_bytes(
            words
                .map(u32::to_le_bytes)
                .as_flattened()
                .try_into()
                .unwrap(),
        ));
        if sign == 0 { magnitude } else { -magnitude }
    }
}
pub fn scalar(x: Q) -> Outcome<Wide> {
    if !x.is_finite() {
        return Err(Error::new("gpu_range", "undefined Q127.128 component"));
    }
    let bytes = x.0.abs().to_le_bytes();
    let mut words = std::array::from_fn(|i| u32::from_le_bytes(bytes.as_chunks::<4>().0[i]));
    words[7] |= u32::from(x < ZERO) << 31;
    Ok(Wide(words))
}
pub fn pack<const N: usize>(values: [Q; N]) -> Outcome<[Wide; N]> {
    let mut dst = [Wide::default(); N];
    for (v, x) in dst.iter_mut().zip(values) {
        *v = scalar(x)?;
    }
    Ok(dst)
}
pub fn rows<const N: usize, const M: usize>(values: [[Q; N]; M]) -> Outcome<[[Wide; N]; M]> {
    let mut dst = [[Wide::default(); N]; M];
    for (v, x) in dst.iter_mut().zip(values) {
        *v = pack(x)?;
    }
    Ok(dst)
}
#[test]
fn signed_round_to_even_and_bounds() {
    use crate::fixed::*;
    use bnum::{n, types::I256};
    let ulp = Q(n!(1I256) << 64u32);
    let exact = |x: Q| {
        let packed = scalar(x).unwrap();
        assert_eq!(packed.value(), x);
        let mut words = packed.0;
        let sign = words[7] >> 31;
        words[7] &= 0x7fffffff;
        let v = Q(I256::from_le_bytes(
            words
                .map(u32::to_le_bytes)
                .as_flattened()
                .try_into()
                .unwrap(),
        ));
        assert_eq!(if sign == 1 { -v } else { v }, x)
    };
    for sign in [ONE, -ONE] {
        for e in 0..255u32 {
            exact(sign * Q(n!(1I256) << e));
        }
        // Former Q63.64 ties, underflow and overflow now retain every bit.
        for v in [
            ulp * q(3) * MID,
            ulp * q(5) * MID,
            ulp * MID,
            q(1u64 << 63),
            q(1u64 << 63) - ulp * MID,
            q(1u64 << 63) - ulp,
            Q::MAX,
        ] {
            exact(sign * v);
        }
    }
    exact(ZERO);
    assert!(scalar(INVALID).is_err());
}
