use super::*;
use crate::contact::Solid;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reference {
    features: BTreeMap<String, [Q; 2]>,
    front: Vec<[Q; 2]>,
    profile: Vec<[Q; 2]>,
    contour_limit_mm: Q,
}
fn bad(msg: impl Into<String>) -> Error {
    Error::new("perfunctory_face", msg)
}
// Orthographic section of the actual subdivided triangles, including sub-vertex extrema.
fn cut(p: &Part, axis: usize, value: Q) -> Vec<V> {
    let mut out = vec![];
    for t in &p.mesh.triangles {
        let q = t.indices.map(|i| p.mesh.positions[i as usize] * num(1000));
        for k in 0..3 {
            let a = q[k];
            let b = q[(k + 1) % 3];
            if (a[axis] <= value) != (b[axis] <= value) {
                out.push(a.lerp(b, (value - a[axis]) / (b[axis] - a[axis])));
            }
        }
    }
    out
}
fn max(it: impl Iterator<Item = Q>) -> Result<Q> {
    it.reduce(Q::max)
        .ok_or_else(|| bad("missing projected landmark"))
}
fn surface(p: &Part) -> Solid {
    Solid::garment(p, p.mesh.positions.to_vec())
}
fn fit(a: &Part, b: &Part, limit: Q) -> Result<Q> {
    let (sa, sb) = (surface(a), surface(b));
    let d = sa.separation(&sb, crate::fixed::ONE / crate::fixed::q(100)) * crate::fixed::q(1000);
    if d <= ZERO || d > limit || sa.penetration(&sb).is_some() {
        return Err(Error::new(
            "optical_fit",
            format!(
                "{} vs {}: clearance {d} mm expected (0,{limit}]",
                a.id, b.id
            ),
        ));
    }
    Ok(d)
}
fn eye_and_profile(recess: Q, shadow: Q, bottom: Q, upper: Q, lower: Q, pit: Q) -> Result<()> {
    for (key, value, min, max) in [
        ("cornea_setback_mm", recess, MID, Q::MAX),
        (
            "upper_iris_occlusion",
            shadow,
            (num(7) / num(100)),
            (num(35) / num(100)),
        ),
        ("lower_lid_mm", bottom, -num(6), ZERO),
        ("upper_e_mm", upper, -Q::MAX, MID),
        ("lower_e_mm", lower, -Q::MAX, MID),
        ("corner_dimple_mm", pit, -Q::MAX, (num(16) / num(10))),
    ] {
        if !(min..=max).contains(&value) {
            return Err(bad(format!("{key} measured {value}, outside {min}..{max}")));
        }
    }
    Ok(())
}
impl Portrait {
    pub fn audit(&self, s: &Scene) -> Result<Value> {
        let part = |name: &str| {
            s.parts
                .iter()
                .find(|p| p.id == name)
                .ok_or_else(|| bad(format!("missing {name}")))
        };
        let head = part("head")?;
        let d = self.eye_spacing_mm / TWO;
        let mid = cut(head, 0, ZERO);
        let peak = |y: Q, r: Q| {
            mid.iter()
                .copied()
                .filter(|p| (p.y - y).abs() < r)
                .max_by(|a, b| a.z.cmp(&b.z))
                .ok_or_else(|| bad("missing profile point"))
        };
        let tip = peak(-num(31), num(9))?;
        let chin = peak(-num(86), num(11))?;
        let line = |p: V| {
            ((p.z - chin.z) * (tip.y - chin.y) - (p.y - chin.y) * (tip.z - chin.z))
                / (tip - chin).length()
        };
        let upper = line(peak(-num(59), num(33) / num(10))?);
        let lower = line(peak(-num(66), num(3))?);
        let mut metrics = BTreeMap::new();
        let width = TWO * max(cut(head, 1, -num(16)).iter().map(|p| p.x))?;
        let mut result = json!({});
        let mut edges = vec![];
        let blink = s.morphs["head"].iter().find(|t| t.name == "blink").unwrap();
        use crate::fixed::{MID, ONE, V3, ZERO};
        let mut least = (ONE, ZERO, V3::ZERO);
        for t in [ONE / num(4), MID, num(3) / num(4), ONE] {
            for f in &head.mesh.triangles {
                let [a, b, c] = f.indices.map(|i| head.mesh.positions[i as usize]);
                let [x, y, z] = f
                    .indices
                    .map(|i| head.mesh.positions[i as usize] + t * blink.dp[i as usize]);
                let ratio = (y - x).cross(z - x).length() / (b - a).cross(c - a).length();
                if ratio < least.0 {
                    least = (ratio, t, a * num(1000));
                }
            }
        }
        result["blink_area"] = json!({"minimum_ratio":least.0,"weight":least.1,"at_mm":least.2});
        let centers = sides().map(|(side, _)| super::eye(side, d) * (num(1) / num(1000)));
        for t in [ZERO, MID, ONE] {
            let xyz = head
                .mesh
                .positions
                .iter()
                .zip(&blink.dp)
                .map(|(p, d)| (*p) + *d * t)
                .collect::<Vec<_>>();
            let lid = Solid::surface(&xyz, head.mesh.triangles.iter().enumerate(), head.parity);
            for ((_, tag), center) in sides().into_iter().zip(centers) {
                let (dist, normal) = lid.signed_distance(center);

                let gap = dist * num(1000) - (num(1578) / num(100));
                if gap <= ZERO {
                    return Err(bad(format!(
                        "socket {tag} blink {t} gap {gap} at {}",
                        (center - dist * normal) * num(1000)
                    )));
                }
                result["socket_gap_mm"][tag][t.to_string()] = json!(gap);
            }
        }
        for (side, tag) in sides() {
            let eye = part(&format!("cornea_{tag}"))?;
            let front = eye.positions().map(|p| p.z).max().unwrap() * num(1000);
            let section = cut(head, 0, d * side);
            let brow = max(section
                .iter()
                .filter(|v| (v.y - num(18)).abs() < num(6))
                .map(|p| p.z))?;
            let top = -max(section
                .iter()
                .filter(|v| v.z > front - (num(4) / num(10)) && v.y > ZERO)
                .map(|v| -v.y))?;
            let bottom = max(section
                .iter()
                .filter(|v| v.z > front - (num(4) / num(10)) && v.y < ZERO)
                .map(|v| v.y))?;
            let shadow = (num(6) - top) / num(6);
            let recess = brow - front;
            let corner = self.mouth_width_mm * (num(48) / num(100));
            let depth = |x: Q| {
                max(cut(head, 0, side * x)
                    .iter()
                    .filter(|p| (p.y + num(63)).abs() < TWO)
                    .map(|p| p.z))
            };
            let pit = MID * (depth(corner - num(4))? + depth(corner + num(4))?) - depth(corner)?;
            let brow = part(&format!("brow{}", if side > ZERO { "R" } else { "L" }))?;
            let brow_h = -max(cut(brow, 0, d * side).iter().map(|p| -p.y))?;
            edges.push((recess, brow_h, top));
            result[tag] = json!({"cornea_setback_mm":recess,"upper_iris_occlusion":shadow,"lid_top_mm":top,"lid_bottom_mm":bottom,"corner_dimple_mm":pit});
            if self.glasses == 1 {
                let arm = part(&format!("arm_{tag}"))?;
                let ear = part(&format!("ear_{tag}"))?;
                result[tag]["pad_gap_mm"] = json!(fit(part(&format!("pad_{tag}"))?, head, ONE)?);
                result[tag]["temple_gap_mm"] = json!(fit(arm, ear, num(12) / num(10))?);
                result[tag]["arm_skin_gap_mm"] = json!(fit(arm, head, num(10))?);
                for name in [format!("lens_{tag}"), "rims".into()] {
                    fit(part(&name)?, head, num(10))?;
                }
            }
            eye_and_profile(recess, shadow, bottom, upper, lower, pit)
                .map_err(|e| e.part(tag).details(result[tag].clone()))?;
        }
        let span = |name: &str| -> Result<Q> {
            let limits = |p: &Part| {
                p.positions()
                    .map(|v| v.x)
                    .fold((Q::MAX, -Q::MAX), |(lo, hi), x| (lo.min(x), hi.max(x)))
            };
            let (lm, lx) = limits(part(&format!("{name}_L"))?);
            let (rm, rx) = limits(part(&format!("{name}_R"))?);
            Ok((lm + lx - rm - rx) * num(500))
        };
        let ipd = span("iris")?;
        let height = head.positions().map(|p| p.y).max().unwrap() * num(1000)
            - mid
                .iter()
                .filter(|p| p.z > num(65) && p.y < -num(80) && p.y > -num(126))
                .map(|p| p.y)
                .reduce(Q::min)
                .ok_or_else(|| bad("chin"))?;
        let mark = |name: &str| head.mesh.positions[s.facial_points[name]] * num(1000);
        let lip_high = mark("labiale_sup");
        let lip_low = mark("labiale_inf");
        let seam = mark("stomion");
        let mouth = mark("cheilion_l").x - mark("cheilion_r").x;
        let wing = mark("ala_l").x - mark("ala_r").x;
        for (key, m) in [
            ("face_width", width),
            ("height", height),
            ("ipd", ipd),
            (
                "brow_lid",
                (edges[0].1 + edges[1].1 - edges[0].2 - edges[1].2) * MID,
            ),
            ("mouth", mouth),
            ("ala", wing),
            ("setback", (edges[0].0 + edges[1].0) * MID),
            ("upper_e", upper),
            ("lower_e", lower),
            ("upper_lip", lip_high.y - seam.y),
            ("lower_lip", seam.y - lip_low.y),
        ] {
            metrics.insert(key, m);
        }
        result["ratios"] = json!({"head":height/width,"ipd_face":ipd/width,"lips":metrics["upper_lip"]/metrics["lower_lip"]});
        // Lower envelope of the chin-to-throat segment on the actual
        // orthographic profile. Exclude the separate base below the neck.
        let mut border = vec![];
        for z in (50..=82).step_by(2) {
            let pts = cut(head, 2, num(z));
            let y = -max(pts.iter().filter(|p| p.y > -num(130)).map(|p| -p.y))?;
            border.push([num(z), y]);
        }
        let slope = border.iter().map(|[z, y]| (*z - num(66)) * *y).sum::<Q>()
            / border
                .iter()
                .map(|[z, _]| (*z - num(66)).powi(2))
                .sum::<Q>();
        let angle = (-slope).atan2(ONE).to_degrees();
        result["mandible"] = json!({"profile_zy_mm":border,"angle_deg":angle,"corner_rise_mm":mark("cheilion_l").y-seam.y});
        let mut misses = vec![];
        if least.0 < ONE / num(5) {
            misses.push("blink_area")
        }
        if (mark("cheilion_l").y - seam.y).abs() > (num(65) / num(100))
            || (mark("cheilion_r").y - seam.y).abs() > (num(65) / num(100))
        {
            misses.push("lip_corners")
        }
        if !((num(260) / num(10))..=num(30)).contains(&angle) {
            misses.push("mandibular_angle")
        }

        for (key, v) in metrics {
            let [goal, tol] = *self
                .reference
                .features
                .get(key)
                .ok_or_else(|| bad(format!("missing {key}")))?;
            result["features"][key] =
                json!({"measured_mm":v,"target_mm":goal,"error_mm":v-goal,"limit_mm":tol});
            if tol <= ZERO || (v - goal).abs() > tol {
                misses.push(key)
            }
        }
        for (key, points) in [
            ("front", &self.reference.front),
            ("profile", &self.reference.profile),
        ] {
            if points.len() < 4 {
                return Err(bad("need four or more contour points per view"));
            }
            let mut rows = vec![];
            for &[y, x] in points {
                let pts = cut(head, 1, y);
                let measured = max(pts.iter().map(|p| if key == "front" { p.x } else { p.z }))?;
                rows.push(
                    json!({"y_mm":y,"target_mm":x,"measured_mm":measured,"error_mm":measured-x}),
                );
                if (measured - x).abs() > self.reference.contour_limit_mm {
                    misses.push(key)
                }
            }
            result["contours"][key] = json!(rows);
        }
        if !misses.is_empty() {
            return Err(Error::new("reference_deviation", format!("{misses:?}")).details(result));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_exposed_iris_globe_overjet_and_commissure_pits() {
        let good = [
            num(4),
            (num(18) / num(100)),
            -num(4),
            -num(3),
            -ONE,
            (num(2) / num(10)),
        ];
        for (i, violation) in [
            -(num(3) / num(10)),
            ZERO,
            -(num(67) / num(10)),
            (num(14) / num(10)),
            (num(19) / num(10)),
            (num(26) / num(10)),
        ]
        .into_iter()
        .enumerate()
        {
            let mut bad = good;
            bad[i] = violation;
            let [r, s, b, u, l, p] = bad;
            assert_eq!(
                eye_and_profile(r, s, b, u, l, p).unwrap_err().code,
                "perfunctory_face"
            );
        }
    }
}
