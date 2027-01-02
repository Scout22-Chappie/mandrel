//! Subtract profiled mill/drill volumes from planar lands of a closed B-rep.
//! Each opening shares its exact vertex indices with the reversed cutter wall.
//! Remesh a whole land once, independent of its original triangulation.
use crate::fixed::{q as num, *};
use crate::{
    assembly::{Anchor, Anchors},
    contact::Solid,
    error::{Error, Result},
    mesh::{Mesh, Shape, count},
    scene::{Part, check_id},
    stock::positive,
    sweep::{Sample, circle, rounded},
};

use serde::Deserialize;
use serde_json::{Value, json};

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    id: String,
    datum: String,
    at: V2,
    #[serde(default)]
    twist_deg: Q,
    array: Option<Array>,
    tool: Tool,
    #[serde(default)]
    segments: u32,
    #[serde(default)]
    entry_chamfer: Q,
    exit_chamfer: Option<Q>,
    min_wall: Q,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Array {
    Circular {
        count: u32,
        #[serde(default)]
        start_deg: Q,
    },
    Linear {
        count: u32,
        step: V2,
    },
}

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Tool {
    ThroughHole {
        radius: Q,
    },
    Bore {
        radius: Q,
        depth: Q,
    },
    Counterbore {
        radius: Q,
        head_radius: Q,
        seat_depth: Q,
        depth: Option<Q>,
    },
    Countersink {
        radius: Q,
        mouth_radius: Q,
        angle_deg: Q,
        depth: Option<Q>,
    },
    Slot {
        length: Q,
        width: Q,
        depth: Option<Q>,
    },
    Pocket {
        size: V2,
        corner_radius: Q,
        depth: Option<Q>,
    },
    Subtract {
        points: Vec<V2>,
        depth: Option<Q>,
    },
}

impl Tool {
    fn name(&self) -> &'static str {
        match self {
            Self::ThroughHole { .. } => "through_hole",
            Self::Bore { .. } => "bore",
            Self::Counterbore { .. } => "counterbore",
            Self::Countersink { .. } => "countersink",
            Self::Slot { .. } => "slot",
            Self::Pocket { .. } => "pocket",
            Self::Subtract { .. } => "subtract",
        }
    }
    fn depth(&self) -> Option<Q> {
        match *self {
            Self::ThroughHole { .. } => None,
            Self::Bore { depth, .. } => Some(depth),
            Self::Counterbore { depth, .. }
            | Self::Countersink { depth, .. }
            | Self::Slot { depth, .. }
            | Self::Subtract { depth, .. }
            | Self::Pocket { depth, .. } => depth,
        }
    }
}

fn failure(code: &'static str, id: &str, msg: impl AsRef<str>) -> Error {
    Error::new(code, format!("cut '{id}': {}", msg.as_ref())).details(json!({"feature":id}))
}

pub fn check_feature_id(id: &str) -> Result<()> {
    if id == "stock" {
        return Err(failure(
            "reserved_feature",
            id,
            "'stock' identifies the uncut surface in opens and wall reports",
        ));
    }
    check_id(id)
}

#[derive(Clone, Copy)]
struct Frame {
    p: V3,
    x: V3,
    y: V3,
    n: V3,
}
impl Frame {
    fn at(a: Anchor) -> Self {
        let n = a.normal.normalize();
        let y = n.cross(a.tangent).normalize();
        Self {
            p: a.origin,
            x: y.cross(n),
            y,
            n,
        }
    }
    fn offset(self, uv: V2, angle: Q) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            p: self.point(uv, ZERO),
            x: self.x * c + self.y * s,
            y: self.y * c - self.x * s,
            n: self.n,
        }
    }
    fn point(&self, v: V2, depth: Q) -> V3 {
        self.p + self.x * v.x + self.y * v.y - self.n * depth
    }
    fn project(&self, p: V3) -> V2 {
        V2::new((p - self.p).dot(self.x), (p - self.p).dot(self.y))
    }
    fn anchor(&self, d: Q, exit: bool) -> Anchor {
        Anchor {
            origin: (self.p - self.n * d),
            normal: (if exit { -self.n } else { self.n }),
            tangent: self.x,
        }
    }
}

#[derive(Clone, Copy)]
struct Station {
    depth: Q,
    offset: Q,
}
struct Job {
    name: String,
    kind: &'static str,
    frame: Frame,
    entry: usize,
    exit: Option<usize>,
    samples: Vec<Sample<V2>>,
    stations: Vec<Station>,
    min_wall: Q,
    seat: Q,
}
struct Land {
    frame: Frame,
    boundary: Vec<[u32; 2]>,
    rims: Vec<[u32; 2]>,
}

#[derive(Default)]
pub struct Plan {
    jobs: Vec<Job>,
    lands: Vec<Land>,
    faces: Vec<Option<usize>>,
}

