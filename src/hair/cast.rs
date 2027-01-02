//! A neutral closed growth surface for head-only studies. Coordinates in
//! millimetres, Y up, origin halfway between the closed lids.
use super::*;
use crate::fixed::{V3 as V, *};
fn g(x: Q, w: Q) -> Q {
    (-(x / w).powi(2)).exp()
}
fn profile(t: Q) -> V4 {
    // Height, half breadth, front and back landmarks. The narrow neck
    // turns under the chin before the mandible sweeps up to the ear.
    let profile: &[[Q; 4]] = &[
        [-q(179), q(79), q(49), -q(79)],
        [-q(177), q(81), q(51), -q(81)],
        [-q(169), q(74), q(46), -q(76)],
        [-q(145), q(54), q(38), -q(67)],
        [-q(124), q(48), q(36), -q(63)],
        [-q(117), q(47), q(41), -q(64)],
        [-q(113), q(46), q(54), -q(65)],
        [-q(110), q(45), q(75), -q(67)],
        [-q(106), q(46), q(85), -q(69)],
        [-q(99), q(50), q(90), -q(74)],
        [-q(90), q(54), q(91), -q(79)],
        [-q(76), q(61), q(90), -q(85)],
        [-q(60), q(67), q(89), -q(92)],
        [-q(45), q(70), q(89), -q(98)],
        [-q(32), q(72), q(89), -q(101)],
        [-q(25), q(73), q(89), -q(102)],
        [-q(18), q(74), q(89), -q(103)],
        [-q(11), q(75), q(89), -q(104)],
        [-q(6), q(76), q(89), -q(104)],
        [-TWO, (q(765) / q(10)), q(89), -q(104)],
        [TWO, q(77), q(89), -q(104)],
        [q(6), q(77), q(89), -q(104)],
        [q(12), q(77), q(90), -q(104)],
        [q(21), q(76), q(90), -q(103)],
        [q(36), q(74), q(87), -q(100)],
        [q(51), q(70), q(81), -q(94)],
        [q(65), q(64), q(72), -q(86)],
        [q(78), q(55), q(61), -q(74)],
        [q(90), q(44), q(47), -q(60)],
        [q(100), q(31), q(31), -q(44)],
        [q(106), q(19), q(16), -q(30)],
        [q(109), q(9), q(4), -q(18)],
        [(q(10995) / q(100)), TWO, -(q(46) / q(10)), -(q(94) / q(10))],
    ];
    let u = t * q(profile.len() - 1);
    let i = (u.floor().int() as usize).min(profile.len() - 2);
    let f = u - q(i);
    let [a, b, c, d] = [
        i.saturating_sub(1),
        i,
        i + 1,
        (i + 2).min(profile.len() - 1),
    ]
    .map(|j| V4::from_array(profile[j]));
    b + MID * f * (c - a + f * (TWO * a - q(5) * b + q(4) * c - d + f * (q(3) * (b - c) + d - a)))
}
fn skull(theta: Q, t: Q) -> V {
    let [h, r, front, rear] = profile(t).to_array();
    let (s, c) = theta.sin_cos();
    let x = s * r;
    let y = h + (ONE - c.max(ZERO).powi(3)) * g(h + q(105), q(34)) * q(19);
    let mut z = -q(7)
        + c * if c >= ZERO {
            front + q(7)
        } else {
            -q(7) - rear
        };
    let a = x.abs();
    if c > ZERO {
        let u = (a - q(32)) / q(16);
        let lid = -(q(28) / q(10)) + (q(245) / q(100)) * u * u + (q(14) / q(10)) * u;
        let eye = g(u * u, q(104) / q(100));
        let arch = (q(157) / q(10)) + (q(31) / q(10)) * g(u - (q(32) / q(100)), q(75) / q(100));
        let lip =
            -q(61) + (q(115) / q(100)) * g(a - q(6), q(4)) - (q(14) / q(10)) * g(a - q(19), q(5));
        let relief = q(9) * g(a - q(43), q(28)) * g(y + q(18), q(30))
            + (q(37) / q(10)) * g(a - q(37), q(28)) * g(y + q(72), q(36))
            + (q(66) / q(10)) * g(a - q(32), q(24)) * g(y - arch, q(9))
            - (q(45) / q(10)) * g(a - q(31), q(21)) * g(y - q(4), q(10))
            + eye
                * ((q(59) / q(10)) * g(y - lid - TWO, q(56) / q(10))
                    - (q(28) / q(10)) * g(y - lid, q(115) / q(100))
                    - (q(105) / q(100)) * g(y - lid - q(7), q(165) / q(100)))
            + (q(132) / q(10)) * g(x, q(108) / q(10)) * g(y + q(19), q(28))
            + (q(136) / q(10)) * g(x, q(109) / q(10)) * g(y + q(32), q(88) / q(10))
            + (q(86) / q(10))
                * g(a - (q(115) / q(10)), q(51) / q(10))
                * g(y + q(36), q(55) / q(10))
            - (q(31) / q(10)) * g(a - q(8), q(3)) * g(y + q(40), TWO)
            + (q(42) / q(10)) * g(x, q(24)) * g(y + q(61), q(22))
            - (q(15) / q(10)) * g(x, q(28) / q(10)) * g(y + q(49), q(6))
            + g(a * a, q(400))
                * (q(4) * g(y - lip - q(3), q(4))
                    + (q(49) / q(10)) * g(y - lip + (q(45) / q(10)), q(44) / q(10))
                    - TWO * g(y - lip, q(145) / q(100)))
            + TWO * g(x, q(15)) * g(y + q(92), q(8));
        z += relief * c;
    }
    V::new(x, y, z)
}
fn ear(theta: Q, t: Q) -> V {
    let (v, r) = ((t - MID) * (q(302) / q(100))).sin_cos();
    let (s, c) = theta.sin_cos();
    let z = c * r;
    let rim = (v * v + z * z).sqrt();
    let depth = q(6) * s * r
        + s.max(ZERO)
            * (q(5) * g(rim - (q(82) / q(100)), q(14) / q(100))
                - (q(42) / q(10)) * g(z + (q(4) / q(100)), q(36) / q(100)) * g(v, q(62) / q(100))
                + (q(22) / q(10))
                    * g(z + (q(30) / q(100)), q(14) / q(100))
                    * g(v - (q(2) / q(10)), q(37) / q(100))
                + (q(31) / q(10))
                    * g(z - (q(39) / q(100)), q(2) / q(10))
                    * g(v + (q(14) / q(100)), q(21) / q(100)));
    V::new(
        (q(762) / q(10)) + depth + TWO * v - TWO * z,
        -q(10) + q(31) * v,
        -q(4) + q(16) * z - q(5) * v,
    )
}
pub fn build(auricle: bool) -> Result<Mesh> {
    let mut m = Mesh::default();
    let (nu, nv) = if auricle { (64, 48) } else { (192, 128) };
    let index = |i: usize, j| (j * nu + i % nu) as u32;
    let mut groups = vec![];
    for j in 0..=nv {
        for i in 0..nu {
            let a = crate::fixed::TAU * q(i) / q(nu);
            let t = q(j) / q(nv);
            let p = if auricle { ear(a, t) } else { skull(a, t) };
            m.positions.push(p * (q(1) / q(1000)));
        }
    }
    for j in 0..nv {
        for i in 0..nu {
            let [a, b, c, d] = [
                index(i, j),
                index(i + 1, j),
                index(i + 1, j + 1),
                index(i, j + 1),
            ];
            for ids in [[a, b, c], [c, d, a]] {
                m.triangle(ids, [V::ZERO; 3]);
                groups.push((i / 16 + j / 16 * (nu / 16)) as u32);
            }
        }
    }
    let sides = m.triangles.len();
    for j in [0, nv] {
        let center = m.positions.len() as u32;
        m.positions.push(
            (0..nu)
                .map(|i| m.positions[index(i, j) as usize])
                .sum::<V>()
                / q(nu),
        );
        for i in 0..nu {
            let mut tri = [center, index(i, j), index(i + 1, j)];
            if j == 0 {
                tri.swap(1, 2)
            }
            m.triangle(tri, [V::ZERO; 3]);
            groups.push(200 + j as u32);
        }
    }
    let mut normals = vec![V::ZERO; m.positions.len()];
    for (i, f) in m.triangles.iter_mut().enumerate() {
        let [a, b, c] = f.indices.map(|k| m.positions[k as usize]);
        let n = (b - a).cross(c - a).normalize();
        if i < sides {
            for k in f.indices {
                normals[k as usize] += n;
            }
        }
        f.normals = [n; 3];
    }
    for f in &mut m.triangles[..sides] {
        f.normals = f.indices.map(|k| normals[k as usize].normalize());
    }
    crate::lscm::unwrap(&mut m, groups)?;
    Ok(m)
}
