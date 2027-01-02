//! Integer GGX quadrature for a latitude-longitude environment.
//! Longitude is a rotation of a common row kernel, so the CORDIC vector
//! angles and mip selection need evaluating once per latitude and sample.
//! In [-2,2] 40 fractional bits leave room for triple products in i128.
use crate::fixed::*;
use std::sync::LazyLock;
const B: u32 = 40;
const U: i64 = 1 << B;
fn fixed(x: Q) -> i64 {
    (x * q(U))
        .round()
        .int()
        .try_into()
        .expect("bounded IBL coefficient")
}
fn mul(x: i64, y: i64) -> i64 {
    ((i128::from(x) * i128::from(y) + i128::from(U / 2)) >> B) as i64
}
fn sqrt(x: i64) -> i64 {
    ((x as u128) << B).isqrt() as i64
}
fn ratio(x: i64, y: i64) -> i64 {
    (((i128::from(x) << B) + i128::from(y / 2)) / i128::from(y)) as i64
}
fn pow4(x: i64) -> i64 {
    let y = mul(x, x);
    mul(y, y)
}
fn log2(x: i64) -> i64 {
    let order = x.ilog2();
    let mut v = if order > B {
        x >> (order - B)
    } else {
        x << (B - order)
    };
    let mut bits = (i64::from(order) - i64::from(B)) * U;
    for b in (0..B).rev() {
        v = mul(v, v);
        if v >= 2 * U {
            bits += 1i64 << b;
            v >>= 1;
        }
    }
    bits
}
static ANGLES: LazyLock<[i64; 40]> =
    LazyLock::new(|| std::array::from_fn(|i| fixed(ONE.atan2(q(1i64 << i)) / TAU)));