// Intersect the feature axis with the real opposite skin. An angled
// breakout is not a legal second seating plane.
fn thickness(mesh: &Mesh, frame: Frame, id: &str) -> Result<Q> {
    let mut nearest = Q::MAX;
    let mut parallel = false;
    for t in &mesh.triangles {
        let p = t.indices.map(|i| mesh.positions[i as usize]);
        let [a, b, c] = p;
        let n = (b - a).cross(c - a).normalize();
        if n.dot(frame.n) >= ZERO {
            continue;
        }
        let [a2, b2, c2] = p.map(|p| frame.project(p));
        if [a2.perp_dot(b2), b2.perp_dot(c2), c2.perp_dot(a2)]
            .iter()
            .any(|&x| x > (num(1) / num(1000000000000000000u128)))
        {
            continue;
        }
        let d = (frame.p - a).dot(n) / frame.n.dot(n);
        if d > ZERO && d < nearest {
            nearest = d;
            parallel = n.dot(frame.n) < -(num(99999999) / num(100000000));
        }
    }
    if !nearest.is_finite() || !parallel {
        return Err(failure(
            "wall_breakthrough",
            id,
            "through cut requires an intact parallel exit land",
        ));
    }
    Ok(nearest)
}

impl Plan {
    fn land(&mut self, mesh: &Mesh, f: Frame, id: &str) -> Result<usize> {
        let eps = mesh
            .positions
            .iter()
            .map(|p| (*p).abs().max_element())
            .fold(ZERO, Q::max)
            * num(4)
            * (ONE / num(1 << 23));
        for (i, l) in self.lands.iter().enumerate() {
            if l.frame.n.dot(f.n) > (num(99999999) / num(100000000))
                && (l.frame.p - f.p).dot(f.n).abs() <= eps
            {
                return Ok(i);
            }
        }
        let index = self.lands.len();
        let mut edges = BTreeSet::new();
        for (j, t) in mesh.triangles.iter().enumerate() {
            let p = t.indices.map(|i| mesh.positions[i as usize]);
            if p.iter().any(|v| (*v - f.p).dot(f.n).abs() > eps) {
                continue;
            }
            let [a, b, c] = p;
            if (b - a).cross(c - a).normalize().dot(f.n) < (num(99999999) / num(100000000)) {
                continue;
            }
            self.faces[j] = Some(index);
            for k in 0..3 {
                let (a, b) = (t.indices[k], t.indices[(k + 1) % 3]);
                if !edges.remove(&[b, a]) {
                    edges.insert([a, b]);
                }
            }
        }
        if edges.is_empty() {
            return Err(failure(
                "invalid_datum",
                id,
                "datum does not coincide with an outward planar land",
            ));
        }
        self.lands.push(Land {
            frame: f,
            boundary: edges.into_iter().collect(),
            rims: Vec::new(),
        });
        Ok(index)
    }

    pub fn new(mesh: &Mesh, anchors: &mut Anchors, cuts: &[Feature]) -> Result<Self> {
        let mut plan = Plan::default();
        if !cuts.is_empty() {
            plan.faces.resize(mesh.triangles.len(), None);
        }
        for f in cuts {
            check_feature_id(&f.id)?;
            let datum = anchors.get(&f.datum).ok_or_else(|| {
                failure(
                    "missing_anchor",
                    &f.id,
                    format!("unknown datum '{}'", f.datum),
                )
            })?;
            let base = Frame::at(*datum);
            if !f.at.is_finite()
                || !f.twist_deg.is_finite()
                || !f.min_wall.is_finite()
                || f.min_wall < ZERO
            {
                return Err(failure(
                    "invalid_cut",
                    &f.id,
                    "expected finite position, angle and nonnegative min_wall",
                ));
            }
            let n = match f.array {
                None => 1,
                Some(Array::Circular { count, start_deg })
                    if start_deg.is_finite() && f.at != V2::ZERO =>
                {
                    count
                }
                Some(Array::Linear { count, step }) if step.is_finite() && step != V2::ZERO => {
                    count
                }
                _ => {
                    return Err(failure(
                        "invalid_array",
                        &f.id,
                        "expected nonzero pitch or radius and finite phase",
                    ));
                }
            };
            if f.array.is_some() && !(2..=1024).contains(&n) {
                return Err(failure(
                    "invalid_array",
                    &f.id,
                    "expected 2..1024 instances",
                ));
            }
            let entry = plan.land(mesh, base, &f.id)?;
            for i in 0..n {
                let mut q = f.at;
                let mut angle = f.twist_deg.to_radians();
                match f.array {
                    Some(Array::Circular { start_deg, .. }) => {
                        let a = start_deg.to_radians() + TAU * num(i) / num(n);
                        q = V2::from_angle(a).rotate(q);
                        angle += a;
                    }
                    Some(Array::Linear { step, .. }) => q += step * num(i),
                    None => {}
                }
                let frame = base.offset(q, angle);
                let name = if n > 1 {
                    format!("{}.{i:02}", f.id)
                } else {
                    f.id.clone()
                };
                let (depth, exit) = if let Some(depth) = f.tool.depth() {
                    (depth, None)
                } else {
                    let d = thickness(mesh, frame, &name)?;
                    (
                        d,
                        Some(plan.land(mesh, Frame::at(frame.anchor(d, true)), &name)?),
                    )
                };
                let job = f
                    .profile(name.clone(), frame, entry, exit, depth)
                    .map_err(|e| failure(e.code, &name, e.message))?;
                let mut add = |suffix: &str, d, reverse| {
                    let key = format!("{name}.{suffix}");
                    if anchors
                        .insert(key.clone(), frame.anchor(d, reverse))
                        .is_some()
                    {
                        return Err(failure(
                            "duplicate_anchor",
                            &name,
                            format!("duplicate anchor '{key}'"),
                        ));
                    }
                    Ok(())
                };
                add("entry", ZERO, false)?;
                add("center", depth * MID, false)?;
                add("seat", job.seat, false)?;
                if exit.is_some() {
                    add("exit", depth, true)?;
                } else {
                    add("floor", depth, false)?;
                }
                plan.jobs.push(job);
            }
        }
        Ok(plan)
    }
}

