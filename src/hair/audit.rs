use super::*;
use crate::scene::Scene;
fn surface(p: &Part) -> Solid {
    Solid::surface(
        &p.positions().collect::<Vec<_>>(),
        p.mesh.triangles.iter().enumerate(),
        p.parity,
    )
}
pub fn geometry(s: &Scene) -> Result<Value> {
    let mut report = json!({});
    for p in &s.parts {
        let Some(data) = &p.mesh.hair else { continue };
        let patch = surface(p);
        let mut tests = json!({});
        for &i in &data.colliders {
            let body = &s.parts[i];
            let solid = surface(body);
            if let Some(at) = patch.penetration(&solid) {
                return Err(Error::new(
                    "hair_penetration",
                    format!(
                        "{} vs {} at {} mm",
                        p.id,
                        body.id,
                        at * crate::fixed::q(1000)
                    ),
                )
                .part(&p.id));
            }
            let gap = patch.separation(&solid, crate::fixed::ONE / crate::fixed::q(500));
            // Positive separation rules out crossings, but an entire
            // connected ribbon could still be buried in the support.
            let mut max_root = ZERO;
            for (k, card) in p
                .mesh
                .positions
                .chunks_exact((ACROSS + 1) * (data.steps + 1))
                .enumerate()
            {
                let (d, _) = solid.signed_distance(card[ACROSS / 2]);

                if d <= ZERO || gap <= ZERO {
                    return Err(Error::new(
                        "hair_penetration",
                        format!(
                            "{} vs {}: gap {} mm, root {k} at {d} m",
                            p.id,
                            body.id,
                            gap * num(1000)
                        ),
                    )
                    .part(&p.id));
                }
                max_root = max_root.max(d);
            }
            if i == data.colliders[0] && max_root > (num(4) / num(1000)) {
                return Err(bad(format!("floating roots: {} mm", num(1000) * max_root)).part(&p.id));
            }
            tests[&body.id] =
                json!({"clearance_mm_capped_at_2":gap*num(1000),"max_root_mm":max_root*num(1000)});
        }
        let mut summary = data.report.clone();
        summary["contacts"] = tests;
        if !data.probes.is_empty() {
            summary["coverage"] = coverage(data, &patch, |_, _| ONE).map_err(|e| e.part(&p.id))?
        }
        report[&p.id] = summary;
    }
    Ok(report)
}