fn turns(mut y: i64, mut x: i64) -> i64 {
    let mut angle = 0;
    if x < 0 {
        angle = if y >= 0 { U / 2 } else { -U / 2 };
        x = -x;
        y = -y
    }
    for (i, &arc) in ANGLES.iter().enumerate() {
        if y == 0 {
            break;
        }
        let dir = y.signum();
        (x, y) = (x + dir * (y >> i), y - dir * (x >> i));
        angle += dir * arc;
    }
    // Canonical longitude is [-1/2, 1/2), including the negative X axis.
    (angle + U / 2).rem_euclid(U) - U / 2
}
// Polar angle is closed at both poles, unlike the periodic longitude.
fn latitude(radius: i64, height: i64) -> i64 {
    if height == 0 {
        return U / 2;
    }
    2 * turns(radius, height).abs()
}
// Midpoint in the first dimension and binary radical inverse in the second.
fn sequence() -> [(i64, i64, i64); 256] {
    std::array::from_fn(|i| {
        let (s, c) = (TAU * q(2 * i + 1) / q(512)).sin_cos();
        (
            fixed(c),
            fixed(s),
            i64::from((i as u8).reverse_bits()) * (U / 256),
        )
    })
}
fn half_vector(a2: i64, u: i64) -> (i64, i64) {
    let z = sqrt(ratio(U - u, U - u + mul(a2, u)));
    (sqrt((U - mul(z, z)).max(0)), z)
}
pub static DIRECTIONS: LazyLock<Vec<[u32; 4]>> = LazyLock::new(|| {
    let seq = sequence();
    let mut rows = Vec::with_capacity(1024 * 256);
    for level in 1..=7 {
        let diffuse = level == 7;
        let h = if level == 1 { 256 } else { 128 };
        let rough = if level <= 2 {
            3 * level * U / 40
        } else {
            3 * U / 20 + (level - 2) * 17 * U / 80
        };
        let alpha2 = pow4(rough);
        let mut total = 0i64;
        let kernel = seq.map(|(cos, sin, u)| {
            let (r, z, area) = if diffuse {
                let z = sqrt(U - u);
                (sqrt(u), z, log2(ratio(U, z)))
            } else {
                let (r, h) = half_vector(alpha2, u);
                let d = U + mul(alpha2 - U, mul(h, h));
                (
                    2 * mul(h, r),
                    2 * mul(h, h) - U,
                    2 * log2(d) - log2(alpha2) + 2 * U,
                )
            };
            let weight = if diffuse { U } else { z.max(0) };
            total += weight;
            (mul(cos, r), mul(sin, r), z, weight, area)
        });
        let constant = 10 * U - log2(fixed(PI));
        for y in 0..h {
            let (s, c) = (PI * q(2 * y + 1) / q(2 * h)).sin_cos();
            let (s, c) = (fixed(s), fixed(c));
            let mut cumulative = 0;
            let mut last = 0;
            for &(dx, dy, dz, weight, area) in &kernel {
                if weight == 0 {
                    rows.push([0; 4]);
                    continue;
                }
                let horizontal = mul(s, dz) - mul(c, dy);
                let height = mul(c, dz) + mul(s, dy);
                let radius = sqrt(mul(horizontal, horizontal) + mul(dx, dx));
                let u = turns(-dx, horizontal);
                let v = latitude(radius, height);
                let mip = ((constant + area - log2(radius.max(3 * U / 1000))) / 2).clamp(0, 10 * U);
                cumulative += weight;
                let end =
                    ((i128::from(cumulative) << 32) + i128::from(total / 2)) / i128::from(total);
                rows.push([
                    ((u + 128) >> 8) as u32,
                    ((v + 128) >> 8).min(i64::from(u32::MAX)) as u32,
                    ((mip + 32768) >> 16) as u32,
                    (end - last) as u32,
                ]);
                last = end;
            }
            debug_assert_eq!(last, 1i128 << 32);
        }
    }
    rows
});
// Precompute the view-dependent Smith weights; the device integrates
// the Fresnel terms of all 256 directions for every LUT entry.
pub static VISIBILITY: LazyLock<Vec<[u32; 2]>> = LazyLock::new(|| {
    let seq = sequence();
    let mut data = Vec::with_capacity(128 * 256 * 256);
    for y in 0..128 {
        let a2 = pow4((2 * y + 1) * (U / 256));
        let kernel = seq.map(|(cos, _, u)| {
            let (r, h) = half_vector(a2, u);
            (mul(cos, r), h)
        });
        let smith = |n| sqrt(a2 + mul(U - a2, mul(n, n)));
        for x in 0..256 {
            let nv = (2 * x + 1) * (U / 512);
            let vx = sqrt(U - mul(nv, nv));
            let gv = smith(nv);
            for &(hx, hz) in &kernel {
                let vh = (mul(vx, hx) + mul(nv, hz)).clamp(0, U);
                let nl = 2 * mul(vh, hz) - nv;
                if nl <= 0 {
                    data.push([0, 0]);
                    continue;
                }
                // Cancel nv in G2 before division. For 256 samples,
                // tan(theta_h) <= alpha * sqrt(255) bounds visibility by 34.
                let vis = ratio(2 * mul(nl, vh), mul(hz, mul(nl, gv) + mul(nv, smith(nl))));
                debug_assert!((0..=34 * U).contains(&vis));
                data.push([vis, vh].map(|k| ((k + 32768) >> 16) as u32));
            }
        }
    }
    data
});

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directional_weights_and_integer_quadrature() {
        assert_eq!(latitude(0, -U), U);
        assert_eq!(latitude(0, U), 0);
        assert_eq!(latitude(U, 0), U / 2);
        assert_eq!(DIRECTIONS.len(), 1024 * 256);
        for row in DIRECTIONS.as_chunks::<256>().0 {
            assert_eq!(row.iter().map(|t| u64::from(t[3])).sum::<u64>(), 1 << 32);
            assert!(row.iter().all(|t| t[2] <= 10 << 24));
        }
        for i in 1..=128 {
            let x = q(i) / q(127);
            assert!((log2(fixed(x)) - fixed(x.log2())).abs() < 512);
            let a = (x * TAU) % TAU - PI;
            let (s, c) = a.sin_cos();
            assert!((turns(fixed(s), fixed(c)) - fixed(a / TAU)).abs() < 256);
        }
    }
}
