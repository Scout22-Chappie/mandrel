//! Sewn, rest-metric cloth. Paper and dressing guides are supplied in mm.
//! All constraints, contact projections and residuals use metres, Q127.128.
//! Particle and constraint order follows the specification, never a hash table.
#[cfg(test)]
use crate::legacy_numeric::Measure;
mod body;
mod paper;
pub(crate) mod strain;
use crate::fixed::{V2 as U, V3 as V, q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    mesh::Mesh,
    scene::{Part, check_id},
};
use body::Body;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Garment {
    pub part_id: String,
    pub material: String,
    colliders: Vec<String>,
    panels: Vec<Panel>,
    seams: Vec<Seam>,
    #[serde(default)]
    pins: Vec<Edge>,
    // Restrict only this direction, letting the edge gather in its plane.
    pin_normal: Option<V>,
    transition: Option<body::Transition>,
    fabric: Fabric,
    steps: usize,
    iterations: usize,
    dt: Q,
    gravity: V,
    damping: Q,
    friction: Q,
    clearance_mm: Q,
    settle_mm: Q,
    seed: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fabric {
    warp: Q,
    weft: Q,
    shear: Q,
    bend: Q,
    thickness_mm: Q,
    // Reinforced weaves also limit diagonal extension between yarns.
    bias_limit: Option<Q>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Panel {
    id: String,
    #[serde(default)]
    grid: [usize; 2],
    contour: Option<paper::Contour>,
    size_mm: U,
    #[serde(default)]
    cut: BTreeMap<Side, Curve>,
    rows: Vec<Row>,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    rib: bool,
    #[serde(default = "one")]
    elastic_ratio: Q,
    channel_mm: Option<Q>,
    #[serde(default)]
    creases: Vec<Crease>,
}
/// Residual curvature of a soft press in flat pattern coordinates.
/// No world-space pin, unrolled metric or simulated seam length is changed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Crease {
    from_mm: U,
    to_mm: U,
    width_mm: Q,
    rise_mm: Q,
}
impl Crease {
    fn profile(&self, uv: U) -> Q {
        let line = self.to_mm - self.from_mm;
        let offset = uv * num(1000) - self.from_mm;
        let t = offset.dot(line) / line.length_squared();
        if !(ZERO..ONE).contains(&t) {
            return ZERO;
        }
        let r = offset.perp_dot(line) / (self.width_mm * line.length());
        let envelope = num(4) * t * (ONE - t);
        (num(1) / num(1000)) * self.rise_mm * envelope.powi(3) * (-MID * r * r).exp()
    }
}
fn one() -> Q {
    ONE
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Curve {
    Bezier([Q; 4]),
    Polyline(Vec<Q>),
}
impl Curve {
    fn eval(&self, t: Q) -> Q {
        match self {
            Self::Polyline(p) => {
                let x = t * num(p.len() - 1);
                let i = (x.int() as usize).min(p.len() - 2);
                p[i] + (p[i + 1] - p[i]) * (x - num(i))
            }
            Self::Bezier([a, b, c, d]) => {
                let s = ONE - t;
                s * s * (s * *a + num(3) * t * *b) + t * t * (num(3) * s * *c + t * *d)
            }
        }
    }
}
// A finite set of cross-section guides supplies an initial placement only.
// No guide or pose-dependent target is used by the subsequent solve.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    at: usize,
    #[serde(flatten)]
    guide: Guide,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Guide {
    Gather {
        start_mm: V,
        along: V,
        normal: V,
        pleats_mm: Vec<Q>,
        ratio: Q,
    },
    Arc {
        center: V,
        sin: V,
        cos: V,
        degrees: [Q; 2],
    },
    Rail(Vec<V>),
}
impl Row {
    fn sample(&self, u: Q) -> V {
        match &self.guide {
            // Equal arc length in the uncompressed paper. Alternate the
            // transverse slope to spend excess weft in folds. Only pins
            // remain fixed after dressing, all other rows are released.
            Guide::Gather {
                start_mm,
                along,
                normal,
                pleats_mm,
                ratio,
            } => {
                let x = u * pleats_mm.iter().copied().sum::<Q>();
                let mut s = x;
                let mut rise = ZERO;
                for &pitch in pleats_mm {
                    if s <= pitch {
                        rise = s.min(pitch - s);
                        break;
                    }
                    s -= pitch;
                }
                *start_mm
                    + *along * (x * *ratio)
                    + *normal * (rise * (ONE - *ratio * *ratio).sqrt())
            }
            Guide::Arc {
                center,
                sin,
                cos,
                degrees: [a, b],
            } => {
                let (s, c) = (*a + (*b - *a) * u).to_radians().sin_cos();
                *center + *sin * s + *cos * c
            }
            Guide::Rail(p) => {
                let z = u * num(p.len() - 1);
                let i = (z.int() as usize).min(p.len() - 2);
                p[i].lerp(p[i + 1], z - num(i))
            }
        }
    }
}
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "snake_case")]
enum Side {
    Left,
    Right,
    Bottom,
    Top,
}
#[derive(Deserialize, Debug)]
struct Edge(String, String, usize, usize);
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seam {
    a: Edge,
    b: Edge,
    #[serde(default = "one")]
    ratio: Q,
}

