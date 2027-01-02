//! Assembly in the portrait's eye frame. The paper solver uses floor coordinates.
use super::*;
use crate::{
    scene::{Bounds, Part},
    skinning::{Rig, Weights},
};

fn eye_height() -> Q {
    num(13) / num(8)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wearer {
    hands: Hands,
    flexion_deg: [Q; 3],
    pub pose: u8,
    pronation_deg: Q,
    elbow_deg: Q,
    shoulder_mm: [Q; 3],
    trunk_scale: Q,
    arm_scale: Q,
    pub(super) trunk_z_mm: Q,
    ankle_z_mm: Q,
    knee_advance_mm: Q,
    balance_mm: Q,
    thumb_drop_deg: Q,
    abduction_deg: Q,
    elbow_forward_deg: Q,
    pub footwear: String,
    pub ankle_span_mm: Q,
    pub heel_mm: Q,
}
impl Wearer {
    pub(super) fn trunk(&self, c: &mut Surface) -> Ring {
        let mut prev = vec![];
        for (i, (y, x, r, z)) in [
            (num(805), num(39), num(35), ZERO),
            (num(829), num(102), num(70), ZERO),
            (num(880), num(149), num(96), ZERO),
            (num(935), num(154), num(98), ZERO),
            (num(1000), num(145), num(92), ZERO),
            (num(1090), num(139), num(88), ZERO),
            (num(1180), num(150), num(102), ZERO),
            (num(1260), num(160), num(108), num(3)),
            (num(1320), num(166), num(103), ZERO),
            (num(1364), num(206), num(88), -TWO),
            (num(1398), num(185), num(79), -num(3)),
            (num(1428), num(134), num(64), -num(5)),
            (num(1452), num(76), num(53), -num(6)),
        ]
        .into_iter()
        .enumerate()
        {
            let row = c.ring(32, |t, _| {
                let p = t.sin();
                let f = t.cos();
                let relief = gauss(p.abs() - (num(44) / num(100)), num(3) / num(10))
                    * gauss(y - num(1260), num(75))
                    * (num(24) / num(10));
                let scale = ONE
                    + (self.trunk_scale - ONE)
                        * ((y - num(860)) / num(210)).clamp(ZERO, ONE)
                        * ((num(1460) - y) / num(65)).clamp(ZERO, ONE);
                v(
                    x * scale * p,
                    y,
                    z + self.trunk_z_mm + r * f + relief * f.max(ZERO),
                )
            });
            if i == 0 {
                c.cap(row.clone(), true, ZERO)
            } else {
                let k = c.key();
                c.join(&prev, &row, k, 0)
            }
            prev = row;
        }
        prev
    }
}
pub fn body_part(id: &str) -> bool {
    id.starts_with("arm_left")
        || id.starts_with("arm_right")
        || id.starts_with("leg_")
        || id.starts_with("nails_")
        || matches!(id, "trousers" | "tee")
        || id.contains('.')
}
fn side(s: Q) -> &'static str {
    if s > ZERO { "right" } else { "left" }
}
impl Wearer {
    pub fn arm_frame(&self, s: Q) -> Affine {
        let (a, [x, y, z]) = if self.pose == 1 {
            (
                num(90),
                [num(192) * self.trunk_scale, num(1373), self.trunk_z_mm],
            )
        } else {
            (self.abduction_deg, self.shoulder_mm)
        };
        Affine::from_translation(v(s * x, y, z) * (num(1) / num(1000)))
            * Affine::from_axis_angle(V::Z, (s * a).to_radians())
    }
    pub(super) fn generate(&self, o: &mut Output) -> Result<()> {
        if self.pose > 1
            || !((num(8) / num(10))..=(num(12) / num(10))).contains(&self.trunk_scale)
            || !((num(75) / num(100))..=(num(12) / num(10))).contains(&self.arm_scale)
            || !(ZERO..=num(33)).contains(&self.thumb_drop_deg)
            || !(ZERO..=num(55)).contains(&self.pronation_deg)
            || !(ZERO..=num(10)).contains(&self.elbow_deg)
            || !(ZERO..=num(25)).contains(&self.abduction_deg)
            || !(ZERO..=num(28)).contains(&self.elbow_forward_deg)
            || !((num(250) / num(10))..=num(65)).contains(&self.hands.opposition_deg)
            || !((num(1600) / num(10))..=num(270)).contains(&self.ankle_span_mm)
        {
            return Err(Error::new(
                "invalid_wearer",
                "invalid pose, thumb or stance",
            ));
        }
        o.bone(
            "chest",
            Some("base"),
            v(ZERO, -num(397), self.trunk_z_mm),
            v(num(8) / num(100), ZERO, ZERO),
            num(110),
        );
        o.bone(
            "spine",
            Some("base"),
            v(ZERO, -num(532), self.trunk_z_mm),
            V::ZERO,
            num(95),
        );
        o.bone(
            "pelvis",
            Some("spine"),
            v(ZERO, -num(703), self.trunk_z_mm),
            V::ZERO,
            num(110),
        );
        for (sign, tag) in sides() {
            let x = sign * self.ankle_span_mm / TWO;
            let mut parent = "pelvis".to_string();
            for (key, y, z) in [
                ("thigh", num(875), ZERO),
                ("shin", num(484), num(6)),
                ("ankle", num(111), ZERO),
                ("foot", num(62), num(72)),
                ("toe", num(44), num(160)),
            ] {
                let id = format!("{key}_{tag}");
                let t = ((y - num(136)) / num(690)).clamp(ZERO, ONE);
                let center = self.ankle_z_mm
                    + t * (self.trunk_z_mm - self.ankle_z_mm)
                    + num(4) * t * (ONE - t) * self.knee_advance_mm;
                o.bone(
                    &id,
                    Some(&parent),
                    v(x, y - num(1625), z + center),
                    V::ZERO,
                    num(52),
                );
                parent = id;
            }
            let start = o.joints.len();
            parent = "chest".into();
            for (key, y) in [
                ("clavicle", num(64)),
                ("shoulder", ZERO),
                ("forearm", -num(278)),
                ("wrist", -num(467)),
            ] {
                let id = format!("{key}_{tag}");
                o.bone(
                    &id,
                    Some(&parent),
                    v(ZERO, y, ZERO),
                    if key == "forearm" {
                        v(-self.elbow_forward_deg, ZERO, -sign * self.elbow_deg)
                    } else {
                        V::ZERO
                    },
                    num(38),
                );
                parent = id;
            }
            let mut c = Surface::default();
            let mut rings: Vec<Ring> = vec![];
            let s = -sign;
            // The radius turns about the ulna below the elbow. Carry the digit
            // hinge axes and the nail beds in the same frame as the palm.
            let twist = Rotation::xyz(ZERO, -sign * self.pronation_deg.to_radians(), ZERO);
            let project = |d: Q, u: Q, z: Q| {
                let t = ((d - num(328)) / num(198)).clamp(ZERO, ONE);
                let q = Rotation(V::AXES).slerp(twist, t * t * (num(3) - TWO * t));
                q * v(
                    sign * (z + (d - num(540)).max(ZERO) * (num(115) / num(1000))),
                    -d + num(66),
                    -u,
                )
            };
            let mut key = 0;
            for (i, (d, w, h)) in [
                (-num(42), num(12), num(12)),
                (-num(29), num(32), num(28)),
                (-num(10), num(43), num(40)),
                (num(18), num(48), num(44)),
                (num(66), num(52), num(47)),
                (num(155), num(46), num(42)),
                (num(227), num(37), num(36)),
                (num(262), num(36), num(33)),
                (num(279), num(38), num(34)),
                (num(298), num(37), num(34)),
                (num(340), num(41), num(38)),
                (num(389), num(36), num(33)),
                (num(438), num(30), num(26)),
                (num(467), num(27), num(22)),
                (num(487), num(32), num(20)),
                (num(512), num(39), num(19)),
            ]
            .into_iter()
            .enumerate()
            {
                if matches!(i, 1 | 6 | 10 | 13 | 15) {
                    key = c.key()
                }
                let scale =
                    ONE + (self.arm_scale - ONE) * ((num(485) - d) / num(135)).clamp(ZERO, ONE);
                let (w, h) = (w * scale, h * scale);
                let r = c.ring(12, |a, _| {
                    let t = a + PI / num(3);
                    let ulna = gauss(d - num(451), num(29))
                        * gauss(t.sin() + (num(8) / num(10)), num(32) / num(100))
                        * (num(25) / num(10));
                    let tendon = gauss(d - num(510), num(41))
                        * (t.sin() * num(11)).cos()
                        * (num(85) / num(100));
                    let crease = gauss(d - num(275), num(12)) * t.sin().max(ZERO) * TWO;
                    project(
                        d + num(66),
                        s * (w + ulna - crease) * t.sin(),
                        (h + tendon) * t.cos(),
                    )
                });
                if i == 0 {
                    c.cap(r.clone(), true, ZERO)
                } else {
                    c.join(&rings[i - 1], &r, key, 10)
                }
                rings.push(r);
            }
            let arm_id = format!("arm_{}", side(sign));
            let first = o.pieces.len();
            body::hand(
                body::Palm {
                    hands: &self.hands,
                    flex: self.flexion_deg,
                    thumb_drop: self.thumb_drop_deg.to_radians(),
                    project: &|d, u, z| {
                        twist
                            * v(
                                sign * (z + (d - num(540)).max(ZERO) * (num(115) / num(1000))),
                                -d + num(66),
                                -u,
                            )
                    },
                    dorsal: twist * (V::X * sign),
                    axis: twist * V::Z,
                    curl_axis: twist * (-V::Z * sign),
                },
                o,
                &mut c,
                s,
                tag,
                &rings,
            );
            let region = o
                .regions
                .get_mut(&format!("hand_{}", tag.to_lowercase()))
                .unwrap();
            region.part_id = arm_id.clone();
            for &k in &region.charts {
                c.uv.push((k, (num(165) / num(100))))
            }
            o.piece(&arm_id, "limb", c, 2, Some("limbs"));
            let frame = self.arm_frame(sign);
            for (entry, _) in &mut o.pieces[first..] {
                entry.placement = frame
            }
            for j in &mut o.joints[start..] {
                j.position =
                    frame.transform_point3(j.position) - crate::fixed::V3::Y * eye_height();
                j.rotation = frame.transform_vector3(j.rotation)
            }
        }
        for (name, id) in [("torso", "head"), ("garment", "tee")] {
            o.regions.insert(
                name.into(),
                Region {
                    part_id: id.into(),
                    charts: vec![],
                },
            );
        }
        Ok(())
    }
    pub fn prepare(&self, parts: &mut [Part]) {
        for p in parts {
            if p.id == "head" {
                p.world = crate::fixed::Affine::from_translation(V::Y * eye_height())
            }
            if p.id.starts_with(&self.footwear) {
                let s = p.bounds.min.z.signum();
                let off = (num(5) / num(10000)) * self.ankle_span_mm - (num(74) / num(1000));
                p.world = crate::fixed::Affine::from_translation(v(
                    s * off,
                    ZERO,
                    self.heel_mm * (num(1) / num(1000)),
                )) * crate::fixed::Affine::from_axis_angle(
                    crate::fixed::V3::Y,
                    crate::fixed::RIGHT,
                ) * p.world;
            }
        }
    }
    pub fn flatten(&self, parts: &mut [Part]) -> Result<()> {
        for p in parts {
            if p.id == "head" {
                p.world = crate::fixed::Affine::IDENTITY;
            }
            if !body_part(&p.id) {
                continue;
            }
            let m = crate::fixed::Affine::from_translation(-V::Y * eye_height()) * p.world;
            for x in &mut p.mesh.positions {
                *x = m.transform_point3(*x)
            }
            for t in &mut p.mesh.triangles {
                for n in &mut t.normals {
                    *n = m.transform_vector3(*n).normalize()
                }
            }
            if p.parity < crate::fixed::ZERO {
                for t in &mut p.mesh.triangles {
                    t.indices.swap(1, 2);
                    t.normals.swap(1, 2)
                }
                for (_, uv) in &mut p.mesh.charts {
                    uv.swap(1, 2)
                }
                for uv in &mut p.mesh.panel_uv {
                    uv.swap(1, 2)
                }
                for st in &mut p.mesh.stitches {
                    st.swap(1, 2)
                }
            }
            p.parent = None;
            p.local = crate::fixed::Affine::IDENTITY;
            p.world = crate::fixed::Affine::IDENTITY;
            p.normal_matrix = crate::fixed::Matrix3::IDENTITY;
            p.parity = crate::fixed::ONE;
            p.bounds = Bounds::from_points(p.mesh.positions.iter().copied());
        }
        Ok(())
    }
}