impl Feature {
    fn profile(
        &self,
        name: String,
        frame: Frame,
        entry: usize,
        exit: Option<usize>,
        depth: Q,
    ) -> Result<Job> {
        if !matches!(self.tool, Tool::Subtract { .. }) {
            count("cut segments", self.segments, 8)?;
        }
        let a = self.entry_chamfer;
        let b = if exit.is_some() {
            self.exit_chamfer.unwrap_or(self.entry_chamfer)
        } else {
            ZERO
        };
        if !(a >= ZERO && b >= ZERO && a + b < depth && depth.is_finite())
            || (exit.is_none() && self.exit_chamfer.is_some())
        {
            return Err(Error::new(
                "invalid_cut",
                "invalid depth or chamfers, exit_chamfer needs a through cut",
            ));
        }
        let mut stations = Vec::new();
        let mut line = |depth, offset| stations.push(Station { depth, offset });
        let mut seat = if exit.is_some() { ZERO } else { depth };
        match self.tool {
            Tool::Counterbore {
                radius,
                head_radius,
                seat_depth,
                ..
            } => {
                let delta = head_radius - radius;
                seat = seat_depth;
                if !(delta > ZERO && seat > a && seat < depth - b) {
                    return Err(Error::new(
                        "invalid_cut",
                        "counterbore requires head_radius > radius and chamfer < seat_depth < effective depth",
                    ));
                }
                line(ZERO, delta + a);
                if a > ZERO {
                    line(a, delta);
                }
                line(seat, delta);
                line(seat, ZERO);
            }
            Tool::Countersink {
                radius,
                mouth_radius,
                angle_deg,
                ..
            } => {
                let delta = mouth_radius - radius;
                seat = delta / (angle_deg.to_radians() * MID).tan();
                if !(a == ZERO
                    && delta > ZERO
                    && angle_deg > ZERO
                    && angle_deg < num(180)
                    && seat < depth - b)
                {
                    return Err(Error::new(
                        "invalid_cut",
                        "countersink replaces entry_chamfer and must fit its full included angle in the cut",
                    ));
                }
                line(ZERO, delta);
                line(seat, ZERO);
            }
            _ => {
                line(ZERO, a);
                if a > ZERO {
                    line(a, ZERO);
                }
            }
        }
        line(depth - b, ZERO);
        if b > ZERO {
            line(depth, b);
        }
        let samples = match self.tool {
            Tool::Subtract { ref points, .. } => {
                if self.segments != 0 {
                    return Err(Error::new(
                        "invalid_cut",
                        "a polygonal tool uses its own contour, omit segments",
                    ));
                }
                crate::stock::triangulate(points)?;
                let n = points.len();
                let p = |i: usize| points[i % n];
                let samples: Vec<_> = (0..n)
                    .map(|i| {
                        let prev = -(p(i) - p(i + n - 1)).normalize().perp();
                        let next = -(p(i + 1) - p(i)).normalize().perp();
                        // Miter of two offset lines, not a unit shading normal.
                        Sample {
                            point: p(i),
                            normal: (prev + next) / (ONE + prev.dot(next)),
                        }
                    })
                    .collect();
                for d in [a, b].into_iter().filter(|d| *d > ZERO) {
                    let outer: Vec<_> = samples.iter().map(|s| s.point + s.normal * d).collect();
                    if (0..n).any(|i| {
                        !(outer[i].is_finite()
                            && (outer[(i + 1) % n] - outer[i]).dot(p(i + 1) - p(i)) > ZERO)
                    }) {
                        return Err(Error::new("invalid_cut", "chamfer consumes polygon edge"));
                    }
                    crate::fixed::simple_loop(&outer)?;
                }
                samples
            }
            Tool::Pocket {
                size,
                corner_radius,
                ..
            } => rounded(size, corner_radius, self.segments / 4)?,
            Tool::Slot { length, width, .. } => {
                if length <= width {
                    return Err(Error::new("invalid_cut", "slot length must exceed width"));
                }
                rounded(
                    V2::new(length, width),
                    width * crate::fixed::MID,
                    self.segments / 4,
                )?
            }
            Tool::ThroughHole { radius }
            | Tool::Bore { radius, .. }
            | Tool::Counterbore { radius, .. }
            | Tool::Countersink { radius, .. } => {
                positive("hole radius", radius)?;
                circle(radius, self.segments)
            }
        };
        if matches!(self.tool, Tool::Pocket { .. } | Tool::Slot { .. })
            && !self.segments.is_multiple_of(4)
        {
            return Err(Error::new(
                "invalid_cut",
                "pocket and slot segments must be divisible by four",
            ));
        }
        Ok(Job {
            name,
            kind: self.tool.name(),
            frame,
            entry,
            exit,
            samples,
            stations,
            min_wall: self.min_wall,
            seat,
        })
    }
}