fn coverage(data: &Data, patch: &Solid, alpha: impl Fn(usize, [Q; 3]) -> Q) -> Result<Value> {
    let mut hits = [0usize; 3];
    let mut total = [0usize; 3];
    let mut mean = [ZERO; 3];
    let mut opacities = vec![];
    for probe in &data.probes {
        let mut transmission = ONE;
        patch.layers(probe.origin, probe.dir, |i, w| {
            transmission *= ONE - alpha(i, w)
        });
        opacities.push(ONE - transmission);
        total[probe.zone] += 1;
        mean[probe.zone] += ONE - transmission;
        hits[probe.zone] += usize::from(transmission <= MID);
    }
    let mut result = json!({});
    for (i, name) in ["crown", "occiput", "temples_and_front"].iter().enumerate() {
        let fraction = num(hits[i]) / num(total[i]);
        let depth = mean[i] / num(total[i]);
        result[name] = json!({"probes":total[i],"covered":fraction,"opacity":depth});
        if !fraction.is_finite()
            || fraction
                < [
                    (num(96) / num(100)),
                    (num(96) / num(100)),
                    (num(90) / num(100)),
                ][i]
            || depth < (num(90) / num(100))
        {
            return Err(Error::new(
                "bald_groom",
                format!("{name}: {fraction} covered, opacity {depth}"),
            )
            .details(result));
        }
    }
    // A small but conspicuous bald patch can pass a global mean.
    let mut worst = ONE;
    for (q, &opacity) in data.probes.iter().zip(&opacities) {
        if opacity >= MID || q.zone == 2 {
            continue;
        }
        let mut n = 0;
        let mut sum = ZERO;
        for (p, &x) in data.probes.iter().zip(&opacities) {
            if p.dir.dot(q.dir) > (num(987) / num(1000)) {
                sum += x;
                n += 1;
            }
        }
        let local = sum / num(n);
        worst = worst.min(local);
        if local < (num(74) / num(100)) {
            return Err(Error::new(
                "bald_groom",
                format!(
                    "uncovered patch at direction {}, local opacity {local}",
                    q.dir
                ),
            ));
        }
    }
    result["min_neighborhood_at_uncovered_probe"] = json!(worst);
    Ok(result)
}
#[derive(Default)]
struct Mask {
    n: [u32; 4],
    sum: [Q; 4],
    transparent: u32,
    opaque: u32,
    transitions: u32,
}
impl Mask {
    fn record(&mut self, u: Q, v: Q, a: Q, left: Q) {
        let k = if u > (num(86) / num(100)) {
            1
        } else if !((num(9) / num(100))..=(num(91) / num(100))).contains(&v) {
            2
        } else if ((num(12) / num(100))..num(58) / num(100)).contains(&u) {
            0
        } else {
            3
        };
        self.n[k] += 1;
        self.sum[k] += a / num(255);
        self.transparent += u32::from(a < num(60));
        self.opaque += u32::from(a > num(245));
        self.transitions += u32::from((a - left).abs() > num(42));
    }
    fn audit(&self, k: usize) -> Result<[Q; 5]> {
        let [center, tip, edge, _] = std::array::from_fn(|i| self.sum[i] / num(self.n[i]));
        let n = num(self.n.iter().sum::<u32>());
        let holes = num(self.transparent) / n;
        let solid = num(self.opaque) / n;
        let changes = num(self.transitions) / n;
        if !(center > (num(12) / num(100))
            && center < (num(93) / num(100))
            && tip < (num(56) / num(100)) * center
            && edge < (num(61) / num(100)) * center
            && holes > (num(15) / num(100))
            && solid < (num(61) / num(100))
            && changes > (num(35) / num(1000)))
        {
            return Err(Error::new(
                "perfunctory_hair",
                format!(
                    "card {k}: core {center}, tip {tip}, edge {edge}, void {holes}, saturated {solid}, gradients {changes}"
                ),
            ));
        }
        Ok([center, tip, edge, holes, changes])
    }
}
pub fn texture(s: &Scene, atlas: usize, rgba: &[u8]) -> Result<Value> {
    let mut result = json!({});
    let size = s.uv.sets[atlas].size as usize;
    let a = crate::maps::Samples {
        data: rgba,
        wide: rgba.len() == size * size * 8,
    };
    let sample = |x: usize, y: usize| a.at((y * size + x) * 4 + 3);
    for (i, p) in s.parts.iter().enumerate().filter(|(_, p)| p.atlas == atlas) {
        let data = p.mesh.hair.as_ref().unwrap();
        let mut avg = [ZERO; 5];
        let faces = &s.uv.parts[i];
        for (k, card) in faces.chunks_exact(data.steps * ACROSS * 2).enumerate() {
            let lo = card[0].uv[0] * num(size);
            let hi = card.last().unwrap().uv[0] * num(size);
            let mut mask = Mask::default();
            for y in (lo.y + MID).floor().int() as usize..(hi.y + MID).floor().int() as usize {
                for x in (lo.x + MID).floor().int() as usize..(hi.x + MID).floor().int() as usize {
                    let q = (V2::new(num(x) + MID, num(y) + MID) - lo) / (hi - lo);
                    mask.record(q.x, q.y, sample(x, y), sample(x, y - 1));
                }
            }
            for (a, x) in avg
                .iter_mut()
                .zip(mask.audit(k).map_err(|e| e.part(&p.id))?)
            {
                *a += x / num(data.count);
            }
        }
        let [center, tip, edge, void, changes] = avg;
        result[&p.id] = json!({"cards":data.count,"mean_core_alpha":center,"mean_tip_alpha":tip,
            "mean_edge_alpha":edge,"void_fraction":void,"transverse_changes":changes});
        if !data.probes.is_empty() {
            result[&p.id]["coverage"] = coverage(data, &surface(p), |j, w| {
                let q = faces[j].uv.iter().zip(w).map(|(&q, t)| q * t).sum::<V2>() * num(size);
                sample(q.x.floor().int() as usize, q.y.floor().int() as usize) / num(255)
            })
            .map_err(|e| e.part(&p.id))?;
        }
    }
    Ok(result)
}

// Approximate transmittance of all intervening locks in a small cone
// around the growth surface normal. No dark scalp geometry or painted
// hairline. The tip and the two sides contribute almost no shadow.
pub(crate) fn shadow(s: &Scene, body: usize) -> Option<Vec<Q>> {
    let cards: Vec<_> = s
        .parts
        .iter()
        .filter_map(|p| {
            let h = p.mesh.hair.as_ref()?;
            h.colliders
                .contains(&body)
                .then(|| (surface(p), p, h.steps))
        })
        .collect();
    if cards.is_empty() {
        return None;
    }
    let p = &s.parts[body];
    let mut normals = vec![V::ZERO; p.mesh.positions.len()];
    for t in &p.mesh.triangles {
        for (&i, n) in t.indices.iter().zip(t.normals) {
            normals[i as usize] += p.normal_matrix * n
        }
    }
    let mut factor = vec![];
    for (v, n) in p.positions().zip(normals) {
        let n = n.normalize();
        let x = n.any_orthonormal_vector();
        let z = n.cross(x);
        let mut sum = ZERO;
        for delta in [V::ZERO, x, -x, z, -z] {
            let mut light = ONE;
            for (tree, m, steps) in &cards {
                let avg_alpha = m.mesh.hair.as_ref().unwrap().fullness * (num(51) / num(100));
                tree.layers(v, n + delta * (num(38) / num(100)), |k, w| {
                    let mut uv = V2::ZERO;
                    let mut thickness = ZERO;
                    for (i, bary) in m.mesh.triangles[k].indices.into_iter().zip(w) {
                        thickness += bary * m.mesh.hair.as_ref().unwrap().density[i as usize];
                        let j = i as usize % ((steps + 1) * (ACROSS + 1));
                        uv += bary
                            * V2::new(
                                num(j / (ACROSS + 1)) / num(*steps),
                                num(j % (ACROSS + 1)) / num(ACROSS),
                            );
                    }
                    let profile = (uv.x * num(9)).min(ONE)
                        * ((ONE - uv.x) * (num(24) / num(10))).min(ONE)
                        * (num(5) * uv.y.min(ONE - uv.y)).min(ONE);
                    light *= ONE - thickness * avg_alpha * profile;
                });
            }
            sum += light;
        }
        factor.push(sum * (num(2) / num(10)))
    }
    Some(factor)
}