impl Wearer {
    pub fn bind(&self, parts: &[Part], rig: &mut Rig) {
        // The portrait is authored in eye space. Place the idle rig relative to the foot plane.
        use crate::fixed::*;
        rig.origin_z = self.balance_mm / num(1000);
        let names: BTreeMap<_, _> = rig
            .joints
            .iter()
            .enumerate()
            .map(|(i, j)| (j.id.as_str(), i as u16))
            .collect();
        let rigid = |j| Weights {
            joints: [j, 0, 0, 0],
            weights: [ONE, ZERO, ZERO, ZERO],
        };
        let mix = |a, b, d: Q| {
            let t = d.clamp(ZERO, ONE);
            let w = t * t * (num(3) - TWO * t);
            Weights {
                joints: [a, b, 0, 0],
                weights: [ONE - w, w, ZERO, ZERO],
            }
        };
        for (part, weights) in parts.iter().zip(&mut rig.weights) {
            if !body_part(&part.id) && part.id != "head" {
                continue;
            }
            for (&pt, w) in part.mesh.positions.iter().zip(weights) {
                let (s, tag) = if pt.x > ZERO { (ONE, "L") } else { (-ONE, "R") };
                let j = |id: &str| names[format!("{id}_{tag}").as_str()];
                if matches!(part.id.as_str(), "tee" | "head") {
                    if pt.y < -(num(218) / num(1000)) {
                        *w = mix(
                            names["pelvis"],
                            names["chest"],
                            (pt.y + (num(58) / num(100))) / (num(23) / num(100)),
                        );
                    }
                    continue;
                }
                if part.id.starts_with(&self.footwear) {
                    *w = rigid(j("foot"));
                    continue;
                }
                if part.id.starts_with("leg_") || part.id == "trousers" {
                    let y = pt.y + eye_height();
                    *w = if y > (num(69) / num(100)) {
                        mix(
                            j("thigh"),
                            names["pelvis"],
                            (y - (num(69) / num(100))) / (num(16) / num(100)),
                        )
                    } else if y > (num(28) / num(100)) {
                        mix(
                            j("shin"),
                            j("thigh"),
                            (y - (num(42) / num(100))) / (num(13) / num(100)),
                        )
                    } else {
                        mix(
                            j("ankle"),
                            j("shin"),
                            (y - (num(13) / num(100))) / (num(11) / num(100)),
                        )
                    };
                    continue;
                }
                let local = self
                    .arm_frame(s)
                    .inverse()
                    .transform_point3(pt + V3::Y * eye_height());
                let d = -local.y;
                let wrist = j("wrist");
                let fore = j("forearm");
                *w = if d < (num(39) / num(100)) {
                    mix(
                        j("shoulder"),
                        fore,
                        (d - (num(235) / num(1000))) / (num(86) / num(1000)),
                    )
                } else if d < (num(48) / num(100)) {
                    mix(
                        fore,
                        wrist,
                        (d - (num(43) / num(100))) / (num(55) / num(1000)),
                    )
                } else {
                    let mut nearest = (Q::MAX, 0, ZERO);
                    for k in 0..20 {
                        if k % 4 == 3 {
                            continue;
                        }
                        let i = wrist as usize + 1 + k;
                        let a = rig.joints[i].position;
                        let delta = rig.joints[i + 1].position - a;
                        let t = (pt - a).dot(delta) / delta.length_squared();
                        let dist = (pt - a - delta * t.clamp(ZERO, ONE)).length_squared();
                        if dist < nearest.0 {
                            nearest = (dist, i as u16, t)
                        }
                    }
                    let (distance, i, t) = nearest;
                    let k = (i - wrist - 1) % 4;
                    if distance > (num(25) / num(1000)) * (num(25) / num(1000)) {
                        rigid(wrist)
                    } else if t < (num(32) / num(100)) {
                        mix(
                            if k == 0 { wrist } else { i - 1 },
                            i,
                            (t + (num(28) / num(100))) / (num(6) / num(10)),
                        )
                    } else if t > (num(72) / num(100)) && k < 2 {
                        mix(i, i + 1, (t - (num(72) / num(100))) / (num(6) / num(10)))
                    } else {
                        rigid(i)
                    }
                };
            }
        }
    }
}