fn inside(p: V2, edges: impl Iterator<Item = [V2; 2]>) -> bool {
    let mut odd = false;
    for [a, b] in edges {
        let (a, b) = (a - p, b - p);
        if (a.y > ZERO) != (b.y > ZERO) && a.perp_dot(b) * (b.y - a.y) > ZERO {
            odd = !odd;
        }
    }
    odd
}

fn ring_edges(start: u32, n: u32) -> impl Iterator<Item = [u32; 2]> {
    (0..n).map(move |i| [start + i, start + (i + 1) % n])
}

impl Land {
    fn open(&mut self, mesh: &Mesh, start: u32, n: u32, id: &str) -> Result<()> {
        let p = |i: u32| self.frame.project(mesh.positions[i as usize]);
        let edges = || self.boundary.iter().chain(&self.rims).map(|e| e.map(p));
        let ring = || ring_edges(start, n).map(|e| e.map(p));
        let (min, max) = ring().fold((V2::splat(Q::MAX), V2::splat(-Q::MAX)), |(a, b), [q, _]| {
            (a.min(q), b.max(q))
        });
        if !inside(p(start), edges())
            || edges().any(|[a, b]| {
                a.min(b).x <= max.x
                    && a.min(b).y <= max.y
                    && a.max(b).x >= min.x
                    && a.max(b).y >= min.y
                    && (inside(a, ring())
                        || ring().any(|[x, y]| crate::fixed::intersect(x, y, a, b)))
            })
        {
            return Err(failure(
                "wall_breakthrough",
                id,
                "mouth crosses, covers or misses stock or an earlier opening",
            ));
        }
        self.rims.extend(ring_edges(start, n));
        Ok(())
    }
}

// Constrained Delaunay with odd-even flood filling. Never split a shared
// rim. Interior Steiner vertices improve aspect ratios around small bores.
fn face(
    mesh: &mut Mesh,
    frame: Frame,
    edges: impl Iterator<Item = [u32; 2]>,
    key: u32,
) -> Result<()> {
    let mut ids = Vec::new();
    let mut lookup = BTreeMap::new();
    let constraints: BTreeSet<_> = edges
        .map(|e| {
            e.map(|i| {
                *lookup.entry(i).or_insert_with(|| {
                    ids.push(i);
                    ids.len() - 1
                })
            })
        })
        .collect();
    let mut points = ids
        .iter()
        .map(|&i| frame.project(mesh.positions[i as usize]))
        .collect();
    let faces = crate::planar::refine(&mut points, &constraints, 20)
        .map_err(|e| Error::new("invalid_land", e))?;
    for &p in &points[ids.len()..] {
        ids.push(mesh.positions.len() as u32);
        mesh.positions.push(frame.point(p, ZERO));
    }
    for t in faces {
        let index = t.map(|i| ids[i]);
        mesh.mapped(
            index,
            [frame.n; 3],
            key,
            index.map(|i| frame.project(mesh.positions[i as usize])),
        );
    }
    Ok(())
}

fn project_cap(mesh: &mut Mesh, start: usize, sign: Q) {
    for (tri, chart) in mesh.triangles[start..]
        .iter()
        .zip(&mut mesh.charts[start..])
    {
        *chart = (
            u32::from(sign > ZERO),
            tri.indices.map(|i| {
                let p = mesh.positions[i as usize];
                V2::new(p.x, p.z)
            }),
        );
    }
}

