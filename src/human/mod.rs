//! Authored in millimetres. Only small semantic inputs cross the CLI boundary.
//! Each drawing operation emits an indexed Catmull-Clark control cage.
mod apparel;
mod body;
mod face;
mod hair;
pub mod outfit;
pub mod portrait;
use crate::fixed::{RIGHT as HALF, V3 as V, q as num, *};
use crate::{
    assembly::{Entry, PartSpec},
    error::{Error, Result},
    quality_gate::Region,
    skinning::Joint,
    subdiv::Cage,
};
fn v(x: Q, y: Q, z: Q) -> V {
    V::new(x, y, z)
}
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    #[serde(default)]
    warps: Vec<crate::morph::Warp>,
    stature_mm: Q,
    shoulder_width_mm: Q,
    chest_scale: Q,
    head: Head,
    hands: Hands,
    hair: Hair,
    uniform: Uniform,
    idle: Idle,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    width_mm: Q,
    occiput_depth_mm: Q,
    chin_mm: Q,
    eye_spacing_mm: Q,
    orbit_depth_mm: Q,
    nose_projection_mm: Q,
    mouth_width_mm: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hands {
    opposition_deg: Q,
    spread: Q,
    length_scale: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hair {
    counts: [usize; 3],
    fringe_mm: Q,
    sweep: Q,
    seed: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Uniform {
    ease_mm: Q,
    strap_width_mm: Q,
    strap_offset_mm: Q,
    pocket_x_mm: Q,
    fold_depth_mm: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Idle {
    chest_deg: Q,
    head_turn_deg: Q,
    flexion_deg: [Q; 3],
}
#[derive(Default)]
pub struct Landmarks {
    pub vertices: BTreeMap<String, usize>,
    pub tissue: BTreeSet<String>,
    pub locks: BTreeSet<String>,
    pub mounts: BTreeMap<String, String>,
    pub scale: Q,
}
#[derive(Default)]
pub struct Output {
    pub pieces: Vec<(Entry, PartSpec)>,
    pub landmarks: Landmarks,
    pub regions: BTreeMap<String, Region>,
    pub joints: Vec<Joint>,
}
pub(super) fn sides() -> [(Q, &'static str); 2] {
    [(-ONE, "R"), (ONE, "L")]
}
type Ring = Vec<usize>;
#[derive(Default)]
struct Surface {
    p: Vec<V>,
    f: Vec<(u32, Ring)>,
    sharp: Vec<(usize, usize, Q)>,
    uv: Vec<(u32, Q)>,
    labels: BTreeMap<String, usize>,
    last: u32,
}
fn gauss(x: Q, r: Q) -> Q {
    (-(x / r).powi(2)).exp()
}
fn power(a: Q, e: Q) -> Q {
    a.signum() * positive_power(a.abs(), e)
}
fn oval(center: V, x: V, z: V, t: Q, e: Q) -> V {
    center + x * power(t.sin(), e) + z * power(t.cos(), e)
}
impl Surface {
    fn key(&mut self) -> u32 {
        self.last += 2;
        self.last
    }
    fn vertex(&mut self, p: V) -> usize {
        self.p.push(p);
        self.p.len() - 1
    }
    fn mark(&mut self, name: impl Into<String>, i: usize) {
        self.labels.insert(name.into(), i);
    }
    fn ring(&mut self, n: usize, f: impl Fn(Q, usize) -> V) -> Ring {
        (0..n)
            .map(|i| self.vertex(f(num(i) * TAU / num(n), i)))
            .collect()
    }
    fn joint(
        &mut self,
        a: &[usize],
        b: &[usize],
        key: u32,
        cut: usize,
        omit: impl Fn(usize) -> bool,
    ) {
        debug_assert_eq!(a.len(), b.len());
        let n = a.len();
        for i in 0..n {
            if !omit(i) {
                let j = (i + 1) % n;
                self.f.push((
                    key + u32::from((i + cut) % n >= n / 2),
                    vec![a[i], a[j], b[j], b[i]],
                ));
            }
        }
    }
    fn join(&mut self, a: &[usize], b: &[usize], key: u32, cut: usize) {
        self.joint(a, b, key, cut, |_| false)
    }
    fn crease(&mut self, r: &[usize], strength: Q) {
        for (k, &i) in r.iter().enumerate() {
            self.sharp.push((i, r[(k + 1) % r.len()], strength));
        }
    }
    fn cap(&mut self, mut r: Ring, reverse: bool, sharp: Q) {
        if reverse {
            r.reverse();
        }
        if sharp > ZERO {
            self.crease(&r, sharp);
        }
        let k = self.key();
        self.f.push((k, r));
    }
    fn tube(&mut self, path: &[(V, Q, Q)], mut axis: V, n: usize, e: Q, sharp: Q) {
        let mut last: Option<Ring> = None;
        let k = self.key();
        for (i, &(center, w, r)) in path.iter().enumerate() {
            let dir =
                (path[(i + 1).min(path.len() - 1)].0 - path[i.saturating_sub(1)].0).normalize();
            let b = axis.cross(dir).normalize();
            axis = dir.cross(b);
            let ring = self.ring(n, |t, _| oval(center, axis * w, b * r, t, e));
            match last {
                None => self.cap(ring.clone(), true, sharp),
                Some(ref prior) => self.join(prior, &ring, k, n / 4),
            }
            last = Some(ring);
        }
        self.cap(last.unwrap(), false, sharp);
    }
    // Turn a panel into a watertight lining. Reverse the inner winding and
    // divide the returns into short strips along each open contour.
    fn lining(&mut self, inner: Vec<V>, crease: Q) {
        let n = self.p.len();
        debug_assert_eq!(n, inner.len());
        self.p.extend(inner);
        let mut edges = BTreeMap::new();
        let offset = self.last + 2;
        self.last += offset;
        for i in 0..self.f.len() {
            let (key, f) = &self.f[i];
            for (j, &a) in f.iter().enumerate() {
                let b = f[(j + 1) % f.len()];
                if edges.remove(&(b, a)).is_none() {
                    edges.insert((a, b), ());
                }
            }
            self.f
                .push((key + offset, f.iter().rev().map(|&j| j + n).collect()));
        }
        let mut rim: BTreeMap<_, _> = edges.into_keys().collect();
        while let Some((&first, _)) = rim.first_key_value() {
            let mut a = first;
            let mut step = 0;
            loop {
                let b = rim.remove(&a).expect("panel rim");
                if step % 4 == 0 {
                    self.key();
                }
                self.f.push((self.last, vec![b, a, a + n, b + n]));
                self.sharp.extend([(a, b, crease), (a + n, b + n, crease)]);
                a = b;
                step += 1;
                if a == first {
                    break;
                }
            }
        }
    }
    fn thicken(&mut self, thickness: Q) {
        let mut ns = vec![V::ZERO; self.p.len()];
        for (_, f) in &self.f {
            let normal = (self.p[f[1]] - self.p[f[0]])
                .cross(self.p[f[2]] - self.p[f[0]])
                .normalize();
            for &i in f {
                ns[i] += normal;
            }
        }
        self.lining(
            self.p
                .iter()
                .zip(ns)
                .map(|(&p, n)| {
                    if n == V::ZERO {
                        p
                    } else {
                        p - thickness * n.normalize()
                    }
                })
                .collect(),
            num(63) / num(100),
        );
    }
}
impl Output {
    fn bone(&mut self, name: &str, parent: Option<&str>, point: V, rotation: V, radius: Q) {
        let k = self.landmarks.scale * (num(1) / num(1000));
        self.joints.push(Joint::new(
            name.into(),
            parent.map(String::from),
            point * k,
            rotation,
            radius * k,
        ))
    }
    fn piece(&mut self, id: &str, material: &str, mut s: Surface, level: u8, atlas: Option<&str>) {
        let mut used = vec![false; s.p.len()];
        for &i in s.f.iter().flat_map(|(_, f)| f) {
            used[i] = true;
        }
        let mut map = vec![usize::MAX; used.len()];
        let mut points = vec![];
        for (i, p) in s.p.into_iter().enumerate() {
            if used[i] {
                map[i] = points.len();
                points.push(p * ((num(1) / num(1000)) * self.landmarks.scale));
            }
        }
        for (key, i) in s.labels {
            debug_assert!(used[i], "{key}");
            self.landmarks.vertices.insert(key, map[i]);
        }
        for (_, f) in &mut s.f {
            for i in f {
                *i = map[*i];
            }
        }
        for (a, b, _) in &mut s.sharp {
            *a = map[*a];
            *b = map[*b];
        }
        let cage = Cage::generated(
            points.into_iter().collect(),
            s.f,
            level,
            s.sharp.into_iter().collect(),
            s.uv.into_iter().collect(),
        );
        self.pieces.push((
            Entry {
                part_id: id.into(),
                material: material.into(),
                fields: serde_json::json!({}),
                parent: None,
                shared: None,
                placement: crate::fixed::Affine::IDENTITY,
            },
            PartSpec::organic(cage, atlas.map(String::from)),
        ));
    }
    fn tissue(&mut self, id: &str, material: &str, s: Surface, level: u8) {
        self.landmarks.tissue.insert(id.into());
        self.piece(id, material, s, level, Some("portrait"));
    }
    fn region(&mut self, name: &str, s: &Surface, start: usize) {
        let charts = s.f[start..]
            .iter()
            .map(|v| v.0)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        self.regions.insert(
            name.into(),
            Region {
                part_id: "anatomy".into(),
                charts,
            },
        );
    }
}
impl Pattern {
    pub fn build(self) -> Result<Output> {
        for (name, x, a, b) in [
            ("stature", self.stature_mm, num(1500), num(2050)),
            ("shoulder_width", self.shoulder_width_mm, num(350), num(510)),
            (
                "chest",
                self.chest_scale,
                (num(92) / num(100)),
                (num(109) / num(100)),
            ),
            ("head width", self.head.width_mm, num(130), num(192)),
            ("occiput", self.head.occiput_depth_mm, num(52), num(126)),
            ("chin", self.head.chin_mm, num(1490), num(1550)),
            ("eyes", self.head.eye_spacing_mm, num(56), num(70)),
            ("orbit", self.head.orbit_depth_mm, TWO, num(17)),
            ("nose", self.head.nose_projection_mm, num(10), num(30)),
            ("mouth", self.head.mouth_width_mm, num(40), num(56)),
            ("opposition", self.hands.opposition_deg, ZERO, num(75)),
            (
                "spread",
                self.hands.spread,
                (num(65) / num(100)),
                (num(145) / num(100)),
            ),
            (
                "finger length",
                self.hands.length_scale,
                (num(85) / num(100)),
                (num(12) / num(10)),
            ),
            ("ease", self.uniform.ease_mm, num(10), num(45)),
            ("strap width", self.uniform.strap_width_mm, num(24), num(56)),
            (
                "strap offset",
                self.uniform.strap_offset_mm,
                -num(90),
                num(90),
            ),
            ("pocket", self.uniform.pocket_x_mm, num(65), num(175)),
            ("fold", self.uniform.fold_depth_mm, ZERO, num(9)),
            ("fringe", self.hair.fringe_mm, -num(12), num(24)),
            (
                "sweep",
                self.hair.sweep,
                -(num(15) / num(10)),
                (num(15) / num(10)),
            ),
            ("breathing", self.idle.chest_deg, -num(6), num(6)),
            ("head turn", self.idle.head_turn_deg, -num(20), num(20)),
        ] {
            if !(a..=b).contains(&x) {
                return Err(Error::new(
                    "invalid_character",
                    format!("{name}: {x} outside [{a},{b}]"),
                ));
            }
        }
        if self.hair.counts.iter().any(|n| !(12..=64).contains(n))
            || self
                .idle
                .flexion_deg
                .iter()
                .any(|x| !(-num(20)..=num(48)).contains(x))
        {
            return Err(Error::new(
                "invalid_character",
                "hair counts 12..64, joint rotations -20..48 degrees",
            ));
        }
        let mut out = Output::default();
        out.landmarks.scale = self.stature_mm / num(1756);
        body::build(&self, &mut out);
        face::features(&self.head, &mut out);
        hair::build(&self, &mut out);
        apparel::build(&self, &mut out);
        let (_, body) = out
            .pieces
            .iter_mut()
            .find(|(e, _)| e.part_id == "anatomy")
            .unwrap();
        let crate::mesh::Shape::Subdiv { cage } = &mut body.shape else {
            unreachable!()
        };
        cage.warps = self.warps;
        Ok(out)
    }
}

// Oriented transverse sections with optional longitudinal fluting. All inputs mm.
pub fn anatomical(value: serde_json::Value) -> Result<PartSpec> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Form {
        shape: Loft,
        atlas: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields, tag = "type", rename_all = "snake_case")]
    enum Loft {
        AnatomicalLoft {
            axis: V,
            up: V,
            rings: Vec<[Q; 5]>,
            segments: usize,
            levels: u8,
            power: Q,
            #[serde(default)]
            ribs: usize,
            #[serde(default)]
            relief: Q,
            #[serde(default)]
            warps: Vec<crate::morph::Warp>,
        },
    }
    let form: Form =
        serde_json::from_value(value).map_err(|e| Error::new("invalid_loft", e.to_string()))?;
    let Loft::AnatomicalLoft {
        axis,
        up,
        rings,
        segments,
        levels,
        power: e,
        ribs,
        relief,
        warps,
    } = form.shape;
    let center = |p: &[Q; 5]| v(p[0], p[1], p[2]);
    if !axis.is_normalized()
        || (!up.is_normalized())
        || axis.dot(up).abs() > (num(1) / num(100000u128))
        || !(8..=64).contains(&segments)
        || !segments.is_multiple_of(4)
        || rings.len() < 3
        || rings.len() > 96
        || !((num(36) / num(100))..=(num(14) / num(10))).contains(&e)
        || relief.abs() > (num(24) / num(100))
        || ribs > segments / 2
        || rings.iter().any(|p| p[3] <= ZERO || p[4] <= ZERO)
        || rings
            .windows(2)
            .any(|p| (center(&p[1]) - center(&p[0])).dot(axis) <= ZERO)
    {
        return Err(Error::new(
            "invalid_loft",
            "expected orthonormal axes, positive radii and ordered anatomical stations",
        ));
    }
    let mut body = Surface::default();
    let mut previous = Vec::new();
    let mut key = 0;
    for (k, p) in rings.iter().enumerate() {
        let ring = body.ring(segments, |a, _| {
            let h = ONE + relief * (a * num(ribs) + (num(23) / num(100)) * num(k)).cos();
            oval(
                center(p),
                up * (p[3] * h),
                up.cross(axis) * (p[4] * h),
                a,
                e,
            )
        });
        if k == 0 {
            body.cap(ring.clone(), true, ZERO)
        } else {
            if k % 4 == 1 {
                key = body.key()
            }
            body.join(&previous, &ring, key, segments / 4)
        }
        previous = ring;
    }
    body.cap(previous, false, ZERO);
    let mut cage = Cage::generated(
        body.p
            .into_iter()
            .map(|p| p / crate::fixed::q(1000))
            .collect(),
        body.f,
        levels,
        body.sharp.into_iter().collect(),
        body.uv.into_iter().collect(),
    );
    cage.warps = warps;
    Ok(PartSpec::organic(cage, form.atlas))
}

// Real exponents of nonnegative bases in superellipse sections.
// ln(2) is rounded from 2 atanh(1/3) at the fixed binary scale.
fn positive_power(a: Q, e: Q) -> Q {
    use std::result::Result;
    const LN_2: Q = Q(bnum::n!(0xb17217f7d1cf79abc9e3b39803f2f6afI256));
    if e == ONE {
        return a;
    }
    if a == ZERO && e > ZERO {
        return ZERO;
    }
    (a.log2() * e * LN_2).exp()
}
