//! Open, two-sided ribbons on a closed support. Coordinates of the design
//! are in mm. Keep root-to-tip U independent of physical arc length and
//! of the width of a card; that makes the atlas a set of fibre charts.
mod audit;
pub(crate) use audit::shadow;
pub mod cast;
use crate::fixed::{V3 as V, q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    mesh::Mesh,
    scene::{Bounds, Part},
};
pub use audit::{geometry, texture};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn bad(m: impl Into<String>) -> Error {
    Error::new("invalid_groom", m)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groom {
    pub part_id: String,
    pub material: String,
    colliders: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    seed: u32,
    fibers: u32,
    fullness: Q,
    steps: usize,
    growth: Growth,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Growth {
    Scalp(Box<Scalp>),
    Strip {
        guides: Vec<Guide>,
        count: usize,
        spread_mm: Q,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scalp {
    center_mm: V,
    radii_mm: V,
    hairline_deg: Vec<[Q; 2]>,
    whorl: V,
    whorl_locks: usize,
    #[serde(default)]
    fringe_clump: Q,
    #[serde(default)]
    fringe_breaks: Vec<[Q; 2]>,
    fade_mm: V,
    parting: Option<Parting>,
    swirl: Q,
    part: Q,
    layers: Vec<Layer>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parting {
    count: usize,
    sweep: Q,
    lift_mm: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    count: usize,
    width_mm: Q,
    length_mm: V,
    lift_mm: V,
    wave_mm: Q,
    comb: Q,
    overhang_mm: V,
    drop_mm: V,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guide {
    root: V,
    bend: V,
    tip: V,
    width_mm: Q,
}
#[derive(Debug, Clone)]
pub struct Data {
    pub count: usize,
    pub fibers: u32,
    pub fullness: Q,
    pub density: Vec<Q>,
    pub steps: usize,
    pub seed: u32,
    pub boundary: usize,
    colliders: Vec<usize>,
    probes: Vec<Probe>,
    pub report: Value,
}
#[derive(Debug, Clone)]
struct Probe {
    origin: V,
    dir: V,
    zone: usize,
}
struct Noise(u32);
impl Noise {
    fn next(&mut self) -> Q {
        self.0 = self.0.wrapping_add(0x9e3779b9);
        let mut x = self.0;
        x = (x ^ x >> 16).wrapping_mul(0x21f0aaad);
        x = (x ^ x >> 15).wrapping_mul(0x735a2d97);
        num((x ^ x >> 15) >> 8) / num(16777216)
    }
    fn signed(&mut self) -> Q {
        self.next() * TWO - ONE
    }
}
fn tanh(x: Q) -> Q {
    let e = (-TWO * x.abs()).exp();
    x.signum() * ((ONE - e) / (ONE + e))
}
fn unit(v: V) -> Result<V> {
    v.try_normalize().ok_or_else(|| bad("singular guide frame"))
}
fn sphere(a: Q, t: Q) -> V {
    let (s, c) = t.sin_cos();
    V::new(a.sin() * s, c, a.cos() * s)
}
fn blend(x: V, w: Q) -> Q {
    x.y + (if w < ZERO { x.z } else { x.x } - x.y) * w.abs().powi(3)
}
fn polar_limit(curve: &[[Q; 2]], a: Q) -> Q {
    let u = a.to_degrees().abs().min(num(180));
    let i = curve.partition_point(|p| p[0] < u).max(1);
    let [x, y] = curve[i - 1];
    let [z, w] = curve[i];
    (y + (w - y) * (u - x) / (z - x)).to_radians()
}
pub(crate) const ACROSS: usize = 4;
struct Builder {
    mesh: Mesh,
    support: Vec<Solid>,
    steps: usize,
    count: usize,
    noise: Noise,
}
impl Builder {
    fn attach(&self, p: V) -> (V, V) {
        let (d, n) = self.support[0].signed_distance(p / crate::fixed::q(1000));
        ((p - n * d * crate::fixed::q(1000)), n)
    }
    fn ribbon(
        &mut self,
        width: Q,
        arch: Q,
        twist: Q,
        clearance: Q,
        curve: &[(V, V)],
    ) -> Result<()> {
        let first = self.mesh.positions.len() as u32;
        let start = self.mesh.triangles.len();
        let mut prev = V::ZERO;
        for (i, &(p, n)) in curve.iter().enumerate() {
            let t = num(i) / num(self.steps);
            let tangent = unit(curve[(i + 1).min(self.steps)].0 - curve[i.saturating_sub(1)].0)?;
            let mut cross = unit(n.cross(tangent))?;
            if cross.dot(prev) < ZERO {
                cross = -cross
            }
            prev = cross;
            let across = cross.rotate(tangent, t * twist);
            let h = tangent.cross(across);
            let half = width
                * MID
                * ((num(93) / num(100)) + (num(12) / num(100)) * (PI * t).sin()
                    - (num(24) / num(100)) * t * t);
            for j in 0..=ACROSS {
                let u = num(j) / num(ACROSS) * TWO - ONE;
                let mut q = (p + half * (u * across - arch * u * u * h)) * (num(1) / num(1000));
                for body in self.support.iter().chain(self.support.iter().take(1)) {
                    q = body.seat(q, clearance / crate::fixed::q(1000));
                }
                self.mesh.positions.push(q);
            }
        }
        let mut smooth = vec![crate::fixed::V3::ZERO; self.mesh.positions.len() - first as usize];
        for i in 0..self.steps {
            for j in 0..ACROSS {
                let quad = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
                for tri in [[0, 1, 2], [2, 3, 0]] {
                    let ids = tri.map(|k| first + (quad[k].0 * (ACROSS + 1) + quad[k].1) as u32);
                    let uv = tri.map(|k| {
                        V2::new(
                            (num(156) / num(100)) * num(quad[k].0) / num(self.steps),
                            num(quad[k].1) / num(ACROSS),
                        )
                    });
                    let [a, b, c] = ids.map(|k| self.mesh.positions[k as usize]);
                    let n = (b - a).cross(c - a).try_normalize().ok_or_else(|| {
                        bad(format!("collapsed card {} row {i} strip {j}", self.count))
                    })?;
                    for k in ids {
                        smooth[(k - first) as usize] += n
                    }
                    self.mesh
                        .mapped(ids, [n; 3], self.count as u32, uv.map(Into::into));
                }
            }
        }
        for f in &mut self.mesh.triangles[start..] {
            let n = f.normals[0];
            f.normals = f.indices.map(|k| {
                let q = smooth[(k - first) as usize].normalize();
                (q + n
                    * (crate::fixed::q(12) / crate::fixed::q(100) - n.dot(q))
                        .max(crate::fixed::ZERO))
                .normalize()
            });
        }
        self.count += 1;
        Ok(())
    }
    fn strip(&mut self, guides: &[Guide], count: usize, spread: Q) -> Result<()> {
        if guides.len() < 2
            || !(2..=4096).contains(&count)
            || spread < ZERO
            || guides.iter().any(|g| g.width_mm <= ZERO || g.root == g.tip)
        {
            return Err(bad(
                "strip requires positive widths, count 2..4096 and two or more guides",
            ));
        }
        for k in 0..count {
            let u = (num(k) + MID + (num(32) / num(100)) * self.noise.signed()) / num(count)
                * num(guides.len() - 1);
            let a = &guides[u.floor().int() as usize];
            let b = &guides[u.floor().int() as usize + 1];
            let f = u.fract();
            let offset = V::new(
                self.noise.signed(),
                self.noise.signed(),
                self.noise.signed(),
            ) * spread;
            let (root, n) = self.attach(a.root.lerp(b.root, f) + offset);
            let root = root + (num(33) / num(100)) * n;
            let tip = a.tip.lerp(b.tip, f)
                + V::new(
                    self.noise.signed(),
                    self.noise.signed(),
                    self.noise.signed(),
                ) * spread;
            let bend = a.bend.lerp(b.bend, f) + n * self.noise.next() * spread;
            let width = (a.width_mm + (b.width_mm - a.width_mm) * f)
                * (ONE + self.noise.signed() * (num(13) / num(100)));
            let mut curve = vec![];
            // A lash may leave almost normal to the eyelid. Transport
            // the width axis along the root line in that case.
            let baseline = unit(b.root - a.root)?;
            let normal = unit((tip - root).cross(baseline))?;
            for j in 0..=self.steps {
                let t = num(j) / num(self.steps);
                let pt = root.lerp(bend, t).lerp(bend.lerp(tip, t), t);
                curve.push((
                    pt,
                    if (tip - root).normalize().dot(n).abs() > (num(72) / num(100)) {
                        normal
                    } else {
                        n
                    },
                ));
            }
            let twist = (num(18) / num(100)) * self.noise.signed();
            self.ribbon(width, num(9) / num(100), twist, num(47) / num(100), &curve)?;
        }
        Ok(())
    }
}

impl Groom {
    pub fn build(&self, parts: &[Part], material: usize, atlas: usize) -> Result<Part> {
        if !((num(3) / num(10))..=(num(11) / num(10))).contains(&self.fullness)
            || !(40..=120).contains(&self.fibers)
            || !(4..=64).contains(&self.steps)
            || self.colliders.is_empty()
        {
            return Err(bad(
                "need fullness 0.3..1.1, 40..120 fibers, 4..64 steps and a support",
            ));
        }
        let mut ids = self
            .colliders
            .iter()
            .map(|id| {
                parts
                    .iter()
                    .position(|p| p.id == *id && p.mesh.hair.is_none())
                    .ok_or_else(|| bad(format!("missing closed collider {id}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut b = Builder {
            mesh: Mesh::default(),
            steps: self.steps,
            count: 0,
            noise: Noise(self.seed),
            support: ids.iter().map(|&i| Solid::collider(&parts[i])).collect(),
        };
        let mut probes = vec![];
        let mut layers = vec![];
        match &self.growth {
            Growth::Strip {
                guides,
                count,
                spread_mm,
            } => {
                b.strip(guides, *count, *spread_mm)?;
                layers.push(*count);
            }
            Growth::Scalp(scalp) => {
                let Scalp {
                    center_mm,
                    radii_mm,
                    hairline_deg,
                    whorl,
                    whorl_locks,
                    fringe_clump,
                    fringe_breaks,
                    fade_mm,
                    parting,
                    swirl,
                    part,
                    layers: design,
                } = scalp.as_ref();
                let (c, r) = (*center_mm, *radii_mm);
                let pole = unit(*whorl)?;
                let line = hairline_deg;
                if fringe_breaks
                    .iter()
                    .any(|[a, w]| a.abs() > num(70) || !(MID..=num(14)).contains(w))
                    || !(ZERO..=ONE).contains(fringe_clump)
                    || fade_mm.min_element() <= ZERO
                    || part.abs() >= (num(85) / num(100))
                    || *whorl_locks > 512
                    || r.min_element() <= ZERO
                    || line.len() < 2
                    || line[0][0] != ZERO
                    || line.last().unwrap()[0] != num(180)
                    || line.windows(2).any(|p| p[0][0] >= p[1][0])
                    || line
                        .iter()
                        .any(|p| !((num(150) / num(10))..num(165)).contains(&p[1]))
                    || design.is_empty()
                    || design.iter().any(|l| {
                        !(1..=4096).contains(&l.count)
                            || l.width_mm <= ZERO
                            || l.length_mm.min_element() <= ZERO
                            || l.lift_mm.min_element() < ZERO
                            || l.wave_mm < ZERO
                            || l.drop_mm.min_element() < ZERO
                            || l.overhang_mm.min_element() < ZERO
                    })
                {
                    return Err(bad(
                        "invalid layer dimensions or hairline, expected increasing angles 0..180 and polar limits 15..165",
                    ));
                }
                // Stratify by azimuth and equal solid angle. Carry the
                // whorl on the unit sphere before scaling to the skull.
                for layer in design {
                    layers.push(layer.count);
                    let phase = b.noise.next();
                    for k in 0..layer.count {
                        let a = ((phase
                            + num(k) * (num(618034) / num(1000000))
                            + b.noise.signed() * (num(7) / num(1000)))
                        .fract()
                            - MID)
                            * TAU;
                        let edge = polar_limit(line, a);
                        let u = (num(k) + MID + (num(44) / num(100)) * b.noise.signed())
                            / num(layer.count);
                        let theta = (ONE - u * (ONE - (edge - (num(95) / num(1000))).cos())).acos();
                        let n = sphere(a, theta);
                        let f = a.cos();
                        let az = V::new(a.cos(), ZERO, -a.sin());
                        let down = sphere(a, theta + PI * MID);
                        let side = tanh(n.x - *part);
                        let parting = tanh(side * num(5)) * f.max(ZERO);
                        let spin =
                            pole.cross(n) * (*swirl * (-theta * theta * (num(19) / num(10))).exp());
                        let d = unit(
                            n * pole.dot(n) - pole
                                + spin
                                + az * (layer.comb * parting
                                    + (num(14) / num(100)) * b.noise.signed())
                                + down * (num(14) / num(100)),
                        )?;
                        let tangent = unit(d - n * d.dot(n))?;
                        let binormal = unit(n.cross(tangent))?;
                        let taper = ONE
                            - (num(78) / num(100))
                                * ((theta - (num(83) / num(100))) / (num(95) / num(100)))
                                    .clamp(ZERO, ONE);
                        // Neighbouring stations share a break in the fringe, but
                        // endpoints within a lock do not terminate on a line.
                        let tuft = (num(19) / num(100)) * (a * num(16) + (num(6) / num(10))).sin()
                            + (num(15) / num(100)) * (a * num(31) - (num(4) / num(10))).cos();
                        let room = (edge - theta) * r.y
                            + blend(layer.overhang_mm, f)
                                * (ONE + tuft + (num(36) / num(100)) * b.noise.signed());
                        let length = (blend(layer.length_mm, f)
                            * (ONE + (num(25) / num(100)) * b.noise.signed()))
                        .min(room);
                        let arc = length / (r * tangent).length();
                        let relative = (length / blend(layer.length_mm, f)).min(ONE);
                        let loft = blend(layer.lift_mm, f)
                            * taper
                            * ((num(82) / num(100)) + (num(34) / num(100)) * b.noise.next())
                            * relative.sqrt();
                        let width = layer.width_mm
                            * ((num(76) / num(100)) + (num(46) / num(100)) * b.noise.next())
                            * ((num(62) / num(100)) + (num(38) / num(100)) * taper);
                        let wave = layer.wave_mm * b.noise.signed() * taper * relative;
                        let drift = b.noise.signed() * (num(21) / num(100));
                        let twist = b.noise.signed() * (num(57) / num(100));
                        let bend = b.noise.next() * TAU;
                        let mut line3 = Vec::new();
                        for j in 0..=self.steps {
                            let t = num(j) / num(self.steps);
                            let (s, co) = (arc * t).sin_cos();
                            let lateral =
                                drift * t * t * length + wave * t * (bend + t * num(5)).sin();
                            let mut dir = unit(n * co + tangent * s + binormal * (lateral / r.x))?;
                            if *fringe_clump > ZERO {
                                // Deflect tips towards non-uniform azimuthal attractors.
                                let az = dir.x.atan2(dir.z);
                                let phase = az * num(29)
                                    + (num(84) / num(100))
                                        * (az * (num(92) / num(10)) + (num(54) / num(100))).sin();
                                let fringe = ((-dir.y + (num(76) / num(100)))
                                    * (num(21) / num(10)))
                                .clamp(ZERO, ONE)
                                    * dir.z.max(ZERO).powi(3);
                                dir = dir.rotate(
                                    V::Y,
                                    -(num(53) / num(1000))
                                        * *fringe_clump
                                        * fringe
                                        * t
                                        * t
                                        * phase.sin(),
                                );
                            }
                            // A part opens near the tips. Vary the centre with
                            // arc length so adjacent locks share a curved boundary.
                            for &[angle, width] in fringe_breaks {
                                let az = dir.x.atan2(dir.z);
                                let q = (az - angle.to_radians()
                                    + (num(73) / num(1000))
                                        * (ONE - t)
                                        * (angle * (num(16) / num(10))).sin())
                                    / width.to_radians();
                                let amount = ((-dir.y + (num(75) / num(100)))
                                    * (num(265) / num(100)))
                                .clamp(ZERO, ONE)
                                    * t
                                    * t;
                                dir = dir.rotate(
                                    V::Y,
                                    (num(212) / num(100))
                                        * amount
                                        * width.to_radians()
                                        * q
                                        * (-(num(71) / num(100)) * q * q).exp(),
                                );
                            }
                            let (base, normal) = b.attach(c + r * dir);
                            let normal = unit(
                                (dir / r).normalize() * (num(85) / num(100))
                                    + normal * (num(15) / num(100)),
                            )?;
                            let puff = (t
                                * ((num(251) / num(100)) + (num(34) / num(100)) * f.max(ZERO)))
                            .sin()
                                * loft
                                + (num(148) / num(100));
                            let fall = blend(layer.drop_mm, f) * t * t * t;
                            line3.push((base + normal * puff - V::Y * fall, normal))
                        }
                        b.ribbon(
                            width,
                            num(115) / num(1000),
                            twist,
                            num(148) / num(100),
                            &line3,
                        )?;
                    }
                }
                // The pole of a radial flow is singular. Short oblique
                // locks cross it from an annulus and turn into the flow.
                let x = pole.any_orthonormal_vector();
                let z = pole.cross(x);
                if *whorl_locks > 0 {
                    layers.push(*whorl_locks)
                }
                for k in 0..*whorl_locks {
                    let a = num(k) * (num(23999631) / num(10000000));
                    let radius = (num(12) / num(100)) + (num(23) / num(100)) * b.noise.next();
                    let offset = (num(12) / num(100)) * b.noise.signed();
                    let lift = (num(35) / num(10)) + (num(105) / num(10)) * b.noise.next();
                    let width = design[0].width_mm
                        * ((num(54) / num(100)) + (num(38) / num(100)) * b.noise.next());
                    let mut tuft = vec![];
                    for j in 0..=self.steps {
                        let t = num(j) / num(self.steps);
                        let (sa, ca) = (a + *swirl * t).sin_cos();
                        let dir = unit(
                            pole + (t * (num(74) / num(100)) - radius) * (x * ca + z * sa)
                                + offset * (z * ca - x * sa),
                        )?;
                        let (base, _) = b.attach(c + r * dir);
                        let n = unit(dir / r)?;
                        tuft.push((
                            base + n
                                * ((num(15) / num(10)) + lift * (t * (num(264) / num(100))).sin()),
                            n,
                        ))
                    }
                    b.ribbon(
                        width,
                        num(12) / num(100),
                        offset,
                        num(145) / num(100),
                        &tuft,
                    )?;
                }
                if let Some(field) = parting {
                    if !(1..=1024).contains(&field.count)
                        || !(ZERO..=ONE).contains(&field.sweep)
                        || field.lift_mm <= ZERO
                    {
                        return Err(bad(
                            "expected 1..1024 part locks, normalized sweep and positive loft",
                        ));
                    }
                    if field.sweep > ZERO {
                        layers.push(field.count);
                        // A curving part from crown to forehead feeds two
                        // opposing fans. Their arc lengths follow their
                        // respective shares of the scalp.
                        for k in 0..field.count {
                            let u = (num(k) + MID) / num(field.count);
                            let a = -(num(22) / num(100))
                                + u * (num(119) / num(100))
                                + (num(55) / num(1000)) * b.noise.signed();
                            let side = if b.noise.next() < MID + (num(72) / num(100)) * *part {
                                -ONE
                            } else {
                                ONE
                            };
                            let sx = *part * ((num(45) / num(100)) + (num(55) / num(100)) * u)
                                + (num(33) / num(1000)) * b.noise.signed();
                            let base = unit(V::new(sx, a.cos(), a.sin()))?;
                            let axis = unit(V::X - base * base.x)?;
                            let lateral = axis.cross(base);
                            let rise = field.lift_mm
                                * ((num(72) / num(100)) + (num(48) / num(100)) * b.noise.next());
                            let arc = ((num(93) / num(100)) - side * *part)
                                * ((num(81) / num(100)) + (num(29) / num(100)) * b.noise.next())
                                * field.sweep;
                            let bend =
                                (num(235) / num(1000)) + (num(15) / num(100)) * b.noise.signed();
                            let flex = b.noise.signed() * (num(22) / num(100));
                            let mut lock = vec![];
                            for j in 0..=self.steps {
                                let t = num(j) / num(self.steps);
                                let (st, ct) = (arc * t).sin_cos();
                                let thread = unit(
                                    base * ct
                                        + axis * side * st
                                        + lateral * (bend * t + flex * (t * PI).sin()),
                                )?;
                                let (p, _) = b.attach(c + r * thread);
                                let n = unit(thread / r)?;
                                let lift = rise * (t * (num(263) / num(100))).sin()
                                    + (num(148) / num(100));
                                lock.push((p + n * lift - V::Y * t * t * (num(6) + num(7) * u), n));
                            }
                            let width = design[0].width_mm
                                * ((num(43) / num(100)) + (num(41) / num(100)) * b.noise.next());
                            b.ribbon(
                                width,
                                num(11) / num(100),
                                side * (num(39) / num(100)),
                                num(148) / num(100),
                                &lock,
                            )?;
                        }
                    }
                }
                for i in 0..1440 {
                    let a = (((num(i) + MID) * (num(618034) / num(1000000))).fract() - MID) * TAU;
                    let h = polar_limit(line, a);
                    let theta = (ONE
                        - (num(i) + MID) / num(1440) * (ONE - ((num(87) / num(100)) * h).cos()))
                    .acos();
                    let dir = unit(r * sphere(a, theta))?;
                    let zone = if theta < (num(63) / num(100)) {
                        0
                    } else if a.abs() > (num(21) / num(10)) {
                        1
                    } else {
                        2
                    };
                    probes.push(Probe {
                        origin: c * (num(1) / num(1000)),
                        dir,
                        zone,
                    })
                }
            }
        }
        // Part the groom around removable rigid fittings. Each candidate is
        // a complete fibre bundle; cutting individual triangles would break
        // the atlas stride, create rootless fragments and invalidate tangents.
        if !self.exclude.is_empty() {
            let mut obstacles = vec![];
            for id in &self.exclude {
                let i = parts
                    .iter()
                    .position(|p| p.id == *id && p.mesh.hair.is_none())
                    .ok_or_else(|| bad(format!("missing groom exclusion {id}")))?;
                ids.push(i);
                obstacles.push(Solid::collider(&parts[i]));
            }
            let vertices = b.mesh.positions.to_vec();
            let per = (self.steps + 1) * (ACROSS + 1);
            let faces = 2 * ACROSS * self.steps;
            let mut filtered = Mesh::default();
            let mut i = 0;
            for count in &mut layers {
                let mut kept = 0;
                for _ in 0..*count {
                    let card = i;
                    i += 1;
                    let tris = &b.mesh.triangles[card * faces..(card + 1) * faces];
                    let surface = Solid::surface(&vertices, tris.iter().enumerate(), ONE);
                    if obstacles.iter().any(|o| {
                        surface.penetration(o).is_some()
                            || surface.separation(o, crate::fixed::q(3) / crate::fixed::q(10000))
                                < crate::fixed::q(2) / crate::fixed::q(10000)
                            || o.signed_distance(vertices[card * per + ACROSS / 2]).0
                                <= crate::fixed::ZERO
                    }) {
                        continue;
                    }
                    let first = filtered.positions.len();
                    filtered
                        .positions
                        .extend_from_slice(&b.mesh.positions[card * per..(card + 1) * per]);
                    for (j, t) in tris.iter().enumerate() {
                        filtered.mapped(
                            t.indices
                                .map(|k| (first + (k as usize - card * per)) as u32),
                            t.normals,
                            (first / per) as u32,
                            b.mesh.charts[card * faces + j].1,
                        )
                    }
                    kept += 1;
                }
                if kept == 0 {
                    return Err(bad("exclusions removed a complete groom layer"));
                }
                *count = kept;
            }
            debug_assert_eq!(i, b.count);
            b.count = filtered.positions.len() / per;
            b.mesh = filtered;
        }
        let mut aspect = crate::fixed::ZERO;
        let mut worst_face = 0;
        let mesh = &mut b.mesh;
        for (i, f) in mesh.triangles.iter().enumerate() {
            let p = f.indices.map(|j| mesh.positions[j as usize]);
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let q = crate::fixed::aspect_ratio(p);
            if !(q.is_finite()
                && f.normals
                    .iter()
                    .all(|x| x.is_normalized() && n.dot(*x) > crate::fixed::ZERO))
            {
                return Err(bad(format!("invalid face {i}")));
            }
            if q > aspect {
                aspect = q;
                worst_face = i
            }
        }
        let bounds = Bounds::from_points(mesh.positions.iter().copied());
        let boundary = 2 * (ACROSS + self.steps) * b.count;
        let report = json!({"cards":b.count,"fibers_per_card":self.fibers,"fibers":b.count*self.fibers as usize,
            "layers":layers,"boundary_edges":boundary,"colliders":self.colliders,"probes":probes.len()});
        // Taper individual shaft diameters over the distance to the
        // trimmed perimeter. Even at the edge the fibres remain discrete.
        let density = match &self.growth {
            Growth::Scalp(scalp) => {
                let Scalp {
                    center_mm,
                    radii_mm,
                    hairline_deg,
                    fade_mm,
                    ..
                } = scalp.as_ref();
                mesh.positions
                    .iter()
                    .map(|&p| {
                        let d = ((p * num(1000) - *center_mm) / *radii_mm).normalize();
                        let a = d.x.atan2(d.z);
                        let dist = (polar_limit(hairline_deg, a) - d.y.acos()) * radii_mm.y;
                        let t = ((dist + num(8)) / blend(*fade_mm, a.cos())).clamp(ZERO, ONE);
                        (num(32) / num(100)) + (num(68) / num(100)) * t * t * (num(3) - TWO * t)
                    })
                    .collect()
            }
            Growth::Strip { .. } => vec![ONE; mesh.positions.len()],
        };
        mesh.hair = Some(Data {
            density,
            count: b.count,
            fibers: self.fibers,
            fullness: self.fullness,
            seed: self.seed,
            steps: self.steps,
            boundary,
            colliders: ids,
            probes,
            report,
        });
        Ok(Part {
            owner: parts.len(),
            id: self.part_id.clone(),
            material,
            atlas,
            parent: None,
            local: crate::fixed::Affine::IDENTITY,
            world: crate::fixed::Affine::IDENTITY,
            normal_matrix: crate::fixed::Matrix3::IDENTITY,
            mesh: b.mesh,
            bounds,
            volume: crate::fixed::ZERO,
            aspect,
            worst_face,
            decal: None,
            graduations: None,
            rotary: false,
            high: None,
            anchors: BTreeMap::new(),
            attach: None,
            parity: crate::fixed::ONE,
            machining: Default::default(),
            braid: None,
            cloth: None,
        })
    }
}
#[cfg(test)]
mod tests;