pub fn cap(mesh: &mut Mesh, first: u32, n: u32, y: Q, sign: Q) -> Result<()> {
    let start = mesh.triangles.len();
    let f = Frame::at(Anchor {
        origin: (V3::Y * y),
        normal: (V3::Y * sign),
        tangent: V3::X,
    });
    face(mesh, f, ring_edges(first, n), 0)?;
    project_cap(mesh, start, sign);
    Ok(())
}

#[derive(Default)]
pub struct Machining {
    pub report: Value,
    // Required and measured thicknesses by feature. Subsequent booleans
    // must never read back rounded report fields to decide acceptance.
    pub walls: Vec<(Q, Q)>,
    sections: BTreeMap<String, Section>,
}

struct Section {
    near: Q,
    far: Q,
    depth: Q,
    blind: bool,
    // Inward-facing support planes of the actual tessellated bore.
    planes: Vec<(V3, V3)>,
    origin: V3,
    axis: V3,
}

impl Job {
    fn cut(
        &self,
        mesh: &mut Mesh,
        lands: &mut [Land],
        key: &mut u32,
        world: Affine,
        sections: &mut BTreeMap<String, Section>,
    ) -> Result<()> {
        let n = self.samples.len() as u32;
        let mut perimeter = vec![ZERO];
        for i in 0..n {
            let length = self.samples[i as usize]
                .point
                .distance(self.samples[((i + 1) % n) as usize].point);
            perimeter.push(*perimeter.last().unwrap() + length);
        }
        let pitch = perimeter[n as usize] / num(n);
        let polygon = self.kind == "subtract";
        // Balance distortion across a stepped bore at the geometric mean
        // circumference. Polygon mitres get a developed chart per edge.
        let scale = if matches!(
            self.kind,
            "bore" | "through_hole" | "counterbore" | "countersink"
        ) {
            let increase = self.stations.iter().map(|s| s.offset).fold(ZERO, Q::max);
            (ONE + increase / self.samples[0].point.length()).sqrt()
        } else {
            ONE
        };
        let ring = |mesh: &mut Mesh, s: Station| {
            let start = mesh.positions.len() as u32;
            mesh.positions.extend(
                self.samples
                    .iter()
                    .map(|v| self.frame.point(v.point + v.normal * s.offset, s.depth)),
            );
            start
        };
        let mut prev = ring(mesh, self.stations[0]);
        lands[self.entry].open(mesh, prev, n, &self.name)?;
        let mut v = ZERO;
        for band in self.stations.windows(2) {
            let [a, b] = [band[0], band[1]];
            let dr = b.offset - a.offset;
            let dz = b.depth - a.depth;
            let length = dz.hypot(dr);
            let steps = (length / (pitch * num(5))).ceil();
            if !steps.is_finite() || steps <= ZERO || steps > num(4096) {
                return Err(failure(
                    "invalid_cut",
                    &self.name,
                    "aspect ratio exceeds 4096 bands",
                ));
            }
            let steps = steps.int() as u32;
            let first = prev;
            for step in 1..=steps {
                let fraction = num(step) / num(steps);
                let next = ring(
                    mesh,
                    Station {
                        depth: a.depth + dz * fraction,
                        offset: a.offset + dr * fraction,
                    },
                );
                let w = v + length / num(steps);
                for i in 0..n {
                    let j = (i + 1) % n;
                    let ids = [prev + i, prev + j, next + j, next + i];
                    let ns = [i, j, j, i].map(|idx| {
                        let t = if polygon {
                            -(self.samples[j as usize].point - self.samples[i as usize].point)
                                .normalize()
                                .perp()
                        } else {
                            self.samples[idx as usize].normal
                        };
                        let normal = self.frame.x * t.x + self.frame.y * t.y;
                        (-dz * normal - dr * self.frame.n) / length
                    });
                    let uv = if polygon {
                        let origin = self.samples[i as usize].point;
                        let dir = (self.samples[j as usize].point - origin).normalize();
                        let hi = a.offset + dr * fraction;
                        let lo = hi - dr / num(steps);
                        [(i, lo, v), (j, lo, v), (j, hi, w), (i, hi, w)].map(|(k, s, t)| {
                            let sample = self.samples[k as usize];
                            let q = sample.point + sample.normal * s - origin;
                            V2::new(q.dot(dir), t)
                        })
                    } else {
                        [(i, v), (i + 1, v), (i + 1, w), (i, w)]
                            .map(|(k, t)| V2::new(perimeter[k as usize] * scale, t))
                    };
                    for tri in [[0, 1, 2], [0, 2, 3]] {
                        mesh.mapped(
                            tri.map(|k| ids[k]),
                            tri.map(|k| ns[k]),
                            *key + if polygon { i } else { 0 },
                            tri.map(|k| uv[k]),
                        );
                        mesh.triangles.last_mut().unwrap().machined = dr != ZERO && dz != ZERO;
                    }
                }
                prev = next;
                v = w;
            }
            if dr == ZERO && !polygon {
                let point = |i: u32| world.transform_point3(mesh.positions[i as usize]);
                let origin = world.transform_point3(self.frame.p);
                let axial = world.transform_vector3(-self.frame.n);
                let axis = (world.basis.inverse().transpose() * -self.frame.n).normalize();
                let scale = axis.dot(axial);
                let planes = ring_edges(first, n)
                    .map(|[i, j]| {
                        let p = point(i);
                        let normal = (point(j) - p).cross(axial).normalize()
                            * world.basis.determinant().signum();
                        (p, normal)
                    })
                    .collect();
                let name = if a.offset == ZERO {
                    self.name.clone()
                } else {
                    format!("{}.head", self.name)
                };
                if sections
                    .insert(
                        name.clone(),
                        Section {
                            near: a.depth * scale,
                            far: b.depth * scale,
                            depth: self.stations.last().unwrap().depth * scale,
                            blind: self.exit.is_none(),
                            planes,
                            origin,
                            axis,
                        },
                    )
                    .is_some()
                {
                    return Err(failure("duplicate_feature", &name, "repeated section ID"));
                }
            }
        }
        *key += if polygon { n } else { 1 };
        if let Some(exit) = self.exit {
            lands[exit].open(mesh, prev, n, &self.name)?;
        } else {
            let frame = Frame::at(
                self.frame
                    .anchor(self.stations.last().unwrap().depth, false),
            );
            face(mesh, frame, ring_edges(prev, n), *key)?;
            *key += 1;
        }
        Ok(())
    }
}

