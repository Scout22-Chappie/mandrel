//! Subdivision bust with orbital sockets, constant topology through closure.
use super::*;
use crate::{
    mesh::Shape,
    morph::Warp,
    scene::{Part, Scene},
    skinning::{Rig, Weights},
};
use serde_json::{Value, json};
mod measure;
mod optics;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portrait {
    pub wearer: Option<outfit::Wearer>,
    width_mm: Q,
    eye_spacing_mm: Q,
    mouth_width_mm: Q,
    nose_projection_mm: Q,
    glasses: u8,
    ear_material: Option<String>,
    brows: Option<Brows>,
    frame: optics::Frame,
    warps: Vec<Warp>,
    #[serde(default)]
    fairing: Vec<crate::morph::Brush>,
    reference: measure::Reference,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Brows {
    material: String,
    rise_mm: [Q; 2],
    arch_mm: [Q; 2],
}

fn eye(s: Q, d: Q) -> V {
    v(s * d, ZERO, num(76))
}
// Inner rim wraps to a concave closed socket. The returning surface stays
// outside the cornea even when a linear keyframe takes a chord of the arc.
pub(super) fn orbit(c: &mut Surface, mut prev: Ring, a: Vec<Q>, s: Q, d: Q, w: Q) {
    for k in 0..=18 {
        let next = c.ring(a.len(), |_, j| {
            let (u, b) = a[j].sin_cos();
            let upper = u > ZERO;
            let (rx, top, bottom) = [
                (
                    (num(218) / num(10)),
                    (num(192) / num(10)),
                    (num(133) / num(10)),
                ),
                (
                    (num(196) / num(10)),
                    (num(143) / num(10)),
                    (num(108) / num(10)),
                ),
                (num(18), (num(103) / num(10)), (num(88) / num(10))),
                ((num(166) / num(10)), (num(84) / num(10)), num(7)),
                (num(16), (num(75) / num(10)), (num(64) / num(10))),
                (
                    (num(1565) / num(100)),
                    (num(695) / num(100)),
                    (num(60) / num(10)),
                ),
                (
                    (num(1545) / num(100)),
                    (num(632) / num(100)),
                    (num(56) / num(10)),
                ),
                (
                    (num(152) / num(10)),
                    (num(557) / num(100)),
                    (num(439) / num(100)),
                ),
                (
                    (num(1495) / num(100)),
                    (num(517) / num(100)),
                    (num(392) / num(100)),
                ),
                (
                    (num(1485) / num(100)),
                    (num(51) / num(10)),
                    (num(389) / num(100)),
                ),
                (num(15), (num(576) / num(100)), (num(532) / num(100))),
            ][k.min(10)];
            let x = b * rx;
            let extent = if upper { top } else { bottom };
            // Relax the tarsal arc while leaving the orbital wall fixed.
            let relax = [
                ZERO,
                ZERO,
                (num(28) / num(100)),
                (num(64) / num(100)),
                (num(9) / num(10)),
                ONE,
                ONE,
                ONE,
                ONE,
                ONE,
                ZERO,
            ][k.min(10)];
            let aperture = extent
                - relax
                    * if upper {
                        num(56) / num(100)
                    } else {
                        num(42) / num(100)
                    };
            let sweep = u
                * (ONE - (num(48) / num(100)) * b * b)
                * (aperture
                    + if upper {
                        (num(27) / num(100)) * b * s
                    } else {
                        ZERO
                    });
            // Oblique margins overlap in projection without co-locating vertices.
            // Roll the margin forward while the tarsal plate descends.
            // Give both sides independent arc stations around the wet seam.
            let closed = if upper {
                [
                    (num(192) / num(10)),
                    (num(141) / num(10)),
                    (num(93) / num(10)),
                    (num(62) / num(10)),
                    (num(41) / num(10)),
                    (num(186) / num(100)),
                    -(num(48) / num(100)),
                    -(num(260) / num(100)),
                    -(num(200) / num(100)),
                    -(num(31) / num(100)),
                    (num(576) / num(100)),
                ]
            } else {
                [
                    -(num(133) / num(10)),
                    -(num(108) / num(10)),
                    -(num(88) / num(10)),
                    -num(7),
                    -(num(634) / num(100)),
                    -(num(559) / num(100)),
                    -(num(468) / num(100)),
                    -(num(383) / num(100)),
                    -(num(313) / num(100)),
                    -(num(156) / num(100)),
                    -(num(532) / num(100)),
                ]
            };
            let corner = [
                ZERO,
                ZERO,
                ZERO,
                ZERO,
                ZERO,
                ZERO,
                (num(5) / num(100)),
                (num(18) / num(100)),
                (num(36) / num(100)),
                (num(48) / num(100)),
                ZERO,
            ][k.min(10)];
            // Slide the contact line across the bevel, keeping the wet margins separated.
            let shear = [
                ZERO,
                ZERO,
                ZERO,
                ZERO,
                ZERO,
                -(num(12) / num(100)),
                -(num(32) / num(100)),
                -(num(54) / num(100)),
                -(num(4) / num(100)),
                (num(68) / num(100)),
                ZERO,
            ][k.min(10)];
            let depth = ((closed[k.min(10)] + shear) * u.abs() + corner * u * b * b)
                * (ONE - (num(48) / num(100)) * b * b);
            let y = (num(51) / num(100)) * b * s
                + if k >= 10 {
                    sweep
                } else {
                    sweep + (depth - sweep) * w
                };
            let center = eye(s, d) + V::Y * num(1625);
            let mut pt = center + v(x, y, ZERO);
            // Medial canthus, pupil and lateral canthus depths at each fold.
            // Depth changes along the orbital rim, independent of eccentricity.
            let r = x.hypot(y);
            let rad = num(1757) / num(100);
            if k <= 9 {
                let (inner, up, down, outer) = [
                    (
                        (num(1002) / num(10)),
                        (num(993) / num(10)),
                        (num(981) / num(10)),
                        (num(784) / num(10)),
                    ),
                    (
                        (num(991) / num(10)),
                        (num(986) / num(10)),
                        (num(968) / num(10)),
                        (num(808) / num(10)),
                    ),
                    (
                        (num(979) / num(10)),
                        (num(961) / num(10)),
                        (num(959) / num(10)),
                        (num(830) / num(10)),
                    ),
                    (
                        (num(973) / num(10)),
                        (num(953) / num(10)),
                        (num(957) / num(10)),
                        (num(845) / num(10)),
                    ),
                    (
                        (num(971) / num(10)),
                        (num(9498) / num(100)),
                        (num(9563) / num(100)),
                        (num(852) / num(10)),
                    ),
                    (
                        (num(969) / num(10)),
                        (num(9545) / num(100)),
                        (num(9554) / num(100)),
                        (num(8565) / num(100)),
                    ),
                    (
                        (num(966) / num(10)),
                        (num(9537) / num(100)),
                        (num(9534) / num(100)),
                        (num(8603) / num(100)),
                    ),
                    (
                        (num(963) / num(10)),
                        (num(9514) / num(100)),
                        (num(9496) / num(100)),
                        (num(862) / num(10)),
                    ),
                    (
                        (num(957) / num(10)),
                        (num(9464) / num(100)),
                        (num(9458) / num(100)),
                        (num(861) / num(10)),
                    ),
                    (
                        (num(931) / num(10)),
                        (num(9324) / num(100)),
                        (num(9332) / num(100)),
                        (num(8596) / num(100)),
                    ),
                ][k];
                let (m, o) = (
                    if upper { up } else { down },
                    if b * s > ZERO { outer } else { inner },
                );
                let a = (b * s).abs();
                let roll = if b * s > ZERO {
                    positive_power(a, num(18) / num(10))
                } else {
                    positive_power(a, num(146) / num(100))
                };
                pt.z = m + (o - m) * roll;
                if !upper && k <= 7 {
                    // Blend the orbital margin into the malar pad in face
                    // space, instead of embossing the lower concentric rings.
                    let lateral = pt.x.abs() - d;
                    let fold = gauss(y + (num(645) / num(100)), num(17) / num(10))
                        * gauss(lateral, num(11));
                    let malar = gauss(lateral - num(4), num(23)) * gauss(y + num(24), num(14));
                    let slope =
                        (num(31) / num(100)) * lateral + (num(18) / num(1000)) * lateral * lateral;
                    let patch = (num(9442) / num(100)) - slope
                        + (num(46) / num(10)) * malar
                        + (num(68) / num(100)) * fold;
                    let q = [
                        (num(9) / num(10)),
                        (num(97) / num(100)),
                        (num(96) / num(100)),
                        (num(96) / num(100)),
                        (num(94) / num(100)),
                        (num(83) / num(100)),
                        (num(55) / num(100)),
                        (num(21) / num(100)),
                    ][k] * gauss(lateral, num(22));
                    pt.z += q * (patch - pt.z);
                }
                let lift = if upper {
                    [
                        ZERO,
                        ZERO,
                        ZERO,
                        (num(10) / num(100)),
                        -(num(33) / num(100)),
                        (num(3) / num(100)),
                        (num(32) / num(100)),
                        (num(29) / num(100)),
                        ZERO,
                        ZERO,
                    ]
                } else {
                    [ZERO; 10]
                };
                pt.z += u.abs() * lift[k];
                pt.z += w
                    * u.abs()
                    * if upper {
                        [
                            ZERO,
                            ZERO,
                            ZERO,
                            (num(43) / num(100)),
                            (num(94) / num(100)),
                            (num(67) / num(100)),
                            (num(49) / num(100)),
                            (num(44) / num(100)),
                            -(num(16) / num(100)),
                            ZERO,
                        ][k]
                    } else {
                        [
                            ZERO,
                            ZERO,
                            ZERO,
                            ZERO,
                            ZERO,
                            ZERO,
                            ZERO,
                            -(num(14) / num(100)),
                            -(num(37) / num(100)),
                            ZERO,
                        ][k]
                    };

                return pt;
            }
            if k == 10 {
                pt.z += (rad * rad - r * r).sqrt();
                return pt;
            }
            let t = num(k - 10) / num(8);
            let theta = (r / rad).asin() * (ONE - t) + t * (num(289) / num(100));
            let angle = y.atan2(x);
            let phase =
                angle + (t * num(6)).min(ONE) * (a[j] - angle).sin().atan2((a[j] - angle).cos());
            let (sn, cs) = theta.sin_cos();
            center + (num(182) / num(10)) * v(sn * phase.cos(), sn * phase.sin(), cs)
        });
        let key = c.key();
        c.join(&prev, &next, key, 0);
        prev = next;
    }
    c.cap(prev, false, ZERO);
}
fn ear(s: Q, width: Q) -> Surface {
    let mut c = Surface::default();
    let mut prev = vec![];
    // The conchal bowl, antihelix, scapha and helix share one returning skin.
    for (i, (r, h)) in [
        ((num(15) / num(100)), -num(7)),
        ((num(7) / num(10)), -num(5)),
        ((num(93) / num(100)), ZERO),
        (ONE, num(5)),
        ((num(99) / num(100)), num(10)),
        ((num(88) / num(100)), (num(122) / num(10))),
        ((num(78) / num(100)), (num(105) / num(10))),
        ((num(73) / num(100)), num(5)),
        ((num(64) / num(100)), num(6)),
        ((num(57) / num(100)), (num(89) / num(10))),
        // The conchal floor returns above the temporal skin, inside the
        // antihelix. Leave the posterior root embedded for attachment.
        ((num(47) / num(100)), (num(935) / num(100))),
        ((num(36) / num(100)), (num(755) / num(100))),
        ((num(19) / num(100)), (num(585) / num(100))),
    ]
    .into_iter()
    .enumerate()
    {
        let ring = c.ring(24, |t, _| {
            let (u, b) = (-t * s).sin_cos();
            let tragus = gauss(u + (num(17) / num(100)), num(32) / num(100))
                * b.max(ZERO)
                * gauss(r - (num(47) / num(100)), num(26) / num(100));
            let z = r * (num(14) + TWO * u) * b;
            let depth = h * ((num(91) / num(100)) + (num(2) / num(10)) * u) + tragus * num(6);
            let lobe = (-u).max(ZERO) * r;
            let tuck = (ONE - u.max(ZERO)).powi(2);
            v(
                s * (width * MID + depth * (num(8) / num(10))
                    - z * ((num(49) / num(100)) - (num(19) / num(100)) * tuck)
                    - (num(37) / num(10))
                    + (num(21) / num(10)) * u
                    - (num(19) / num(10)) * tuck
                    + (num(11) / num(10)) * lobe),
                -num(22) + r * (num(295) / num(10)) * u + (num(43) / num(10)) * lobe * lobe,
                -num(5)
                    + z * ((num(83) / num(100)) + (num(16) / num(100)) * tuck)
                    + depth * (num(54) / num(100))
                    - r * num(6) * u
                    + (num(21) / num(10)) * lobe,
            )
        });
        if i == 0 {
            c.cap(ring.clone(), true, ZERO)
        } else {
            let key = c.key();
            c.join(&prev, &ring, key, 0);
        }
        prev = ring
    }
    c.cap(prev, false, ZERO);
    c
}
type Generated = BTreeMap<String, BTreeMap<String, Vec<crate::fixed::V3>>>;
impl Portrait {
    fn skull(&self, w: Q) -> Result<(crate::subdiv::Cage, BTreeMap<String, usize>)> {
        let mut c = Surface::default();
        let mut neck = vec![];
        if let Some(body) = &self.wearer {
            neck = body.trunk(&mut c);
        }
        for (i, (y, r, z)) in [
            (-num(214), num(151), num(96)),
            (-num(211), num(151), num(96)),
            (-num(196), num(141), num(89)),
            (-num(180), num(107), num(78)),
            (-num(163), num(76), num(68)),
            (-num(146), num(60), num(58)),
            (-num(128), num(53), num(55)),
            (-num(113), num(51), num(53)),
            (-num(103), num(50), num(54)),
            (-num(98), num(49), num(57)),
            (-num(99), num(48), num(65)),
        ]
        .into_iter()
        .enumerate()
        {
            if self.wearer.is_some() && i < 4 {
                continue;
            }
            let row = c.ring(32, |t, _| {
                if let Some(body) = &self.wearer
                    && i <= 6
                {
                    let (x, front, z0) = [
                        (num(63), num(51), -num(6)),
                        (num(55), num(48), -num(4)),
                        (num(51), num(48), -num(4)),
                    ][i - 4];
                    let lean = body.trunk_z_mm
                        * [(num(7) / num(10)), (num(35) / num(100)), (num(1) / num(10))][i - 4];
                    return v(x * t.sin(), num(1625) + y, z0 + lean + front * t.cos());
                }
                let a = (t + PI - ((t + PI) / TAU).floor() * TAU) - PI;
                // Keep the posterior and lateral stations ordered through the throat turn.
                let level = if i >= 7 {
                    [-num(114), -num(104), -num(96), -num(90)][i - 7]
                } else {
                    y
                };
                let ridge = gauss(
                    a.abs() - ((num(32) / num(100)) + (level + num(185)) * (num(12) / num(1000))),
                    num(26) / num(100),
                ) * (num(245) / num(100));
                let center = [
                    -num(12),
                    -num(12),
                    -num(11),
                    -num(10),
                    -num(9),
                    -num(8),
                    -num(7),
                    -num(6),
                    -num(6),
                    -num(6),
                    -num(6),
                ][i];
                v(
                    (r + ridge) * t.sin(),
                    num(1625)
                        + if i >= 7 {
                            level + (y - level) * a.cos().max(ZERO).powi(3)
                        } else {
                            y + if i > 2 { num(5) * a.sin().abs() } else { ZERO }
                        },
                    // Throat recedes as the trapezius expands. The back
                    // and the clavicular opening have separate sagittal radii.
                    (if i >= 7 && t.cos() < ZERO {
                        [num(47), num(46), num(46), num(47)][i - 7]
                    } else {
                        let anterior = [
                            num(96),
                            num(90),
                            num(55),
                            num(36),
                            num(43),
                            num(52),
                            num(55),
                            num(54),
                            num(55),
                            num(57),
                            num(65),
                        ][i];
                        z + (anterior - z) * t.cos().max(ZERO).powi(2)
                    } + ridge)
                        * t.cos()
                        + center
                        + (num(14) / num(10))
                            * gauss(a, num(31) / num(100))
                            * gauss(y + num(121), num(16)),
                )
            });
            if neck.is_empty() {
                c.cap(row.clone(), true, num(78) / num(100))
            } else {
                let k = c.key();
                c.join(&neck, &row, k, 0);
            }
            neck = row;
        }
        let h = Head {
            width_mm: self.width_mm,
            occiput_depth_mm: num(105),
            chin_mm: num(1517),
            eye_spacing_mm: self.eye_spacing_mm,
            orbit_depth_mm: num(10),
            nose_projection_mm: self.nose_projection_mm,
            mouth_width_mm: self.mouth_width_mm,
        };
        face::skull_base(&h, &mut c, &neck, Some(w));
        for p in &mut c.p {
            p.y -= num(1625);
            // Compress only the upper cranial vault. Preserve the orbital
            // landmarks and carry the growth domains on the new surface.
            if p.y > num(25) {
                let t = ((p.y - num(25)) / num(100)).min(ONE);
                p.y -= num(12) * t * t * (num(3) - TWO * t);
                p.z -= num(6) * gauss(p.y - num(65), num(33)) * t * p.z.max(ZERO) / num(95);
            }
        }

        if self.wearer.is_some() {
            for k in
                c.f.iter()
                    .map(|f| f.0)
                    .filter(|&k| k <= 27)
                    .collect::<BTreeSet<_>>()
            {
                c.uv.push((k, (num(32) / num(100))))
            }
        }
        let mut o = Output::default();
        o.landmarks.scale = ONE;
        o.tissue("head", "skin", c, 3);
        let Shape::Subdiv { mut cage } = o.pieces.pop().unwrap().1.shape else {
            unreachable!()
        };
        cage.warps = self.warps.clone();
        cage.fairing = self.fairing.clone();
        Ok((cage, o.landmarks.vertices))
    }
    pub fn build(&self) -> Result<Output> {
        if !((num(1340) / num(10))..=num(180)).contains(&self.width_mm)
            || !((num(570) / num(10))..=num(70)).contains(&self.eye_spacing_mm)
            || !((num(410) / num(10))..=num(62)).contains(&self.mouth_width_mm)
            || !((num(120) / num(10))..=num(26)).contains(&self.nose_projection_mm)
            || self.glasses > 1
        {
            return Err(Error::new(
                "invalid_portrait",
                "invalid anatomical dimensions or glasses switch",
            ));
        }
        let mut o = Output::default();
        o.landmarks.scale = ONE;
        let (cage, marks) = self.skull(ZERO)?;
        // Sample the fitted, asymmetric brow ridge before building tapered locks.
        let ridge = if self.brows.is_some() {
            let mesh = cage.evaluate(false)?;
            mesh.triangles
                .iter()
                .filter_map(|f| {
                    let v = f.indices.map(|k| mesh.positions[k as usize] * num(1000));
                    v.iter()
                        .any(|p| p.z > num(25) && (num(6)..num(46)).contains(&p.y))
                        .then_some(v)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        o.landmarks.vertices = marks;
        o.pieces.push((
            Entry {
                part_id: "head".into(),
                material: "skin".into(),
                fields: json!({}),
                parent: None,
                shared: None,
                placement: crate::fixed::Affine::IDENTITY,
            },
            PartSpec::organic(cage, Some("portrait".into())),
        ));
        o.bone("base", None, v(ZERO, -num(210), ZERO), V::ZERO, num(60));
        o.bone(
            "neck",
            Some("base"),
            v(ZERO, -num(161), ZERO),
            v(-(num(52) / num(100)), ZERO, num(15) / num(100)),
            num(38),
        );
        o.bone(
            "cranium",
            Some("neck"),
            v(ZERO, -num(69), ZERO),
            v(num(24) / num(100), num(135) / num(100), ZERO),
            num(75),
        );
        for (s, tag) in sides() {
            let center = eye(s, self.eye_spacing_mm / TWO);
            o.bone(
                &format!("gaze_{tag}"),
                Some("cranium"),
                center,
                v(-(num(11) / num(10)), num(245) / num(100), ZERO),
                num(14),
            );
            o.tissue(
                &format!("ear_{tag}"),
                self.ear_material.as_deref().unwrap_or("skin"),
                ear(s, self.width_mm),
                2,
            );
            if let Some(b) = &self.brows {
                let i = usize::from(s > ZERO);
                let (rise, arch) = (b.rise_mm[i], b.arch_mm[i]);
                if !((num(90) / num(10))..=num(23)).contains(&rise)
                    || !(ZERO..=num(12)).contains(&arch)
                {
                    return Err(Error::new(
                        "invalid_portrait",
                        "brow rise 9..23, arch 0..12 mm",
                    ));
                }
                let mut brow = Surface::default();
                for row in 0..6 {
                    let mut path = Vec::new();
                    for j in 0..=22 {
                        let t = num(j) / num(22);
                        let line = num(row);
                        let x = s
                            * (self.eye_spacing_mm / TWO - num(19)
                                + num(37) * t
                                + (line - TWO).abs() * (num(57) / num(100))
                                + line * t * (num(36) / num(100)));
                        let y = rise + arch * (PI * t).sin() - (num(18) / num(10)) * t
                            + line * ((num(119) / num(100)) - (num(87) / num(100)) * t);
                        let z = ridge
                            .iter()
                            .filter_map(|&[a, b, c]| {
                                let u = (b - a).truncate();
                                let v = (c - a).truncate();
                                let d = u.perp_dot(v);
                                if d.abs() < (num(1) / num(100000000u128)) {
                                    return None;
                                }
                                let q = V2::new(x, y) - a.truncate();
                                let r = q.perp_dot(v) / d;
                                let k = u.perp_dot(q) / d;
                                (r >= ZERO && k >= ZERO && r + k <= ONE)
                                    .then_some(a.z + r * (b.z - a.z) + k * (c.z - a.z))
                            })
                            .reduce(Q::max)
                            .ok_or_else(|| {
                                Error::new("invalid_portrait", "brow outside forehead")
                            })?;
                        let w = (num(86) / num(100)) - (num(59) / num(100)) * t;
                        path.push((
                            v(x, y, z + (num(22) / num(100))),
                            w,
                            w * (num(122) / num(100)),
                        ));
                    }
                    // Smooth the sampled depth over adjacent follicles before
                    // transporting the tube frame along the outer ridge.
                    for _ in 0..3 {
                        let mut a = path[0].0.z;
                        for j in 1..path.len() - 1 {
                            let b = path[j].0.z;
                            path[j].0.z = (a + TWO * b + path[j + 1].0.z) * (num(25) / num(100));
                            a = b;
                        }
                    }
                    brow.tube(&path, V::Y, 6, ONE, ZERO);
                }
                o.tissue(
                    if s > ZERO { "browR" } else { "browL" },
                    &b.material,
                    brow,
                    2,
                );
            }
            for (id, material, r) in [
                ("iris", "stroma", (num(1534) / num(100))),
                ("cornea", "tear", (num(1578) / num(100))),
            ] {
                let mut c = Surface::default();
                let mut prev = vec![];
                for k in 1..24 {
                    let t = num(k) * PI / num(24);
                    let row = c.ring(32, |a, _| {
                        let (u, b) = a.sin_cos();
                        let rho = r * t.sin();
                        let front = -r * t.cos();
                        let recess = if front > ZERO && id == "iris" {
                            (num(167) / num(100)) * gauss(rho, num(48) / num(10))
                        } else {
                            ZERO
                        };
                        center + v(rho * u, -rho * b, front - recess)
                    });
                    if k == 1 {
                        c.cap(row.clone(), true, ZERO)
                    } else {
                        c.join(&prev, &row, 6 + ((k - 2) / 4) * 2, 0)
                    }
                    prev = row
                }
                c.last = 20;
                c.cap(prev, false, ZERO);
                o.tissue(&format!("{id}_{tag}"), material, c, 2);
            }
            let mut car = Surface::default();
            car.tube(
                &[
                    (
                        center
                            + v(
                                -s * (num(153) / num(10)),
                                -(num(112) / num(100)),
                                num(139) / num(10),
                            ),
                        (num(33) / num(100)),
                        (num(32) / num(100)),
                    ),
                    (
                        center + v(-s * num(14), -(num(11) / num(10)), num(1204) / num(100)),
                        (num(126) / num(100)),
                        (num(145) / num(100)),
                    ),
                    (
                        center
                            + v(
                                -s * (num(119) / num(10)),
                                -(num(129) / num(100)),
                                num(119) / num(10),
                            ),
                        (num(63) / num(100)),
                        (num(38) / num(100)),
                    ),
                ],
                V::Y,
                12,
                ONE,
                ZERO,
            );
            o.tissue(&format!("caruncle_{tag}"), "rose", car, 2);
        }
        if self.glasses == 1 {
            self.frame.draw(&mut o)?;
        }
        for name in ["head", "ear_L", "ear_R", "iris_L", "iris_R"] {
            o.regions.insert(
                name.into(),
                Region {
                    part_id: name.into(),
                    charts: vec![],
                },
            );
        }
        if let Some(w) = &self.wearer {
            w.generate(&mut o)?;
        }
        Ok(o)
    }
    pub fn targets(&self, parts: &[Part], rig: &mut Rig) -> Result<Generated> {
        let mut blink = BTreeMap::new();
        blink.insert(
            "head".to_owned(),
            self.skull(ONE)?.0.evaluate(false)?.positions,
        );
        for (part, weights) in parts.iter().zip(&mut rig.weights) {
            if self.wearer.is_some() && outfit::body_part(&part.id) {
                continue;
            }
            let joint = match part.id.as_str() {
                "iris_R" | "cornea_R" => 3,
                "iris_L" | "cornea_L" => 4,
                _ => 2,
            };
            for (p, w) in part.mesh.positions.iter().zip(weights) {
                use crate::fixed::*;

                let a = ((p.y + (num(204) / num(1000))) / (num(65) / num(1000))).clamp(ZERO, ONE);
                let b = ((p.y + (num(158) / num(1000))) / (num(55) / num(1000))).clamp(ZERO, ONE);
                let blend = |v: Q| v * v * (num(3) - TWO * v);
                let ws = [
                    ONE - blend(a),
                    blend(a) * (ONE - blend(b)),
                    blend(a) * blend(b),
                    ZERO,
                ];
                *w = Weights {
                    joints: [0, 1, joint, 0],
                    weights: ws,
                };
            }
            let upper = part.id.starts_with("upperLash");
            if upper || part.id.starts_with("lowerLash") {
                let data = part
                    .mesh
                    .hair
                    .as_ref()
                    .ok_or_else(|| Error::new("invalid_portrait", "expected eyelash cards"))?;
                use crate::fixed::{q as num, *};
                let mut q = vec![];
                for card in part.mesh.positions.chunks_exact((data.steps + 1) * 5) {
                    let root = card[2] * num(1000);
                    let u = (root.x.abs() - self.eye_spacing_mm / TWO) / num(15);
                    let h = (ONE - u * u).max(ZERO).sqrt();
                    let dy = (num(132) / num(100)) * u - (num(167) / num(100)) * h - root.y
                        + if upper {
                            num(28) / num(100)
                        } else {
                            -(num(25) / num(100))
                        };
                    let dz = (if upper {
                        num(115) / num(100)
                    } else {
                        num(73) / num(100)
                    }) * h;
                    let rot = Matrix3::rotation_x(
                        (if upper {
                            num(94) / num(100)
                        } else {
                            num(14) / num(100)
                        }) * h,
                    );
                    q.extend(card.iter().map(|p| {
                        (root + V3::new(ZERO, dy, dz) + rot * (*p * num(1000) - root))
                            * (num(1) / num(1000))
                    }));
                }
                blink.insert(part.id.clone(), q);
            }
        }
        Ok(BTreeMap::from([("blink".into(), blink)]))
    }
}