pub struct FabricData {
    pub report: Value,
    count: usize,
    face_panels: Vec<u32>,
    stretchable: Vec<bool>,
    pub distances: Vec<[Q; 3]>,
    pub yarn: Vec<[U; 3]>,
}
fn bad(msg: impl Into<String>) -> Error {
    Error::new("invalid_pattern", msg)
}
fn pair(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}
struct Cell {
    elastic: bool,
    ids: [usize; 3],
    uv: [U; 3],
    edge: [Q; 3],
    chart: u32,
    rib: bool,
}
struct Link {
    a: usize,
    b: usize,
    rest: Q,
    alpha: Q,
    lambda: Q,
    elastic: bool,
}
struct Bend {
    rest: Q,
    ids: [usize; 4],
    grad: [Q; 4],
    lambda: V,
    softness: Q,
}
struct Channel {
    grad: Vec<(usize, Q)>,
    rest: Q,
    lambda: Q,
}
struct Pattern {
    x: Vec<V>,
    free: Vec<Q>,
    sliding: BTreeSet<usize>,
    cells: Vec<Cell>,
    links: Vec<Link>,
    bends: Vec<Bend>,
    channels: Vec<Channel>,
    boundary: BTreeMap<usize, usize>,
    seam_pairs: Vec<(usize, usize)>,
    take_up: Q,
}
fn root(map: &[usize], mut i: usize) -> usize {
    while map[i] != i {
        i = map[i]
    }
    i
}
impl Garment {
    fn pattern(&self) -> Result<Pattern> {
        let f = &self.fabric;
        if !(5..=2000).contains(&self.steps)
            || !(1..=80).contains(&self.iterations)
            || !((num(1) / num(10000))..=(num(5) / num(100))).contains(&self.dt)
            || !(ZERO..ONE).contains(&self.damping)
            || !(ZERO..=ONE).contains(&self.friction)
            || self.panels.is_empty()
            || !self.gravity.is_finite()
            || f.bias_limit
                .is_some_and(|b| !(ZERO..=(num(10) / num(100))).contains(&b) || b == ZERO)
            || !((num(1) / num(10))..=num(5)).contains(&f.thickness_mm)
            || !(f.thickness_mm..=num(30)).contains(&self.clearance_mm)
            || !((num(1) / num(1000))..=ONE).contains(&self.settle_mm)
            || [f.warp, f.weft, f.shear, f.bend]
                .iter()
                .any(|x| !(ZERO..=ONE).contains(x))
        {
            return Err(bad(
                "invalid integration, contact, thickness or compliance parameters",
            ));
        }
        let mut panels = BTreeMap::new();
        let mut flats = vec![];
        let mut initial = vec![];
        for panel in &self.panels {
            check_id(&panel.id)?;
            if panels
                .insert(&panel.id, (flats.len(), initial.len()))
                .is_some()
            {
                return Err(bad(format!("duplicate panel {}", panel.id)));
            }
            let mut flat = panel.flatten()?;
            initial.append(&mut flat.start);
            flats.push(flat);
        }
        let span = |e: &Edge| -> Result<Vec<usize>> {
            let &(chart, off) = panels
                .get(&e.0)
                .ok_or_else(|| bad(format!("unknown edge {e:?}")))?;
            let ids = flats[chart]
                .edges
                .get(&e.1)
                .ok_or_else(|| bad(format!("unknown edge {e:?}")))?;
            if e.2.max(e.3) >= ids.len() {
                return Err(bad(format!("edge outside panel: {e:?}")));
            }
            let mut v: Vec<_> = ids[e.2.min(e.3)..=e.2.max(e.3)]
                .iter()
                .map(|i| off + i)
                .collect();
            if e.2 > e.3 {
                v.reverse()
            }
            Ok(v)
        };

        let mut parent: Vec<_> = (0..initial.len()).collect();
        let mut sewn = BTreeMap::new();
        let mut seam_pairs = Vec::new();
        let mut take_up: Q = ZERO;
        for s in &self.seams {
            let (a, b) = (span(&s.a)?, span(&s.b)?);
            if a.len() != b.len() || a.len() < 2 || !((num(25) / num(100))..=ONE).contains(&s.ratio)
            {
                return Err(Error::new(
                    "seam_tear",
                    format!("incompatible {:?} <-> {:?}", s.a, s.b),
                ));
            }
            for e in [a.as_slice(), b.as_slice()] {
                for ij in e.windows(2) {
                    if sewn.insert(pair(ij[0], ij[1]), s.ratio).is_some() {
                        return Err(Error::new(
                            "seam_tear",
                            format!("boundary sewn twice: {:?} / {:?}", s.a, s.b),
                        ));
                    }
                }
            }
            for (i, j) in a.into_iter().zip(b) {
                let (u, v) = (root(&parent, i), root(&parent, j));
                parent[u.max(v)] = u.min(v);
                take_up = take_up.max(initial[i].distance(initial[j]));
                seam_pairs.push((i, j));
            }
        }
        // Closed-form, zero-compliance seam projection. Eliminate equal DOFs
        // after averaging all members, including multi-panel intersections.
        let mut dense = BTreeMap::new();
        let map: Vec<_> = (0..initial.len())
            .map(|i| {
                let next = dense.len();
                *dense.entry(root(&parent, i)).or_insert(next)
            })
            .collect();
        let mut x = vec![V::ZERO; dense.len()];
        let mut free = vec![ZERO; x.len()];
        for (i, &q) in map.iter().enumerate() {
            x[q] += initial[i];
            free[q] += ONE
        }
        for (q, w) in x.iter_mut().zip(&mut free) {
            *q /= *w;
            *w = ONE;
        }
        if self
            .pin_normal
            .is_some_and(|n| !n.is_normalized() || self.pins.is_empty())
        {
            return Err(bad("pin_normal needs a unit vector and a pinned boundary"));
        }
        let mut sliding = BTreeSet::new();
        for pin in &self.pins {
            for i in span(pin)? {
                if self.pin_normal.is_some() {
                    sliding.insert(map[i]);
                } else {
                    free[map[i]] = ZERO;
                }
            }
        }
        let mut cells = vec![];
        let mut links = vec![];
        let mut bends = vec![];
        let mut channels = vec![];
        let mut half = BTreeMap::new();
        let mut seed = self.seed;
        for (chart, (p, flat)) in self.panels.iter().zip(&flats).enumerate() {
            for crease in &p.creases {
                if crease.from_mm.distance(crease.to_mm) < ONE
                    || crease.width_mm <= ZERO
                    || crease.rise_mm.abs() > crease.width_mm
                {
                    return Err(bad(format!(
                        "{} invalid soft crease endpoints, width or rise",
                        p.id
                    )));
                }
            }
            let (_, off) = panels[&p.id];
            let mut edges = BTreeSet::new();
            let ratio = if p.channel_mm.is_some() {
                ONE
            } else {
                p.elastic_ratio
            };
            for &tri in &flat.tris {
                let [l, h, r] = tri.map(|k| flat.points[k]);
                let area = (h - l).perp_dot(r - l);
                let max = l
                    .distance_squared(h)
                    .max(h.distance_squared(r))
                    .max(r.distance_squared(l));
                if area <= (num(1) / num(1000000000000u128)) || max > num(10) * area {
                    return Err(bad(format!(
                        "{} folded or anisotropic paper cell {tri:?} {l} {h} {r}",
                        p.id
                    )));
                }
                let mut tri = tri;
                if p.reverse {
                    tri.swap(1, 2)
                }
                let ids = tri.map(|k| map[off + k]);
                let uv = tri.map(|k| flat.points[k]);
                let high_elastic = p.rib && p.elastic_ratio < ONE;
                for k in 0..3 {
                    let (i, j, z) = (k, (k + 1) % 3, (k + 2) % 3);
                    let (a, b, c) = (ids[i], ids[j], ids[z]);
                    let delta = uv[j] - uv[i];
                    let len = delta.length();
                    if a == b || half.insert((a, b), cells.len()).is_some() {
                        return Err(Error::new(
                            "seam_tear",
                            format!("{} reversed or pinched seam at {a}-{b}", p.id),
                        ));
                    }
                    if let Some(&other) = half.get(&(b, a)) {
                        let adj: &Cell = &cells[other];
                        let k = adj.ids.iter().position(|&v| v == b).unwrap();
                        let d = adj.ids[(k + 2) % 3];
                        let e = adj.uv[(k + 1) % 3];
                        let line = adj.uv[k] - e;
                        let to = adj.uv[(k + 2) % 3] - e;
                        // Finite-difference curvature stencil across each unfolded
                        // edge. The coefficients annihilate affine maps of the paper.
                        let u = uv[z] - uv[i];
                        let hc = area / len;
                        let hd = to.perp_dot(line).abs() / line.length();
                        let t = hd / (hc + hd);
                        let w = t * u.dot(delta) / delta.length_squared()
                            + (ONE - t) * to.dot(line) / line.length_squared();
                        let grad = [w - ONE, -w, t, ONE - t];
                        // A hinge on a seam has no single flat coordinate system.
                        let mut rest = ZERO;
                        if adj.chart == chart as u32 && !p.creases.is_empty() {
                            let patch = [uv[i], uv[j], uv[z], adj.uv[(k + 2) % 3]];
                            for crease in &p.creases {
                                for (coord, weight) in patch.into_iter().zip(grad) {
                                    rest += crease.profile(coord) * weight;
                                }
                            }
                        }
                        bends.push(Bend {
                            ids: [a, b, c, d],
                            grad,
                            rest,
                            lambda: V::ZERO,
                            softness: if high_elastic && p.channel_mm.is_some() {
                                num(12)
                            } else {
                                ONE
                            },
                        });
                    }
                    let key = pair(off + tri[i], off + tri[j]);
                    if edges.insert(key) {
                        let rest = (delta.x * ratio).hypot(delta.y)
                            * sewn.get(&key).copied().unwrap_or(ONE);
                        let t = (delta.x / len).powi(2);
                        links.push(Link {
                            a,
                            b,
                            rest,
                            alpha: (t * f.weft
                                + (ONE - t) * f.warp
                                + (num(32) / num(100)) * t * (ONE - t) * f.shear)
                                / self.dt.powi(2),
                            lambda: ZERO,
                            elastic: rest < len * num(999999) / num(1000000),
                        });
                    }
                }
                cells.push(Cell {
                    ids,
                    uv,
                    edge: tri.map(|k| flat.distances[k]),
                    chart: chart as u32,
                    rib: p.rib,
                    elastic: high_elastic,
                });
            }
            if let Some(width) = p.channel_mm {
                let [n, m] = p.grid;
                for j in 0..=m {
                    let row = &map[off + j * (n + 1)..off + (j + 1) * (n + 1)];
                    let dx = p.size_mm.x / num(n);
                    for i in 0..n {
                        // A continuous elastic core follows the low pass centreline
                        // of the casing. Each station shares neighbours on BOTH
                        // sides. The fabric links retain their full cut lengths.
                        let noise = |k: usize| {
                            let h = self.seed.wrapping_add(k as u32).wrapping_mul(0x9E3779B9);
                            num((h ^ (h >> 16)).wrapping_mul(0x85EBCA6B)) / num(u32::MAX)
                        };
                        let variation = (0..7).map(|j| noise((i + j) % n)).sum::<Q>() / num(7);
                        let w = width * ((num(45) / num(100)) + (num(11) / num(10)) * variation);
                        let mut grad = BTreeMap::new();
                        for (k, sign) in [(i, -ONE), (i + 1, ONE)] {
                            let mut weights = vec![];
                            let mut sum = ZERO;
                            let r = (w / dx).ceil().int() as isize;
                            for l in -r..=r {
                                let mut v = k as isize + l;
                                if row[0] == row[n] {
                                    v = v.rem_euclid(n as isize)
                                } else if v < 0 || v > n as isize {
                                    continue;
                                }
                                let weight = (-num(3) * (num(l) * dx / w).powi(2)).exp();
                                sum += weight;
                                weights.push((row[v as usize], weight));
                            }
                            for (idx, val) in weights {
                                *grad.entry(idx).or_insert(ZERO) += sign * val / sum;
                            }
                        }
                        let length = grad.iter().map(|(&k, &v)| x[k] * v).sum::<V>().length();
                        let rest = if row[n] == row[0] {
                            dx * (num(1) / num(1000))
                        } else {
                            length
                        };
                        channels.push(Channel {
                            grad: grad.into_iter().collect(),
                            rest: rest * p.elastic_ratio,
                            lambda: ZERO,
                        });
                    }
                    // A seeded, correlated curvature imperfection starts buckling
                    // without imposing either a wavelength or a gathered silhouette.
                    for i in 0..n {
                        if j == 0 {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            let height = (num(seed) / num(u32::MAX) - MID) * (num(2) / num(1000));
                            for l in 0..=m {
                                let a = off + l * (n + 1) + i;
                                let normal = (x[map[a + 1]] - x[map[a]])
                                    .cross(x[map[off + (n + 1) * m + i]] - x[map[off + i]]);
                                if let Some(dir) = normal.try_normalize() {
                                    x[map[a]] += height * dir;
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut boundary = BTreeMap::new();
        for &(i, j) in half.keys() {
            if !half.contains_key(&(j, i)) && boundary.insert(i, j).is_some() {
                return Err(Error::new("seam_tear", format!("branching hem at {i}")));
            }
        }
        if boundary.values().copied().collect::<BTreeSet<_>>() != boundary.keys().copied().collect()
        {
            return Err(Error::new("seam_tear", "incomplete boundary"));
        }
        Ok(Pattern {
            x,
            free,
            sliding,
            cells,
            links,
            bends,
            channels,
            boundary,
            seam_pairs: seam_pairs
                .into_iter()
                .map(|(a, b)| (map[a], map[b]))
                .collect(),
            take_up,
        })
    }
}

struct Run {
    rms: Q,
    peak: Q,
    hits: Vec<usize>,
    travel: Q,
    chord_error: Q,
    warmup: Q,
    settle_iterations: usize,
}
impl Pattern {
    fn normals(&self) -> Result<Vec<V>> {
        let mut n = vec![V::ZERO; self.x.len()];
        for face in &self.cells {
            let [a, b, c] = face.ids.map(|i| self.x[i]);
            let normal = (b - a).cross(c - a);
            for i in face.ids {
                n[i] += normal
            }
        }
        n.into_iter()
            .enumerate()
            .map(|(i, v)| {
                v.try_normalize().ok_or_else(|| {
                    Error::new("cloth_lock", format!("collapsed fabric at particle {i}"))
                })
            })
            .collect()
    }
    fn drape(&mut self, g: &Garment, obstacles: &[Body]) -> Result<Run> {
        let h = g.dt;
        let radius = g.clearance_mm * (num(1) / num(1000));
        let bend = g.fabric.bend / (h * h);
        let n = self.normals()?;
        let planes = g.pin_normal.map(|n| {
            self.sliding
                .iter()
                .map(|&i| (i, n, self.x[i].dot(n)))
                .collect::<Vec<_>>()
        });
        let x = &mut self.x;
        let mut seed = g.seed;
        // Sub-millimetre grain imperfections break ideal symmetry at buckling.
        for (i, p) in x.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *p += n[i] * (num(seed) / num(u32::MAX) - MID) * (num(7) / num(10000)) * self.free[i];
            for b in obstacles {
                *p = b.seat(*p, radius)
            }
        }
        if let Some(anchors) = &planes {
            for &(i, n, d) in anchors {
                let a = d - x[i].dot(n);
                x[i] += a * n;
            }
        }
        let start = x.clone();
        let mut v = vec![V::ZERO; x.len()];
        let mut last = x.clone();
        let w = &self.free;
        let mut stats = Run {
            rms: ZERO,
            peak: ZERO,
            hits: vec![0; obstacles.len()],
            travel: ZERO,
            chord_error: ZERO,
            warmup: ZERO,
            settle_iterations: 0,
        };
        let yarns = strain::constraints(&self.cells);
        let mut residual = ZERO;
        let mut carry = vec![V::ZERO; x.len()];
        let mut directors = vec![V::ZERO; x.len()];
        let mut touched = vec![false; x.len()];
        for step in 0..g.steps {
            let bodies: Vec<_> = obstacles.iter().map(|b| b.step(step)).collect();
            carry.fill(V::ZERO);
            last.copy_from_slice(x);
            let gap = g.fabric.thickness_mm * (num(23) / num(10000));
            let folds = Fold::find(x, &self.cells, gap * num(17) / num(10))?;
            directors.fill(V::ZERO);
            touched.fill(false);
            for face in &self.cells {
                let [a, b, c] = face.ids.map(|i| x[i]);
                let n = (b - a).cross(c - a);
                for i in face.ids {
                    directors[i] += n
                }
            }
            for d in &mut directors {
                *d = d.normalize();
            }
            for (i, p) in x.iter_mut().enumerate() {
                *p += w[i] * (h * v[i] + g.gravity * h * h);
            }
            for c in &mut self.channels {
                c.lambda = ZERO;
            }
            for c in &mut self.links {
                c.lambda = ZERO;
            }
            for c in &mut self.bends {
                c.lambda = V::ZERO;
            }
            // Gauss-Seidel XPBD with per-step Lagrange multipliers. Stiffness
            // lives in pattern space. Shear uses both bias directions.
            for iter in 0..g.iterations {
                // Alternate the sweep to cancel directional bias.
                let order = |k: usize, n: usize| if iter % 2 == 0 { n - 1 - k } else { k };
                for k in 0..self.links.len() {
                    let index = order(k, self.links.len());
                    let e = &mut self.links[index];
                    let (i, j) = (e.a, e.b);
                    if w[i] + w[j] == ZERO {
                        continue;
                    }
                    let d = x[i] - x[j];
                    let l = d.length();
                    if l < (num(1) / num(100000000000u128)) {
                        return Err(Error::new(
                            "cloth_lock",
                            format!("step {step}: coincident spring {i}-{j}"),
                        ));
                    }
                    let dl = (e.rest - l - e.alpha * e.lambda) / (w[i] + w[j] + e.alpha);

                    e.lambda += dl;
                    let q = d * (dl / l);
                    x[i] += q * w[i];
                    x[j] -= q * w[j];
                }
                for k in 0..self.bends.len() {
                    let key = order(k, self.bends.len());
                    let e = &mut self.bends[key];
                    let [a, b, c, d] = e.ids;
                    let [i, j, u, v] = e.grad;
                    let alpha = bend * e.softness;
                    let inv = w[a] * i * i + w[b] * j * j + w[c] * u * u + w[d] * v * v;
                    if inv == ZERO {
                        continue;
                    }
                    let mut residual = i * x[a] + j * x[b] + u * x[c] + v * x[d] + e.lambda * alpha;
                    if e.rest != ZERO {
                        residual -= (directors[a] + directors[b]) * (MID * e.rest);
                    }
                    let dl = -residual / (inv + alpha);
                    e.lambda += dl;
                    x[a] += w[a] * i * dl;
                    x[b] += w[b] * j * dl;
                    x[c] += w[c] * u * dl;
                    x[d] += w[d] * v * dl;
                }
                for c in &mut self.channels {
                    let mut d = V::ZERO;
                    let mut inv = ZERO;
                    for &(i, a) in &c.grad {
                        d += a * x[i];
                        inv += a * a * w[i];
                    }
                    if inv == ZERO {
                        continue;
                    }
                    let alpha = (num(8) / num(100)) * g.fabric.weft / (h * h);
                    let dl = (c.rest - d.length() - c.lambda * alpha) / (inv + alpha);
                    c.lambda += dl;
                    let q = d.normalize() * dl;
                    for &(i, a) in &c.grad {
                        x[i] += w[i] * a * q;
                    }
                }
                for fold in &folds {
                    fold.project(x, w, gap);
                }
                // Prevent local inversion against the one-ring material director.
                // The gradient of signed double area is a rotated opposite edge.
                for face in &self.cells {
                    let [a, b, c] = face.ids;
                    let n = directors[a] + directors[b] + directors[c];
                    let [u, v, z] = face.uv;
                    let min = (v - u).perp_dot(z - u).abs() * (num(42) / num(100));
                    let area = (x[b] - x[a]).cross(x[c] - x[a]).dot(n);
                    if area < min * num(3) {
                        let target = min * n.length();
                        if area < target {
                            let da = (x[b] - x[c]).cross(n);
                            let db = (x[c] - x[a]).cross(n);
                            let dc = -(da + db);
                            let k = w[a] * da.length_squared()
                                + w[b] * db.length_squared()
                                + w[c] * dc.length_squared();
                            if k > ZERO {
                                let dl = (target - area) / k;
                                x[a] += da * (w[a] * dl);
                                x[b] += db * (w[b] * dl);
                                x[c] += dc * (w[c] * dl);
                            }
                        }
                    }
                }
                for e in &yarns {
                    e.project(x, w, num(1055) / num(1000));
                }
                if let Some(anchors) = &planes {
                    for &(i, n, d) in anchors {
                        let offset = d - x[i].dot(n);
                        x[i] += n * offset;
                    }
                }
                if iter + 1 < g.iterations && iter % 2 == 0 {
                    for (i, p) in x.iter_mut().enumerate() {
                        if w[i] == ZERO {
                            continue;
                        }
                        for b in &bodies {
                            if b.sweep_particle(last[i], p, radius) {
                                touched[i] = true;
                                carry[i] = b.transport(last[i]);
                            }
                        }
                    }
                }
            }
            let mut kinetic = ZERO;
            stats.peak = ZERO;
            for (i, p) in x.iter_mut().enumerate() {
                if w[i] == ZERO {
                    continue;
                }
                // Only the accepted segment moves material through time.
                // Iterate supporting planes to a simultaneous feasible point.
                let mut touched = touched[i];
                for k in 0..128 {
                    let mut changed = false;
                    for (j, b) in bodies.iter().enumerate() {
                        if b.sweep_particle(last[i], p, radius) {
                            stats.hits[j] += 1;
                            carry[i] = b.transport(last[i]);
                            changed = true;
                            touched = true;
                        }
                    }
                    if let Some(n) = g.pin_normal
                        && self.sliding.contains(&i)
                        && changed
                    {
                        *p += n * (last[i] - *p).dot(n);
                    }
                    if !changed {
                        break;
                    }
                    if k == 127 {
                        return Err(Error::new(
                            "cloth_lock",
                            format!("incompatible contacts at step {step}, particle {i} to {p}"),
                        ));
                    }
                }
                let d = *p - last[i];
                v[i] = (if touched {
                    d.lerp(carry[i], g.friction)
                } else {
                    d
                }) / h
                    * g.damping;
                for b in &bodies {
                    stats.chord_error = stats.chord_error.max(b.chord_error(last[i], *p));
                }
                kinetic += d.length_squared();
                stats.peak = stats.peak.max(d.length());
                stats.travel = stats.travel.max(start[i].y - p.y);
            }
            stats.rms = (kinetic / num(x.len())).sqrt();
            if !stats.rms.is_finite() {
                return Err(Error::new(
                    "cloth_lock",
                    format!("nonfinite solve at step {step}"),
                ));
            }
            if let Some(t) = &g.transition {
                if step < t.start && step + 5 >= t.start {
                    stats.warmup = stats.warmup.max(stats.rms)
                }
                if step + 1 == t.start && stats.warmup > g.settle_mm * (num(1) / num(1000)) {
                    return Err(Error::new(
                        "cloth_not_settled",
                        format!(
                            "dressing at step {}: {} mm",
                            t.start,
                            stats.warmup * num(1000)
                        ),
                    ));
                }
                if step >= t.start && step < t.end {
                    for (body, part) in bodies.iter().zip(&g.colliders) {
                        body.verify(
                            &self.cells,
                            &last,
                            x,
                            g.fabric.thickness_mm * (num(5) / num(10000)) + stats.chord_error,
                            step,
                            part,
                        )?;
                    }
                }
                if stats.chord_error + g.fabric.thickness_mm * (num(5) / num(10000))
                    >= radius - (num(1) / num(10000000u128))
                {
                    return Err(Error::new(
                        "cloth_lock",
                        format!(
                            "step {step}: rotation exceeds sweep clearance, error {} mm",
                            stats.chord_error * num(1000)
                        ),
                    ));
                }
            }
            if step + 5 >= g.steps {
                residual = Q::max(residual, stats.rms)
            }
        }
        if let Some(anchors) = &planes {
            for &(i, n, d) in anchors {
                if (d - x[i].dot(n)).abs() > (num(1) / num(1000000u128)) {
                    return Err(Error::new(
                        "cloth_lock",
                        format!("particle {i} cannot reach support plane"),
                    ));
                }
            }
        }
        if residual > g.settle_mm * (num(1) / num(1000)) {
            return Err(Error::new(
                "cloth_not_settled",
                format!(
                    "step {}: last-window RMS {} mm, limit {}",
                    g.steps,
                    residual * num(1000),
                    g.settle_mm
                ),
            ));
        }
        let bodies: Vec<_> = obstacles.iter().map(|b| b.step(g.steps)).collect();
        // Form a curvature-limited midsurface at sewn junctions. Relax
        // high-frequency spikes only; do not shrink the free hem contours.
        let mut rings = vec![Vec::new(); x.len()];
        for cell in &self.cells {
            let [a, b, c] = cell.ids;
            for (i, j) in [(a, b), (b, c), (c, a)] {
                rings[i].push(j);
            }
        }
        let prev: BTreeMap<_, _> = self.boundary.iter().map(|(&i, &j)| (j, i)).collect();
        for cycle in 0..4 {
            for _ in 0..3 {
                last.copy_from_slice(x);
                let normals = self
                    .cells
                    .iter()
                    .map(|cell| {
                        let [a, b, c] = cell.ids.map(|id| last[id]);
                        (b - a).cross(c - a).normalize()
                    })
                    .collect::<Vec<_>>();
                directors.fill(V::ZERO);
                for (f, &n) in self.cells.iter().zip(&normals) {
                    for i in f.ids {
                        directors[i] += n
                    }
                }
                let mut sharp = vec![ZERO; x.len()];
                for (f, &n) in self.cells.iter().zip(&normals) {
                    for i in f.ids {
                        sharp[i] = sharp[i].max(ONE - n.dot(directors[i].normalize()))
                    }
                }
                // Relax the support ring too. Smoothing a pole in isolation can
                // leave the vertices around it in the same pinched configuration.
                let mut support = sharp.clone();
                for (i, nbrs) in rings.iter().enumerate() {
                    if sharp[i] > (num(38) / num(100)) {
                        for &j in nbrs {
                            support[j] = support[j].max(sharp[i] * num(55) / num(100));
                        }
                    }
                }
                let sharp = support;
                for (i, neighbours) in rings.iter().enumerate() {
                    if w[i] == ZERO || self.sliding.contains(&i) {
                        continue;
                    }
                    if let Some(&right) = self.boundary.get(&i) {
                        let a = last[prev[&i]] - last[i];
                        let b = last[right] - last[i];
                        let c = ONE + a.normalize().dot(b.normalize());
                        if c.max(sharp[i]) < (num(13) / num(100)) {
                            continue;
                        }
                        x[i] = last[i] + (num(27) / num(100)) * (a + b);
                    } else {
                        if sharp[i] < (num(95) / num(1000)) {
                            continue;
                        }
                        let avg =
                            neighbours.iter().map(|&j| last[j]).sum::<V>() / num(neighbours.len());
                        x[i] = last[i]
                            .lerp(avg, (sharp[i] * num(85) / num(100)).min(num(66) / num(100)));
                    }
                    for body in &bodies {
                        body.sweep_particle(last[i], &mut x[i], radius);
                    }
                }
            }
            // Coupled contact/strain relaxation after the last curvature pass.
            // Every accepted correction is swept. Audit again on the stored mesh.
            let mut delta = vec![V::ZERO; x.len()];
            for it in 0..[380, 210, 140, 440][cycle] {
                last.copy_from_slice(x);
                // Restarted inertial projection transports low-frequency load
                // across many adjacent triangles without a soft strain cap.
                if cycle < 3 && it % 39 != 0 {
                    for (q, d) in x.iter_mut().zip(&delta) {
                        *q += (num(91) / num(100)) * *d;
                    }
                }
                // Keep the short diagonals in a buckled patch from collapsing.
                for e in &self.links {
                    let d = x[e.b] - x[e.a];
                    let min = e.rest * (num(68) / num(100));
                    let limit = if d.length_squared() < min * min {
                        min
                    } else if let Some(bias) = g.fabric.bias_limit
                        && d.length_squared()
                            > (e.rest * (ONE + (num(85) / num(100)) * bias)).powi(2)
                    {
                        e.rest * (ONE + (num(85) / num(100)) * bias)
                    } else {
                        continue;
                    };
                    if w[e.a] + w[e.b] > ZERO {
                        let dx = d * ((limit / d.length() - ONE) / (w[e.a] + w[e.b]));
                        x[e.a] -= w[e.a] * dx;
                        x[e.b] += w[e.b] * dx;
                    }
                }
                let mut peak = ZERO;
                for k in 0..yarns.len() {
                    let e = &yarns[if it % 2 == 0 { k } else { yarns.len() - 1 - k }];
                    peak = peak.max(e.project(
                        x,
                        w,
                        [
                            (num(1044) / num(1000)),
                            num(1056) / num(1000),
                            num(1062) / num(1000),
                            (num(1072) / num(1000)),
                        ][cycle],
                    ));
                }
                for (i, p) in x.iter_mut().enumerate() {
                    if *p == last[i] {
                        continue;
                    }
                    for b in &bodies {
                        b.sweep_particle(last[i], p, radius);
                    }
                }
                if let Some(anchors) = &planes {
                    for &(i, n, d) in anchors {
                        let a = d - x[i].dot(n);
                        x[i] += a * n;
                    }
                }
                for ((d, q), p) in delta.iter_mut().zip(x.iter()).zip(&last) {
                    *d = (*q - *p).clamp_length_max(num(65) / num(100000));
                }
                stats.settle_iterations += 1;
                if peak < (num(83) / num(1000))
                    && delta
                        .iter()
                        .all(|d| d.length_squared() < (num(1) / num(10000000000u128)))
                {
                    break;
                }
            }
        }
        stats.rms = residual;
        Ok(stats)
    }
    fn shell(&self, g: &Garment) -> Result<(Mesh, Vec<[Q; 3]>)> {
        // Intersect the incident normal hemispheres for a finite-thickness
        // offset. Area averaging alone can point through a small gusset face.
        let mut n = self.normals()?;
        let faces: Vec<_> = self
            .cells
            .iter()
            .map(|f| {
                let [a, b, c] = f.ids.map(|i| self.x[i]);
                (b - a).cross(c - a).normalize()
            })
            .collect();
        for _ in 0..22 {
            for (face, &axis) in self.cells.iter().zip(&faces) {
                for i in face.ids {
                    let c = axis.dot(n[i]);
                    if c < (num(22) / num(100)) {
                        n[i] = (n[i] + axis * ((num(225) / num(1000)) - c)).normalize();
                    }
                }
            }
        }
        let r = g.fabric.thickness_mm * (num(5) / num(10000));
        let count = self.x.len();
        let mut mesh = Mesh::default();
        let mut distances = vec![];
        let mut normals = vec![];
        for s in [ONE, -ONE] {
            for (i, &p) in self.x.iter().enumerate() {
                mesh.positions.push(p + n[i] * (s * r));
                normals.push(n[i] * s);
            }
        }
        let mut hem = BTreeMap::new();
        let mut outward = vec![V::ZERO; count];
        for (&a, &b) in &self.boundary {
            let dir = (self.x[b] - self.x[a]).normalize();
            for i in [a, b] {
                outward[i] += dir.cross(n[i]);
            }
        }
        for &i in self.boundary.keys() {
            let side = outward[i].normalize();
            let mut row = [i, 0, 0, 0, i + count];
            for (k, index) in row.iter_mut().enumerate().take(4).skip(1) {
                let (s, c) = ((RIGHT * MID) * num(k)).sin_cos();
                let normal = c * n[i] + s * side;
                *index = mesh.positions.len();
                mesh.positions.push(self.x[i] + normal * r);
                normals.push(normal);
            }
            hem.insert(i, row);
        }
        let mut emit =
            |ids: [usize; 3], uv: [U; 3], key: u32, edge: [Q; 3], rib: bool| -> Result<()> {
                let [a, b, c] = ids.map(|i| mesh.positions[i]);
                let face = (b - a).cross(c - a).try_normalize().ok_or_else(|| {
                    Error::new("cloth_lock", format!("collapsed shell at {ids:?}"))
                })?;
                // A folded cuff has a hard normal break. Keep smooth
                // normals only inside the 65 degree crease cone.
                let smooth = ids.map(|i| {
                    if normals[i].dot(face) < (num(42) / num(100)) {
                        face
                    } else {
                        normals[i]
                    }
                });
                mesh.mapped(ids.map(|i| i as u32), smooth, key, uv);
                mesh.triangles.last_mut().unwrap().panel = u8::from(rib);
                distances.push(edge);
                Ok(())
            };
        let charts = g.panels.len() as u32;
        for f in &self.cells {
            emit(f.ids, f.uv, f.chart, f.edge, f.rib)?;
            let [a, b, c] = f.ids;
            let [u, v, w] = f.uv;
            let [s, t, h] = f.edge;
            emit(
                [a + count, c + count, b + count],
                [u, w, v],
                charts + f.chart,
                [s, h, t],
                f.rib,
            )?;
        }
        let mut edges = self.boundary.clone();
        let mut key = charts * 2;
        while let Some((&first, _)) = edges.first_key_value() {
            let mut i = first;
            let mut length = ZERO;
            loop {
                let j = edges.remove(&i).unwrap();
                let end = length + self.x[i].distance(self.x[j]);
                for k in 0..4 {
                    let y = num(k) * r * (RIGHT * MID);
                    let z = num(k + 1) * r * (RIGHT * MID);
                    let (a, b, c, d) = (hem[&i][k], hem[&i][k + 1], hem[&j][k + 1], hem[&j][k]);
                    emit(
                        [a, b, c],
                        [U::new(length, y), U::new(length, z), U::new(end, z)],
                        key,
                        [ZERO; 3],
                        false,
                    )?;
                    emit(
                        [a, c, d],
                        [U::new(length, y), U::new(end, z), U::new(end, y)],
                        key,
                        [ZERO; 3],
                        false,
                    )?;
                }
                i = j;
                if i == first {
                    break;
                }
                length = end;
                if length > (num(18) / num(100)) {
                    key += 1;
                    length = ZERO
                }
            }
            key += 1;
        }
        Ok((mesh, distances))
    }
}

impl Garment {
    pub fn build(&self, parts: &[Part], material: usize, atlas: usize) -> Result<Part> {
        if let Some(t) = &self.transition {
            t.validate(self)?
        }
        let mut pattern = self.pattern()?;
        let mut ids = vec![];
        let mut obstacles = vec![];
        for name in &self.colliders {
            let i = parts
                .iter()
                .position(|p| &p.id == name)
                .ok_or_else(|| bad(format!("unknown collider {name}")))?;
            if ids.contains(&i) {
                return Err(bad(format!("duplicate collider {name}")));
            }
            ids.push(i);
            obstacles.push(Body::create(self, &parts[i])?);
        }
        let run = pattern.drape(self, &obstacles)?;
        let mut stretch: Q = ZERO;
        let mut squared = ZERO;
        let mut elastic = pattern.channels.len();
        let mut measured = 0;
        for e in &pattern.links {
            measured += 1;
            let error = pattern.x[e.a].distance(pattern.x[e.b]) / e.rest - ONE;
            stretch = stretch.max(error);
            squared += error * error;
            elastic += usize::from(e.elastic);
        }
        if let Some(limit) = self.fabric.bias_limit
            && stretch > limit
        {
            return Err(Error::new(
                "excessive_cloth_strain",
                format!("diagonal or yarn edge {stretch} > {limit}"),
            ));
        }
        let particles = pattern.x.len();
        let residual = pattern
            .seam_pairs
            .iter()
            .map(|&(a, b)| pattern.x[a].distance(pattern.x[b]))
            .fold(ZERO, Q::max);
        let (mesh, distances) = pattern.shell(self)?;
        let (bounds, volume, aspect, worst_face) = mesh.inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )?;
        let yarn = mesh.charts.iter().map(|c| c.1).collect();
        let report = json!({"panels":self.panels.iter().map(|p|&p.id).collect::<Vec<_>>(),
            "particles":particles,
        "transition":self.transition.as_ref().map(|t|json!({"start":t.start,"end":t.end,"swept_intervals":t.end-t.start,"swept_face_tests":(t.end-t.start)*pattern.cells.len()*self.colliders.len(),"warmup_rms_mm":run.warmup*num(1000),"sweep_error_bound_mm":run.chord_error*num(1000)})),
        "strain_iterations":run.settle_iterations,"channel_stations":pattern.channels.len(),
        "paper_extents_mm":self.panels.iter().enumerate().map(|(i,p)|{
            let mut lo=U::splat(Q::MAX);let mut hi=-lo;
            for pt in pattern.cells.iter().filter(|c|c.chart==i as u32).flat_map(|c|c.uv){lo=lo.min(pt);hi=hi.max(pt);}
            (&p.id,(hi-lo)*num(1000))
        }).collect::<BTreeMap<_,_>>(),
        "paper_faces":self.panels.iter().enumerate().map(|(i,p)|(&p.id,pattern.cells.iter().filter(|c|c.chart==i as u32).count())).collect::<BTreeMap<_,_>>(),"sewn_pairs":pattern.seam_pairs.len(),"max_take_up_mm":num(1000)*pattern.take_up,
            "seam_residual_mm":residual*num(1000),"elastic_links":elastic,"peak_tension_strain":stretch,
            "rms_strain":(squared/num(measured)).sqrt(),"settling_rms_mm":num(1000)*run.rms,
            "peak_step_mm":run.peak*num(1000),"max_drop_mm":run.travel*num(1000),"contact_projections":self.colliders.iter().zip(&run.hits).collect::<BTreeMap<_,_>>(),
            "steps":self.steps,"dt":self.dt,"iterations":self.iterations,"thickness_mm":self.fabric.thickness_mm,
            "paper_islands":self.panels.len(),"hem_edges":pattern.boundary.len(),"hem_bevel_segments":4});
        let part = Part {
            owner: parts.len(),
            id: self.part_id.clone(),
            material,
            atlas,
            parent: None,
            local: crate::fixed::Affine::IDENTITY,
            world: crate::fixed::Affine::IDENTITY,
            normal_matrix: crate::fixed::Matrix3::IDENTITY,
            mesh,
            bounds,
            volume,
            aspect,
            worst_face,
            decal: None,
            graduations: None,
            rotary: false,
            high: None,
            anchors: Default::default(),
            attach: None,
            parity: ONE,
            machining: Default::default(),
            braid: None,
            cloth: Some(FabricData {
                report,
                count: particles,
                face_panels: pattern.cells.iter().map(|c| c.chart).collect(),
                stretchable: self
                    .panels
                    .iter()
                    .map(|p| p.rib && p.elastic_ratio < ONE)
                    .collect(),
                distances,
                yarn,
            }),
        };
        Ok(part)
    }
}

pub fn audit(parts: &[Part]) -> Result<Value> {
    let mut report = json!({});
    for (i, p) in parts.iter().enumerate() {
        let Some(data) = &p.cloth else { continue };
        let strain = crate::quality_gate::cloth_strain(p, data)?;
        let solid = Solid::garment(p, p.positions().collect());
        let mut gaps = BTreeMap::new();
        for (j, q) in parts.iter().enumerate().take(i + 1) {
            let shape;
            let body = if i == j {
                &solid
            } else {
                shape = Solid::garment(q, q.positions().collect());
                &shape
            };
            if let Some(at) = solid.penetration(body) {
                let neighbourhood: Vec<_> = p
                    .mesh
                    .triangles
                    .iter()
                    .filter(|t| {
                        let [a, b, c] = t.indices.map(|i| p.mesh.positions[i as usize]);
                        let n = (b - a).cross(c - a).normalize();
                        (at - a).dot(n).abs() < (num(1) / num(10000000u128))
                            && [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| {
                                (v - u).cross(at - u).dot(n) > -(num(1) / num(10000000000u128))
                            })
                    })
                    .map(|t| t.indices)
                    .take(4)
                    .collect();
                return Err(Error::new(
                    if i == j {
                        "cloth_lock"
                    } else {
                        "garment_penetration"
                    },
                    format!("{} / {} at {at}", p.id, q.id),
                )
                .part(&p.id)
                .details(json!({"pair":[p.id,q.id],"point":at,"triangles":neighbourhood})));
            }
            if i != j {
                gaps.insert(
                    &q.id,
                    solid.separation(body, crate::fixed::ONE / num(20)) * num(1000),
                );
            }
        }
        let mut row = data.report.clone();
        row["strain"] = strain;
        row["clearance_mm_capped_at_50"] = json!(gaps);
        report[&p.id] = row;
    }
    Ok(report)
}

// Frictionless vertex/triangle unilateral contacts between distant parts
// of the same garment (for instance, sleeve against bodice). Grid cells
// hold only vertex IDs. Face order, then z/y/x and insertion order are fixed.
struct Fold {
    point: usize,
    tri: [usize; 3],
    bary: V,
    n: V,
}
impl Fold {
    fn find(x: &[V], faces: &[Cell], gap: Q) -> Result<Vec<Self>> {
        let lo = x.iter().copied().reduce(V::min).unwrap();
        let hi = x.iter().copied().reduce(V::max).unwrap();
        let cell = |v: V| {
            glam::IVec3::from_array(
                ((v - lo) / (num(14) / num(1000)))
                    .to_array()
                    .map(|x| x.int() as i32),
            )
        };
        let dims = cell(hi) + glam::IVec3::ONE;
        let count = dims.as_i64vec3().element_product();
        if !(1..=5000000).contains(&count) {
            return Err(Error::new(
                "cloth_lock",
                format!("unbounded cloth grid {dims}"),
            ));
        }
        let strides = glam::IVec3::new(1, dims.x, dims.x * dims.y);
        let mut heads = vec![usize::MAX; count as usize];
        let mut next = vec![0; x.len()];
        for (i, p) in x.iter().enumerate() {
            let k = cell(*p).dot(strides) as usize;
            next[i] = heads[k];
            heads[k] = i;
        }
        let mut contacts = vec![];
        for f in faces {
            let [a, b, c] = f.ids.map(|i| x[i]);
            let margin = V::splat(gap);
            let min = a.min(b).min(c) - margin;
            let max = a.max(b).max(c) + margin;
            let (l, h) = (cell(min.max(lo)), cell(max.min(hi)));
            let u = b - a;
            let v = c - a;
            let normal = u.cross(v);
            let inv = ONE / normal.length_squared();
            for z in l.z..=h.z {
                for y in l.y..=h.y {
                    for k in l.x..=h.x {
                        let mut p = heads[glam::IVec3::new(k, y, z).dot(strides) as usize];
                        while p != usize::MAX {
                            let i = p;
                            p = next[i];
                            let q = x[i];
                            if f.ids.contains(&i)
                                || (q - min).min_element() < ZERO
                                || (max - q).min_element() < ZERO
                            {
                                continue;
                            }
                            let d = q - a;
                            let s = (d.cross(v)).dot(normal) * inv;
                            let t = (u.cross(d)).dot(normal) * inv;
                            let bc = V::new(ONE - s - t, s, t);
                            if bc.min_element() < -(num(8) / num(100)) {
                                continue;
                            }
                            let r = d.dot(normal);
                            if r * r * inv < gap * gap {
                                contacts.push(Self {
                                    point: i,
                                    tri: f.ids,
                                    bary: bc,
                                    n: normal * (r.signum() * inv.sqrt()),
                                })
                            }
                        }
                    }
                }
            }
        }
        Ok(contacts)
    }
    fn project(&self, x: &mut [V], w: &[Q], gap: Q) {
        let [a, b, c] = self.tri;
        let p = self.point;
        let [u, v, z] = self.bary.to_array();
        let dist = self.n.dot(x[p] - x[a] * u - x[b] * v - x[c] * z);
        let k = w[p] + w[a] * u * u + w[b] * v * v + w[c] * z * z;
        if dist < gap && k > ZERO {
            let d = self.n * ((gap - dist) / k);
            x[p] += d * w[p];
            x[a] -= d * (u * w[a]);
            x[b] -= d * (v * w[b]);
            x[c] -= d * (z * w[c]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;
    fn sample() -> Value {
        let panel = |id: &str, l: i32, r: i32| {
            json!({
                "id":id,"size_mm":[60,80],"grid":[6,8],
                "rows":[{"at":0,"rail":[[l,52,40],[r,52,40]]},
                        {"at":8,"rail":[[l,52,-40],[r,52,-40]]}]
            })
        };
        json!({"part_id":"swatch","material":"cotton","colliders":["board"],
        "panels":[panel("a",-62,-2),panel("b",2,62)],
        "seams":[{"a":["a","right",0,8],"b":["b","left",0,8]}],
        "fabric":{"weft":crate::exact::decimal(1,6),"warp":crate::exact::decimal(2,6),"shear":crate::exact::decimal(8,5),"bend":crate::exact::decimal(7,5),"thickness_mm":crate::exact::decimal(12,1)},
        "seed":71,"gravity":[0,crate::exact::decimal(-981,2),0],"steps":90,"iterations":5,"damping":crate::exact::decimal(76,2),"friction":crate::exact::decimal(55,2),"clearance_mm":3,"settle_mm":crate::exact::decimal(15,2),"dt":crate::exact::decimal(8,3)})
    }
    fn scene(g: Value) -> Scene {
        Scene::parse(&serde_json::to_vec(&json!({
            "materials":[{"id":"cotton","color":[255,255,255]},{"id":"oak","color":[140,110,80]}],
            "parts":[{"part_id":"board","material":"oak","shape":{"type":"box","size":[crate::exact::decimal(2,1),crate::exact::decimal(2,2),crate::exact::decimal(2,1)]}}],
            "cloth":[g]
        })).unwrap()).unwrap()
    }
    #[test]
    fn soft_press_changes_bending_without_distorting_paper_or_seams() {
        let mut input = sample();
        input["panels"][0]["creases"] = json!([{"from_mm":[16,3],"to_mm":[43,77],"width_mm":12,"rise_mm":crate::exact::decimal(35,1)}]);
        let flat: Garment = serde_json::from_value(sample()).unwrap();
        let sewn: Garment = serde_json::from_value(input.clone()).unwrap();
        let reference = flat.pattern().unwrap();
        let formed = sewn.pattern().unwrap();
        assert!(reference.bends.iter().all(|b| b.rest == ZERO));
        assert!(formed.bends.iter().any(|b| b.rest.abs() > ONE / num(10000)));
        assert!(
            formed
                .links
                .iter()
                .map(|l| l.rest)
                .eq(reference.links.iter().map(|l| l.rest))
        );
        let a = scene(input.clone());
        let b = scene(input.clone());
        let surface = &a.parts[1].mesh;
        assert_eq!(surface.positions, b.parts[1].mesh.positions);
        assert!(
            surface
                .positions
                .iter()
                .any(|p| p.y > num(138) / num(10000))
        );
        assert_eq!(
            audit(&a.parts).unwrap()["swatch"]["seam_residual_mm"],
            crate::exact::decimal(0, 0)
        );
        input["panels"][0]["creases"][0]["width_mm"] = json!(crate::exact::decimal(0, 0));
        let invalid: Garment = serde_json::from_value(input).unwrap();
        assert!(
            invalid
                .pattern()
                .err()
                .unwrap()
                .message
                .contains("soft crease")
        );
    }
    #[test]
    fn stitched_shell_rest_uv_and_determinism() {
        let a = scene(sample());
        let b = scene(sample());
        let mesh = &a.parts[1].mesh;
        for (p, q) in mesh.positions.iter().zip(&b.parts[1].mesh.positions) {
            assert_eq!(p, q);
            assert!(p.y >= num(123) / num(10000) && p.y < num(138) / num(10000));
        }
        assert_eq!(mesh.positions.len(), b.parts[1].mesh.positions.len());
        assert_eq!(mesh.triangles, b.parts[1].mesh.triangles);
        let rep = audit(&a.parts).unwrap();
        let g = &rep["swatch"];
        assert_eq!(g["sewn_pairs"], 9);
        assert!(
            (g["max_take_up_mm"].fixed_value().unwrap() - crate::fixed::q(4)).abs()
                < (crate::fixed::q(1) / crate::fixed::q(1000000000u128))
        );
        assert_eq!(g["seam_residual_mm"], crate::exact::decimal(0, 0));
        assert!(g["contact_projections"]["board"].as_u64().unwrap() > 0);
        assert!(
            g["clearance_mm_capped_at_50"]["board"]
                .fixed_value()
                .unwrap()
                > (crate::fixed::q(23) / crate::fixed::q(10))
        );
        assert_eq!(a.report()["parts"][1]["euler_characteristic"], 2);
        assert!(
            mesh.inspect(
                crate::fixed::Affine::IDENTITY,
                crate::fixed::Matrix3::IDENTITY
            )
            .unwrap()
            .1 > ZERO
        );
        let data = a.parts[1].cloth.as_ref().unwrap();
        let mut ids = BTreeSet::new();
        let mut ratio = None;
        for (f, u) in a.uv.parts[1].iter().zip(&data.yarn) {
            if f.island >= 2 {
                continue;
            }
            ids.insert(f.island);
            for i in 0..3 {
                let j = (i + 1) % 3;
                let scale = f.uv[i].distance(f.uv[j]) / u[i].distance(u[j]);
                assert!((scale - *ratio.get_or_insert(scale)).abs() < ONE / num(10_000));
            }
        }
        assert_eq!(ids.len(), 2);
    }
    #[test]
    fn fast_sweep_stops_on_entry_side_and_rejects_final_overlap() {
        let mut s = scene(sample());
        let fixture = Solid::collider(&s.parts[0]);
        use crate::fixed::*;
        let mut end = V3::new(q(22) / q(1000), -(q(4) / q(10)), -(q(5) / q(1000)));
        assert!(fixture.sweep_particle(
            V3::new(q(22) / q(1000), q(3) / q(10), -(q(5) / q(1000))),
            &mut end,
            q(3) / q(1000)
        ));
        assert!((end.y - q(13) / q(1000)).abs() < (q(1) / q(1000000000u128)));
        // Entirely inside, without a single triangle crossing.
        for p in &mut s.parts[1].mesh.positions {
            p.y -= num(13) / num(1000);
        }
        assert_eq!(audit(&s.parts).unwrap_err().code, "garment_penetration");
    }
    #[test]
    fn concave_cubic_neckline_retains_cut_and_refines_hem() {
        let mut g = sample();
        g["panels"] = json!([{
            "id":"chest","size_mm":[120,120],
            "contour":{"pitch_mm":12,"start":[0,0],"segments":[
                {"edge":"hem","to":[120,0],"divisions":24},
                {"edge":"side","to":[120,120],"divisions":13},
                {"edge":"shoulder","to":[88,120],"divisions":3},
                {"edge":"neck","to":[32,120],"divisions":11,"controls":[[87,72],[33,72]]},
                {"edge":"left_shoulder","to":[0,120],"divisions":3},
                {"edge":"left","to":[0,0],"divisions":13}
            ],"zones":[{"min":[0,0],"max":[120,30],"pitch_mm":5}]},
            "rows":[{"at":0,"rail":[[0,0,0],[120,0,0]]},{"at":1,"rail":[[0,120,0],[120,120,0]]}]
        }]);
        g["seams"] = json!([]);
        let garment: Garment = serde_json::from_value(g.clone()).unwrap();
        let a = garment.pattern().unwrap();
        let b = garment.pattern().unwrap();
        assert_eq!(a.x, b.x);
        let mut lower = 0;
        let mut upper = 0;
        for c in &a.cells {
            let p = c.uv.iter().copied().sum::<U>() / num(3);
            assert!(
                !((num(5) / num(100)..num(7) / num(100)).contains(&p.x)
                    && p.y > num(99) / num(1000))
            );
            lower += usize::from(p.y < num(3) / num(100));
            upper += usize::from((num(35) / num(1000)..num(65) / num(1000)).contains(&p.y));
        }
        assert!(lower > upper * 2);
        assert_eq!(a.boundary.len(), 67);
        g["panels"][0]["contour"]["segments"][1]["to"] = json!([42, -20]);
        let bad: Garment = serde_json::from_value(g).unwrap();
        assert_eq!(bad.pattern().err().unwrap().code, "invalid_pattern");
    }
    #[test]
    fn inspect_rejects_overstretched_cotton_even_when_seams_close() {
        let mut s = scene(sample());
        for p in &mut s.parts[1].mesh.positions {
            p.x *= num(118) / num(100);
        }
        let err = audit(&s.parts).unwrap_err();
        assert_eq!(err.code, "excessive_cloth_strain");
    }
    #[test]
    fn continuous_triangle_sweep_catches_between_frames_and_between_vertices() {
        let s = scene(sample());
        let board = Solid::collider(&s.parts[0]);
        use crate::fixed::*;
        let a = [
            V3::new(-(q(35) / q(100)), q(7) / q(100), -(q(22) / q(100))),
            V3::new(q(35) / q(100), q(7) / q(100), -(q(22) / q(100))),
            V3::new(ZERO, q(7) / q(100), q(39) / q(100)),
        ];
        let b = a.map(|p| p - (q(21) / q(100)) * V3::Y);
        assert!(board.swept_face(a, a, q(1) / q(1000)).is_none());
        assert!(board.swept_face(b, b, q(1) / q(1000)).is_none());
        let (_, lo, hi) = board.swept_face(a, b, q(1) / q(1000)).unwrap();
        assert!(lo > (q(27) / q(100)) && hi < q(30) / q(100));
        let mut g = sample();
        g["steps"] = json!(125);
        g["transition"] = json!({"start":55,"end":92,
            "poses":[{"part":"board","from_mm":[0,-2,0],"from_deg":[0,0,3]}]});
        let a = scene(g.clone());
        let b = scene(g);
        let report = audit(&a.parts).unwrap();
        assert_eq!(report["swatch"]["transition"]["swept_intervals"], 37);
        assert!(
            report["swatch"]["transition"]["sweep_error_bound_mm"]
                .fixed_value()
                .unwrap()
                > crate::fixed::ZERO
        );
        for (l, r) in a.parts[1]
            .mesh
            .positions
            .iter()
            .zip(&b.parts[1].mesh.positions)
        {
            assert_eq!(l, r);
        }
    }
    #[test]
    fn invalid_seams_and_curves_fail_at_the_pattern() {
        for (n, expected) in [
            (0, "seam_tear"),
            (1, "seam_tear"),
            (2, "invalid_pattern"),
            (3, "invalid_pattern"),
        ] {
            let mut g = sample();
            match n {
                0 => g["seams"][0]["b"][3] = json!(6),
                1 => g["seams"] = json!([g["seams"][0], g["seams"][0]]),
                2 => g["panels"][0]["cut"] = json!({"top":{"bezier":[0,-200,-200,0]}}),
                _ => g["panels"][0]["elastic_ratio"] = json!(0),
            }
            assert_eq!(
                serde_json::from_value::<Garment>(g)
                    .unwrap()
                    .pattern()
                    .err()
                    .unwrap()
                    .code,
                expected
            );
        }
    }
    #[test]
    fn sliding_support_constrains_height_without_freezing_gathers() {
        let mut g = sample();
        g["panels"] = json!([g["panels"][0]]);
        g["seams"] = json!([]);
        g["pins"] = json!([["a", "top", 0, 6]]);
        g["pin_normal"] = json!([0, 1, 0]);
        g["panels"][0]["elastic_ratio"] = json!(crate::exact::decimal(8, 1));
        g["gravity"] = json!([0, 0, 0]);
        let s: Garment = serde_json::from_value(g.clone()).unwrap();
        let mut p = s.pattern().unwrap();
        p.drape(&s, &[]).unwrap();
        let edge = &p.x[56..];
        assert!(
            edge.iter()
                .all(|q| (q.y - num(52) / num(1000)).abs() < ONE / num(10000000000i64))
        );
        assert!(edge[0].distance(edge[6]) < num(54) / num(1000));
        g["pin_normal"] = json!([0, 0, 0]);
        let s: Garment = serde_json::from_value(g).unwrap();
        assert_eq!(s.pattern().err().unwrap().code, "invalid_pattern");
    }
    #[test]
    fn moving_sheet_cannot_silently_exit_as_settled() {
        let mut g = sample();
        g["steps"] = json!(5);
        let s: Garment = serde_json::from_value(g).unwrap();
        assert_eq!(
            s.pattern().unwrap().drape(&s, &[]).err().unwrap().code,
            "cloth_not_settled"
        );
    }
    #[test]
    fn shorter_elastic_catches_buckle_unshortened_weft() {
        let mut g = sample();
        g["panels"] = json!([g["panels"][0]]);
        g["seams"] = json!([]);
        g["gravity"] = json!([0, 0, 0]);
        g["panels"][0]["channel_mm"] = json!(crate::exact::decimal(19, 0));
        g["fabric"]["bend"] = json!(crate::exact::decimal(1, 3));
        g["fabric"]["shear"] = json!(crate::exact::decimal(1, 3));
        let simulate = |mut a: Value, ratio: Q| {
            a["panels"][0]["elastic_ratio"] = json!(ratio);
            let s: Garment = serde_json::from_value(a).unwrap();
            let mut p = s.pattern().unwrap();
            p.drape(&s, &[]).unwrap();
            let span = p.x[0].distance(p.x[6]);
            let folds = p
                .x
                .chunks(7)
                .map(|r| r.windows(2).map(|w| w[0].distance(w[1])).sum::<Q>() - r[0].distance(r[6]))
                .sum::<Q>();
            (span, folds)
        };
        let plain = simulate(g.clone(), ONE);
        let tight = simulate(g, num(3) / num(4));
        assert!(
            tight.0 < plain.0 * num(9) / num(10) && tight.1 > plain.1 + ONE / num(1000),
            "{plain:?} {tight:?}"
        );
    }
}