// A large unbroken stock edge would force a long, flat CDT face beside
// the nearest cut. Split by edge identity, also on the adjoining bevel,
// so neither the original surface nor a second land can get a T-junction.
fn condition_edges(mesh: &mut Mesh, lands: &mut [Land], kept: usize) -> Result<()> {
    let (lo, hi) = mesh
        .positions
        .iter()
        .copied()
        .fold((V3::splat(Q::MAX), V3::splat(-Q::MAX)), |(a, b), p| {
            (a.min(p), b.max(p))
        });
    let limit = (hi - lo).max_element() / num(20);
    let mut shared = BTreeMap::new();
    let mut midpoint = |pos: &mut Vec<V3>, a: u32, b: u32| -> Result<u32> {
        let x = pos[a as usize];
        let y = pos[b as usize];
        let p = (x + y) * MID;
        if p == x || p == y {
            return Err(Error::new(
                "sliver",
                format!("no representable midpoint on stock edge {a}..{b}"),
            ));
        }
        Ok(*shared.entry((a.min(b), a.max(b))).or_insert_with(|| {
            let id = pos.len() as u32;
            pos.push(p);
            id
        }))
    };
    let mut stack: Vec<_> = (0..kept).collect();
    while let Some(index) = stack.pop() {
        let t = &mesh.triangles[index];
        let length = |k: usize| {
            mesh.positions[t.indices[k] as usize]
                .distance_squared(mesh.positions[t.indices[(k + 1) % 3] as usize])
        };
        let k = (0..3).max_by(|&a, &b| length(a).cmp(&length(b))).unwrap();
        if length(k) <= limit * limit {
            continue;
        }
        let [i, j, l] = [k, (k + 1) % 3, (k + 2) % 3];
        let [a, b, c] = [i, j, l].map(|i| t.indices[i]);
        let m = midpoint(&mut mesh.positions, a, b)?;
        let [na, nb, nc] = [i, j, l].map(|i| t.normals[i]);
        let nm = (na + nb).normalize();
        let (key, chart) = mesh.charts[index];
        let [u, v, w] = [i, j, l].map(|i| chart[i]);
        let mid = (u + v) * MID;
        let machined = t.machined;
        let panel = t.panel;
        mesh.triangles[index] = crate::mesh::Triangle {
            indices: [a, m, c],
            normals: [na, nm, nc],
            machined,
            panel,
            feature: 0,
        };
        mesh.charts[index] = (key, [u, mid, w]);
        stack.extend([index, mesh.triangles.len()]);
        mesh.mapped([m, b, c], [nm, nb, nc], key, [mid, v, w]);
        let child = mesh.triangles.last_mut().unwrap();
        child.machined = machined;
        child.panel = panel;
    }
    for land in lands {
        let mut edges = std::mem::take(&mut land.boundary);
        while let Some([a, b]) = edges.pop() {
            if mesh.positions[a as usize].distance_squared(mesh.positions[b as usize])
                <= limit * limit
            {
                land.boundary.push([a, b]);
            } else {
                let m = midpoint(&mut mesh.positions, a, b)?;
                edges.extend([[a, m], [m, b]]);
            }
        }
    }
    Ok(())
}

impl Plan {
    pub fn subtract(mut self, mesh: &mut Mesh, shape: &Shape, world: Affine) -> Result<Machining> {
        if self.jobs.is_empty() {
            return Ok(Machining::default());
        }
        let mut result = Machining::default();
        mesh.project_charts(shape);
        let mut key = mesh.charts.iter().map(|c| c.0).max().unwrap() + 1;
        let original = mesh.triangles.len();
        let mut ranges = Vec::new();
        for j in &self.jobs {
            let start = mesh.triangles.len();
            j.cut(mesh, &mut self.lands, &mut key, world, &mut result.sections)
                .map_err(|mut e| {
                    e.message = format!("{}: {}", j.name, e.message);
                    e
                })?;
            for face in &mut mesh.triangles[start..] {
                face.feature = 1 + ranges.len() as u32;
            }
            ranges.push(start..mesh.triangles.len());
        }

        let vertices: Vec<_> = mesh
            .positions
            .iter()
            .map(|&p| world.transform_point3(p))
            .collect();
        let parity = world.basis.determinant().signum();
        let patches: Vec<_> = ranges
            .iter()
            .map(|r| {
                Solid::surface(
                    &vertices,
                    mesh.triangles[r.clone()].iter().enumerate(),
                    parity,
                )
            })
            .collect();
        let mut reports = Vec::new();
        let mut min = Q::MAX;
        let mut external = BTreeMap::new();
        for (i, job) in self.jobs.iter().enumerate() {
            let stock = external.entry((job.entry, job.exit)).or_insert_with(|| {
                Solid::surface(
                    &vertices,
                    mesh.triangles[..original]
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| {
                            self.faces[*k]
                                .is_none_or(|plane| plane != job.entry && Some(plane) != job.exit)
                        }),
                    parity,
                )
            });
            let mut wall = patches[i].separation(stock, crate::fixed::Q::MAX);
            let mut against = "stock";
            for (k, other) in patches.iter().enumerate() {
                if k != i {
                    let d = patches[i].separation(other, wall);
                    if d < wall {
                        wall = d;
                        against = &self.jobs[k].name;
                    }
                }
            }
            if wall <= crate::fixed::ZERO || wall < job.min_wall {
                return Err(Error::new(if wall<=crate::fixed::ZERO {"wall_breakthrough"} else {"thin_wall"},
                    format!("'{}' to '{against}' leaves {wall} m, requested {} m",job.name,job.min_wall))
                    .details(json!({"feature":job.name,"against":against,"remaining_wall":wall,"min_wall":job.min_wall})));
            }
            min = min.min(wall);
            result.walls.push((job.min_wall, wall));
            reports.push(
                json!({"id":job.name,"tool":job.kind,"through":job.exit.is_some(),
                "depth":job.stations.last().unwrap().depth,"seat_depth":job.seat,
                "min_wall":job.min_wall,"remaining_wall":wall,"against":against}),
            );
        }

        // Keep the original curved bands, remove the old planar triangles and
        // unused pole vertices. Compact by index, never by positional welding.
        let keep = |i: usize| i >= original || self.faces[i].is_none();
        let mut i = 0;
        mesh.triangles.retain(|_| {
            let yes = keep(i);
            i += 1;
            yes
        });
        i = 0;
        mesh.charts.retain(|_| {
            let yes = keep(i);
            i += 1;
            yes
        });
        let kept = self.faces.iter().filter(|s| s.is_none()).count();
        let plate = matches!(
            shape,
            Shape::Box { bevel: Some(_), .. } | Shape::Extrude { bevel: Some(_), .. }
        );
        if !plate {
            condition_edges(mesh, &mut self.lands, kept)?;
        }
        for land in self.lands {
            let start = mesh.triangles.len();
            face(
                mesh,
                land.frame,
                land.boundary.into_iter().chain(land.rims),
                key,
            )?;
            if plate && land.frame.n.y.abs() > (num(999999) / num(1000000)) {
                project_cap(mesh, start, land.frame.n.y);
            } else if land.frame.n.y.abs() > (num(999999) / num(1000000))
                && matches!(
                    shape,
                    Shape::Cylinder { wall: Some(_), .. } | Shape::Lathe { .. }
                )
            {
                key += crate::uv::annular_land(mesh, start, key);
            } else {
                key += 1;
            }
        }
        let mut remap = vec![u32::MAX; mesh.positions.len()];
        let mut positions = Vec::new();
        for t in &mut mesh.triangles {
            for k in &mut t.indices {
                let id = &mut remap[*k as usize];
                if *id == u32::MAX {
                    *id = positions.len() as u32;
                    positions.push(mesh.positions[*k as usize]);
                }
                *k = *id;
            }
        }
        mesh.positions = positions;
        result.report = json!({"minimum_wall":min,"features":reports});
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fit {
    pub part: String,
    feature: String,
    pub shaft: String,
    min_clearance: Q,
    max_clearance: Option<Q>,
    min_engagement: Q,
}

pub fn fits(parts: &[Part], checks: &[Fit]) -> Result<Vec<Value>> {
    let lookup = |id: &str| {
        parts
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::new("missing_part", "unknown part in fit check").part(id))
    };
    let mut reports = Vec::new();
    for f in checks {
        let part = lookup(&f.part)?;
        let shaft = lookup(&f.shaft)?;
        let b = part.machining.sections.get(&f.feature).ok_or_else(|| {
            failure(
                "missing_feature",
                &f.feature,
                "no constant-section bore with this name",
            )
            .part(&f.part)
        })?;
        if f.part == f.shaft
            || !(f.min_engagement > ZERO && f.min_clearance >= ZERO)
            || f.max_clearance.is_some_and(|m| m < f.min_clearance)
        {
            return Err(failure("invalid_fit",&f.feature,"expected distinct parts, positive engagement and ordered nonnegative clearance limits").part(&f.part));
        }
        // Extreme distances to the bore's support planes occur at clipped
        // triangle vertices. Include edge/plane intersections for long pins
        // whose original end vertices both lie outside the material.
        // Each constant-radius section is OPEN at its end planes. A flange
        // exactly resting on a seat belongs to the larger counterbore, while
        // its shank enters the narrower bore. Classify coplanarity at the
        // precision of the two transformed source meshes.
        let eps = TWO * (ONE / num(1 << 23)) * (b.origin.abs().max_element() + b.far);
        let vertices: Vec<_> = shaft
            .positions()
            .map(|v| {
                let p = v;
                let depth = (p - b.origin).dot(b.axis);
                let side = if (depth - b.near).abs() <= eps {
                    b.near
                } else if (depth - b.far).abs() <= eps {
                    b.far
                } else {
                    depth
                };
                (p, side)
            })
            .collect();
        let mut clearance = Q::MAX;
        let mut witness = V3::ZERO;
        let mut consider = |p: V3| {
            for &(q, n) in &b.planes {
                let d = (p - q).dot(n);
                if d < clearance {
                    clearance = d;
                    witness = p;
                }
            }
        };
        let mut lo = Q::MAX;
        let mut hi = -Q::MAX;
        for &(p, s) in &vertices {
            if s > b.near && s < b.far {
                consider(p);
            }
            lo = lo.min(s);
            hi = hi.max(s);
        }
        let engagement = hi.min(b.far) - lo.max(b.near);
        if engagement < f.min_engagement {
            return Err(failure("short_engagement",&f.feature,
                format!("'{}' inserted {} m, expected at least {} m",f.shaft,engagement.max(ZERO),f.min_engagement))
                .part(&f.part).details(json!({"feature":f.feature,"shaft":f.shaft,"engagement":engagement.max(ZERO),"min_engagement":f.min_engagement})));
        }
        for t in &shaft.mesh.triangles {
            for k in 0..3 {
                let i = t.indices[k];
                let j = t.indices[(k + 1) % 3];
                if i < j {
                    let (p, s) = vertices[i as usize];
                    let (q, h) = vertices[j as usize];
                    for (target, sign) in [(b.near, ONE), (b.far, -ONE)] {
                        if ((s - target) * sign > ZERO) != ((h - target) * sign > ZERO) {
                            consider(p.lerp(q, (target - s) / (h - s)));
                        }
                    }
                }
            }
        }
        let mut report = json!({"part":f.part,"feature":f.feature,"shaft":f.shaft,"min_clearance":f.min_clearance,
            "max_clearance":f.max_clearance,"radial_clearance":clearance,"witness":witness,
            "min_engagement":f.min_engagement,"engagement":engagement});
        if b.blind {
            report["bottom_clearance"] = json!(b.depth - hi);
            if hi > b.depth + (num(1) / num(100000000u128)) {
                return Err(failure(
                    "bottom_interference",
                    &f.feature,
                    format!(
                        "'{}' extends past blind floor by {} m",
                        f.shaft,
                        hi - b.depth
                    ),
                )
                .part(&f.part)
                .details(report));
            }
        }
        if clearance < f.min_clearance || f.max_clearance.is_some_and(|m| clearance > m) {
            return Err(failure(
                "insertion_clearance",
                &f.feature,
                format!("'{}' radial clearance {clearance} m", f.shaft),
            )
            .part(&f.part)
            .details(report));
        }
        reports.push(report);
    }
    Ok(reports)
}
