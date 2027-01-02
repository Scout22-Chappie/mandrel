//! Circular blends on a 3D polyline. Transport the same cross section by
//! the minimal rotation at each turn. No world-up resets at vertical runs.
use crate::fixed::*;
use crate::{
    assembly::Anchor,
    error::{Error, Result},
    mesh::{Mesh, count},
    parametric::{Axis, cubic, exceeds, probes, split},
};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Knot {
    at: V3,
    #[serde(default)]
    fillet: Q,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Section {
    Circle {
        radius: Q,
        segments: u32,
        wall: Option<Q>,
    },
    Rounded {
        size: V2,
        radius: Q,
        segments: u32,
    },
}

#[derive(Clone, Copy)]
pub struct Sample<P = V2> {
    pub point: P,
    pub normal: P,
}

fn positive(name: &str, x: Q) -> Result<()> {
    if x <= ZERO {
        return Err(Error::new(
            "invalid_dimension",
            format!("{name} must be positive"),
        ));
    }
    Ok(())
}

pub fn circle(radius: Q, n: u32) -> Vec<Sample> {
    (0..n)
        .map(|k| {
            let normal = V2::from_angle(TAU * q(k) / q(n));
            Sample {
                point: normal * radius,
                normal,
            }
        })
        .collect()
}

// Circle, racetrack and end-milled rectangle are offsets of a point,
// a line and a rectangle. Sample straight runs too so fine radii don't
// leave the adjacent bevel with a single strip of needle-like triangles.
pub fn rounded(size: V2, radius: Q, steps: u32) -> Result<Vec<Sample>> {
    positive("corner radius", radius)?;
    count("corner segments", steps, 1)?;
    if !size.is_finite() || size.min_element() < TWO * radius {
        return Err(Error::new(
            "invalid_section",
            "both dimensions must fit the tool diameter",
        ));
    }
    let r = radius;
    let flat = size * MID - V2::splat(r);
    let corners = [
        flat,
        V2::new(-flat.x, flat.y),
        -flat,
        V2::new(flat.x, -flat.y),
    ];
    let axes = [V2::X, V2::Y, -V2::X, -V2::Y];
    let mut out = Vec::new();
    for i in 0..4 {
        let a = corners[i];
        let b = corners[(i + 1) % 4];
        for k in 0..steps {
            let normal = axes[i].rotate(V2::from_angle(RIGHT * q(k) / q(steps)));
            out.push(Sample {
                point: a + r * normal,
                normal,
            });
        }
        let n = (a.distance(b) / (r * q(4) / q(steps))).ceil().int();
        if !(0..=4096).contains(&n) {
            return Err(Error::new(
                "invalid_section",
                "straight run exceeds 4096 samples",
            ));
        }
        let n = n as u32;
        let normal = axes[(i + 1) % 4];
        for k in 0..n {
            out.push(Sample {
                point: a.lerp(b, q(k) / q(n)) + r * normal,
                normal,
            });
        }
    }
    Ok(out)
}

fn direction(a: &Knot, b: &Knot) -> V3 {
    (b.at - a.at).normalize()
}

fn turn(a: V3, b: V3) -> (V3, Q) {
    let c = a.cross(b);
    (c.normalize(), c.length().atan2(a.dot(b)))
}

#[derive(Clone, Copy)]
struct Frame {
    p: V3,
    dir: V3,
    x: V3,
}
impl Frame {
    fn helix(center: V3, axis: V3, radial: V3, radius: Q, pitch: Q) -> Self {
        Self {
            p: center + radial * radius,
            dir: (axis.cross(radial) * (TAU * radius) + axis * pitch).normalize(),
            x: radial,
        }
    }

    fn vector(&self, q: V2) -> V3 {
        self.x * q.x + self.dir.cross(self.x) * q.y
    }
}

fn transport(path: &[Knot], up: V3, segments: u32, extent: Q) -> Result<Vec<Frame>> {
    count("bend_segments", segments, 2)?;
    let n = path.len();
    if !(2..=1024).contains(&n)
        || path[0].fillet != ZERO
        || path[n - 1].fillet != ZERO
        || path.iter().any(|k| !k.at.is_finite())
        || path.windows(2).any(|w| w[0].at == w[1].at)
    {
        return Err(Error::new(
            "invalid_path",
            "expected 2..1024 finite distinct successive points, no fillet at ends",
        ));
    }
    let mut dir = direction(&path[0], &path[1]);
    if !up.is_normalized() || dir.dot(up).abs() > (q(1) / q(100000u128)) {
        return Err(Error::new(
            "invalid_frame",
            "up must be a unit tangent in the first section plane",
        ));
    }
    let mut x = dir.cross(up).cross(dir).normalize();
    let mut frames = vec![Frame {
        p: path[0].at,
        dir,
        x,
    }];
    let mut trim = ZERO;
    for i in 1..n {
        let p = path[i].at;
        let length = p.distance(path[i - 1].at);
        if i + 1 == n {
            if length <= trim {
                return Err(Error::new(
                    "invalid_bend",
                    format!("fillet consumes last run at {i}"),
                ));
            }
            frames.push(Frame { p, dir, x });
            break;
        }
        let next = direction(&path[i], &path[i + 1]);
        let (axis, angle) = turn(dir, next);
        let r = path[i].fillet;
        let offset = r * (angle * MID).tan();
        if !axis.is_finite() || !r.is_finite() || r <= extent || (offset + trim) >= length {
            return Err(Error::new(
                "invalid_bend",
                format!(
                    "path[{i}]: non-collinear turn, fillet > {extent} and positive straight run required"
                ),
            ));
        }
        let a = p - dir * offset;
        let center = a + axis.cross(dir) * r;
        for k in 0..=segments {
            let rotation = angle * q(k) / q(segments);
            frames.push(Frame {
                p: center + (a - center).rotate(axis, rotation),
                dir: dir.rotate(axis, rotation),
                x: x.rotate(axis, rotation),
            });
        }
        x = frames.last().unwrap().x;
        dir = next;
        trim = offset;
    }
    Ok(frames)
}

fn samples(section: &Section) -> Result<(Vec<Sample>, Option<Q>)> {
    Ok(match *section {
        Section::Circle {
            radius,
            segments,
            wall,
        } => {
            positive("radius", radius)?;
            count("segments", segments, 3)?;
            if let Some(w) = wall {
                positive("wall", w)?;
                if w >= radius {
                    return Err(Error::new(
                        "invalid_section",
                        "tube wall must be less than radius",
                    ));
                }
            }
            (
                circle(radius, segments),
                wall.map(|w| (radius - w) / radius),
            )
        }
        Section::Rounded {
            size,
            radius,
            segments,
        } => (rounded(size, radius, segments)?, None),
    })
}

pub fn build(path: &[Knot], up: V3, section: &Section, segments: u32) -> Result<Mesh> {
    let (profile, inner) = samples(section)?;
    let extent = profile.iter().map(|p| p.point.length()).fold(ZERO, Q::max);
    let frames = transport(path, up, segments, extent)?;
    skin(&frames, &profile, inner, extent)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generalized {
    control: Vec<V3>,
    #[serde(default = "cubic")]
    degree: usize,
    knots: Option<Vec<Q>>,
    weights: Option<Vec<Q>>,
    scale: Option<Vec<V2>>,
    twist_deg: Option<Vec<Q>>,
    section: Section,
    up: V3,
    tolerance: Q,
}

#[derive(Clone, Copy)]
struct Station {
    p: V3,
    dir: V3,
    law: V3,
}

impl Generalized {
    fn at(&self, axis: &Axis<'_>, law: &[V3], t: Q) -> Result<Station> {
        let (mut h, mut d, mut l) = (V4::ZERO, V4::ZERO, V3::ZERO);
        for (i, b, db) in axis.basis(t).terms() {
            let w = self.weights.as_ref().map_or(ONE, |weights| weights[i]);
            let p = self.control[i].extend(ONE);
            h += p * (w * b);
            d += p * (w * db);
            l += law[i] * (w * b);
        }
        let p = h.truncate() / h.w;
        let law = l / h.w;
        let tangent = (d.truncate() - p * d.w) / h.w;
        if h.w <= ZERO
            || !p.is_finite()
            || !tangent.is_finite()
            || !law.is_finite()
            || law.truncate().min_element() <= ZERO
        {
            return Err(Error::new(
                "precision_unverified",
                format!("invalid rational projection at {t}"),
            ));
        }
        let dir = tangent
            .try_normalize()
            .ok_or_else(|| Error::new("invalid_path", format!("cusp at {t}")))?;
        Ok(Station { p, dir, law })
    }

    pub fn build(&self) -> Result<Mesh> {
        let n = self.control.len();
        let axis = Axis::new(n, self.degree, self.knots.as_deref())?;
        if self
            .weights
            .as_ref()
            .is_some_and(|ws| ws.len() != n || ws.iter().any(|&x| x <= ZERO))
        {
            return Err(Error::new(
                "invalid_weights",
                "expected one positive weight per sweep control",
            ));
        }
        if self.tolerance <= ZERO
            || self
                .scale
                .as_ref()
                .is_some_and(|s| s.len() != n || s.iter().any(|v| v.min_element() <= ZERO))
            || self
                .twist_deg
                .as_ref()
                .is_some_and(|d| d.len() != n || d.iter().any(|x| !x.is_finite()))
            || self.control.iter().any(|v| !v.is_finite())
        {
            return Err(Error::new(
                "invalid_sweep",
                "need positive tolerance and finite control, positive scale and twist_deg for each station",
            ));
        }
        let (profile, inner) = samples(&self.section)?;
        let extent = profile.iter().map(|p| p.point.length()).fold(ZERO, Q::max);
        let law: Vec<_> = (0..n)
            .map(|i| {
                let scale = self.scale.as_ref().map_or(V2::splat(ONE), |s| s[i]);
                let angle = self.twist_deg.as_ref().map_or(ZERO, |d| d[i].to_radians());
                scale.extend(angle)
            })
            .collect();
        let radius = extent
            * law
                .iter()
                .map(|v| v.truncate().max_element())
                .fold(ZERO, Q::max);
        let at = |t| self.at(&axis, &law, t);
        let mut knots = axis.breaks();
        let mut frames = Vec::with_capacity(knots.len());
        let mut factors = Vec::with_capacity(knots.len());
        let mut a = at(knots[0])?;
        if !self.up.is_normalized() || self.up.dot(a.dir).abs() > ONE / q(100000) {
            return Err(Error::new(
                "invalid_frame",
                "up must be unit and perpendicular to the first tangent",
            ));
        }
        let mut x = a.dir.cross(self.up).cross(a.dir).normalize();
        let mut i = 0;
        loop {
            frames.push(Frame {
                p: a.p,
                dir: a.dir,
                x: x.rotate(a.dir, a.law.z),
            });
            factors.push(a.law.truncate());
            if i + 1 == knots.len() {
                break;
            }
            let mut b = at(knots[i + 1])?;
            'refine: loop {
                let delta = (b.law.z - a.law.z).abs();
                for (j, t) in probes(knots[i], knots[i + 1])?.into_iter().enumerate() {
                    let f = q(j + 1) / q(4);
                    let probe = at(t)?;
                    let k = (probe.law - a.law.lerp(b.law, f)).abs();
                    // Include nonlinear frame rotation: a straight centreline
                    // chord alone says nothing about the outside of a bend.
                    let turn = probe.dir.distance(a.dir.lerp(b.dir, f));
                    let error = probe.p.distance(a.p.lerp(b.p, f))
                        + extent * k.truncate().length()
                        + radius * (turn + k.z + delta * delta / q(8));
                    if exceeds(error, self.tolerance)? {
                        split(&mut knots, i, self.tolerance)?;
                        b = at(knots[i + 1])?;
                        continue 'refine;
                    }
                }
                break;
            }
            if b.dir.dot(a.dir) < -q(999999) / q(1000000) {
                return Err(Error::new("invalid_path", "reversal in spline"));
            }
            x = b
                .dir
                .cross(x.transport(a.dir, b.dir))
                .cross(b.dir)
                .normalize();
            a = b;
            i += 1;
        }
        let mut mesh = skin_scaled(&frames, &profile, inner, extent, Some(&factors))?;
        mesh.strips.clear();
        Ok(mesh)
    }
}

// Free helical stock: the section's X axis stays radial. Unlike a seated
// spring, the section may be hollow or noncircular and its caps are ports.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Helix {
    #[serde(default)]
    origin: V3,
    axis: V3,
    up: V3,
    radius: Q,
    pitch: Q,
    turns: Q,
    #[serde(default)]
    phase_deg: Q,
    section: Section,
    tolerance: Q,
}

impl Helix {
    pub fn build(&self) -> Result<Mesh> {
        let (profile, inner) = samples(&self.section)?;
        let extent = profile.iter().map(|p| p.point.length()).fold(ZERO, Q::max);
        let turns = self.turns.abs();
        if !self.origin.is_finite()
            || !self.phase_deg.is_finite()
            || !self.axis.is_normalized()
            || !self.up.is_normalized()
            || self.up.dot(self.axis).abs() > ONE / q(100000)
            || self.radius <= extent
            || self.pitch <= ZERO
            || turns <= ZERO
            || turns > q(256)
            || self.tolerance <= ZERO
        {
            return Err(Error::new(
                "invalid_helix",
                "need orthonormal axis/up, radius larger than section, positive pitch and tolerance, 0 < |turns| <= 256",
            ));
        }
        let axis = self.axis.normalize();
        let radial = axis.cross(self.up).cross(axis).normalize();
        // Every longitudinal trace has linear axial rise and radius bounded
        // by R + extent. Bound its sagitta, including the outermost rail.
        let sagitta = |n: u32| (self.radius + extent) * (ONE - (PI * turns / q(n)).cos());
        let mut lo = (turns * q(12)).ceil().int() as u32;
        let per_ring = profile.len() * if inner.is_some() { 2 } else { 1 };
        let max_steps = (524288 / per_ring - 1) as u32;
        let mut hi = ((turns * q(512)).ceil().int() as u32).min(max_steps);
        if lo > hi || exceeds(sagitta(hi), self.tolerance)? {
            return Err(Error::new(
                "tessellation_limit",
                format!(
                    "helix tolerance {} exceeds 512 steps per turn or 524288 section vertices",
                    self.tolerance
                ),
            ));
        }
        while lo < hi {
            let mid = (lo + hi) / 2;
            if exceeds(sagitta(mid), self.tolerance)? {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let sign = self.turns.signum();
        let phase = self.phase_deg.to_radians();
        let mut frames = Vec::with_capacity(lo as usize + 1);
        for i in 0..=lo {
            let u = turns * q(i) / q(lo);
            let x = radial.rotate(axis, phase + sign * TAU * u);
            let center = self.origin + axis * (self.pitch * u);
            let frame = Frame::helix(center, axis * sign, x, self.radius, self.pitch * sign);
            if !frame.p.is_finite() || !frame.dir.is_normalized() {
                return Err(Error::new(
                    "precision_unverified",
                    "helix exceeds fixed-point range",
                ));
            }
            frames.push(frame);
        }
        skin(&frames, &profile, inner, extent)
    }
}

fn skin(frames: &[Frame], profile: &[Sample], inner: Option<Q>, extent: Q) -> Result<Mesh> {
    skin_scaled(frames, profile, inner, extent, None)
}

fn skin_scaled(
    frames: &[Frame],
    profile: &[Sample],
    inner: Option<Q>,
    extent: Q,
    scales: Option<&[V2]>,
) -> Result<Mesh> {
    let port = |f: &Frame, sign: Q| Anchor {
        origin: f.p,
        normal: (f.dir * sign),
        tangent: f.x,
    };
    let mut world = vec![];
    let mut mesh = Mesh {
        ports: Some([port(&frames[0], -ONE), port(frames.last().unwrap(), ONE)]),
        ..Mesh::default()
    };
    let n = profile.len();
    let mut u = vec![ZERO];
    for i in 0..n {
        u.push(u[i] + profile[i].point.distance(profile[(i + 1) % n].point));
    }
    let rows = frames.len();
    let mut key = 2;
    let mut ends = Vec::new();
    for (layer, factor) in std::iter::once(ONE).chain(inner).enumerate() {
        let start = world.len();
        for (i, frame) in frames.iter().enumerate() {
            let size = scales.map_or(V2::splat(ONE), |v| v[i]);
            world.extend(
                profile
                    .iter()
                    .map(|s| frame.p + frame.vector(s.point * factor * size)),
            );
        }
        let mut v = ZERO;
        let mut offset = ZERO;
        let perimeter = u[n] * factor;
        mesh.strips.push((offset, perimeter));
        for (row, pair) in frames.windows(2).enumerate() {
            let step = pair[0].p.distance(pair[1].p);
            if v > ZERO && v + step > extent * q(18) {
                key += 1;
                offset += v;
                mesh.strips.push((offset, perimeter));
                v = ZERO;
            }
            for i in 0..n {
                let j = (i + 1) % n;
                let index = |r: usize, k: usize| (start + (row + r) * n + k) as u32;
                let indices = [index(0, i), index(0, j), index(1, j), index(1, i)];
                let ns = [(0, i), (0, j), (1, j), (1, i)].map(|(r, k)| match scales {
                    None => pair[r].vector(profile[k].normal),
                    Some(s) => {
                        let j = row + r;
                        let tangent = pair[r].vector(profile[k].normal.perp() * s[j]);
                        let at = |i: usize| world[start + i * n + k];
                        let along = at((j + 1).min(rows - 1)) - at(j.saturating_sub(1));
                        tangent.cross(along).normalize()
                    }
                });
                let uv = [(i, v), (i + 1, v), (i + 1, v + step), (i, v + step)]
                    .map(|(k, z)| V2::new(u[k] * factor, z));
                for mut t in [[0, 1, 2], [0, 2, 3]] {
                    if layer == 1 {
                        t.swap(1, 2);
                    }
                    mesh.mapped(
                        t.map(|k| indices[k]),
                        t.map(|k| if layer == 0 { ns[k] } else { -ns[k] }),
                        key,
                        t.map(|k| uv[k]),
                    );
                }
            }
            v += step;
            ends.push(mesh.triangles.len());
        }
        key += 1;
    }
    for (k, row) in [0, rows - 1].into_iter().enumerate() {
        let normal = frames[row].dir * if k == 0 { -ONE } else { ONE };
        let center = world.len();
        if inner.is_none() {
            world.push(frames[row].p);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let outer = row * n;
            let mut cap = |mut ids: [usize; 3]| {
                if k == 0 {
                    ids.swap(1, 2);
                }
                let uv = ids.map(|id| {
                    if id == center {
                        V2::ZERO
                    } else {
                        let f = if id >= rows * n { inner.unwrap() } else { ONE };
                        profile[id % n].point * f * scales.map_or(V2::splat(ONE), |v| v[row])
                    }
                });
                mesh.mapped(ids.map(|q| q as u32), [normal; 3], k as u32, uv);
            };
            if inner.is_some() {
                let hole = outer + rows * n;
                cap([outer + i, outer + j, hole + j]);
                cap([outer + i, hole + j, hole + i]);
            } else {
                cap([center, outer + i, outer + j]);
            }
        }
        ends.push(mesh.triangles.len());
    }
    mesh.positions = world;
    crate::contact::check_sweep(&mesh, &ends, rows - 1)?;
    Ok(mesh)
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Socket {
    insertion: Q,
    depth: Q,
    bore_radius: Q,
    max_radial_gap: Q,
}

// In a port route both ends are expressed in world space. The first normal
// is the outgoing derivative, the last points back into the hose.
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Route {
    Hermite {
        from: String,
        to: String,
        segments: u32,
        min_radius: Q,
        tangent_lengths: Option<[Q; 2]>,
        length: Option<Q>,
        sockets: Option<Box<[Socket; 2]>>,
    },
    Helix {
        from: String,
        to: String,
        turns: u32,
        radius: Q,
        samples_per_turn: u32,
        #[serde(default)]
        phase_deg: Q,
        #[serde(default = "default_ramp")]
        end_ramp_turns: Q,
        #[serde(default)]
        end_flat_turns: Q,
    },
}

fn default_ramp() -> Q {
    MID
}

struct Cubic {
    a: V3,
    b: V3,
    c: V3,
    d: V3,
}

impl Cubic {
    fn new(p: V3, finish: V3, start: V3, end: V3) -> Self {
        let span = finish - p;
        Self {
            a: start + end - TWO * span,
            b: q(3) * span - TWO * start - end,
            c: start,
            d: p,
        }
    }

    fn point(&self, t: Q) -> V3 {
        self.d + t * (self.c + t * (self.b + t * self.a))
    }
    fn velocity(&self, t: Q) -> V3 {
        self.c + t * (TWO * self.b + t * q(3) * self.a)
    }

    // R² = |v|^6 / |v × a|². Evaluate its extrema and the speed minima,
    // including those between mesh samples. A cusp has no valid frame.
    fn radius(&self) -> Q {
        fn squared([a, b, c]: [V3; 3]) -> [Q; 5] {
            [
                a.length_squared(),
                TWO * a.dot(b),
                b.length_squared() + TWO * a.dot(c),
                TWO * b.dot(c),
                c.length_squared(),
            ]
        }
        let [a, b, c] = [self.c, TWO * self.b, q(3) * self.a];
        let speed = squared([a, b, c]);
        let bend = squared([a.cross(b), TWO * a.cross(c), b.cross(c)]);
        let mut candidates = vec![ZERO, ONE];
        candidates.extend(roots(&differentiate(&speed)));
        candidates.extend(curvature_extrema(&speed, &bend));
        let mut min = Q(bnum::types::I256::MAX);
        for t in candidates {
            let v = self.velocity(t);
            let u = v.length();
            if u <= (q(1) / q(10000000000u128)) * (a.length() + b.length() + c.length()) {
                return ZERO;
            }
            let bend = v.cross(b + TWO * c * t).length();
            if bend != ZERO {
                min = min.min(u * u * u / bend);
            }
        }
        min
    }
}

// R² = s³/b, with s = |v|² and b = |v × a|². Solve 3s'b − sb' = 0.
fn curvature_extrema(speed: &[Q], bend: &[Q]) -> Vec<Q> {
    let mut derivative = vec![ZERO; speed.len() + bend.len() - 2];
    for (i, &s) in speed.iter().enumerate() {
        for (j, &b) in bend.iter().enumerate() {
            if i + j > 0 {
                derivative[i + j - 1] += (q(3) * q(i) - q(j)) * s * b;
            }
        }
    }
    roots(&derivative)
}

// The smoothstep at the ends can pinch the inside of the wire even
// when the winding radius and the turn-to-turn clearance are both valid.
fn spring_radius(radius: Q, pitch: Q, ramp: Q) -> Q {
    let v = TAU * radius;
    let acc = TAU * v;
    let p2 = pitch * pitch;
    if ramp == ZERO {
        return (v * v + p2) / acc;
    }
    // Parameter t in [0,1] traverses one ramp. The axial velocity per
    // turn is pitch*(3t²−2t³), with derivative 6*pitch*t*(1−t)/ramp.
    let speed = [v * v, ZERO, ZERO, ZERO, q(9) * p2, -q(12) * p2, q(4) * p2];
    let mut bend = speed.map(|s| s * acc * acc);
    let k = q(6) * pitch * v / ramp;
    bend[2] += k * k;
    bend[3] -= TWO * k * k;
    bend[4] += k * k;
    let at = |t: Q| {
        let g = pitch * t * t * (q(3) - TWO * t);
        let s = v * v + g * g;
        s * s.sqrt() / (acc * s.sqrt()).hypot(k * t * (ONE - t))
    };
    curvature_extrema(&speed, &bend)
        .into_iter()
        .map(at)
        .fold(radius, Q::min)
}

fn differentiate(c: &[Q]) -> Vec<Q> {
    c.iter()
        .enumerate()
        .skip(1)
        .map(|(i, v)| *v * q(i))
        .collect()
}

// A polynomial is monotonic between consecutive roots of its derivative.
fn roots(c: &[Q]) -> Vec<Q> {
    if c.len() < 2 {
        return Vec::new();
    }
    let value = |x: Q| c.iter().rev().fold(ZERO, |p, &k| p * x + k);
    let mut knots = vec![ZERO];
    knots.extend(roots(&differentiate(c)));
    knots.push(ONE);
    let mut out = Vec::new();
    for pair in knots.windows(2) {
        let [mut a, mut b] = [pair[0], pair[1]];
        let sign = value(a);
        if sign == ZERO && a > ZERO {
            out.push(a);
        }
        if value(b) != ZERO && sign != ZERO && sign.signum() != value(b).signum() {
            for _ in 0..128 {
                let mid = (a + b) * MID;
                if value(mid) != ZERO && sign.signum() == value(mid).signum() {
                    a = mid;
                } else {
                    b = mid;
                }
            }
            out.push((a + b) * MID);
        }
    }
    out
}

fn hermite(
    ends: [Anchor; 2],
    segments: u32,
    requested: Q,
    lengths: Option<[Q; 2]>,
    length: Option<Q>,
    extent: Q,
) -> Result<(Vec<Frame>, serde_json::Value)> {
    count("Hermite segments", segments, 8)?;
    if !requested.is_finite()
        || requested <= extent
        || lengths.is_some_and(|arr| arr.iter().any(|&x| !x.is_finite() || x <= ZERO))
    {
        return Err(Error::new(
            "invalid_bend",
            format!("min_radius must exceed section extent {extent}, tangents must be positive"),
        ));
    }
    let [p, finish] = ends.map(|a| a.origin);
    let [start, last] = ends.map(|a| a.normal.normalize());
    let chord = p.distance(finish);
    let curve = |[a, b]: [Q; 2]| Cubic::new(p, finish, start * a, -last * b);
    // The manufactured hose is fixed stock. Bisect on the actual sampled
    // centreline used by the sweep and braid. Each segment length is a convex
    // function of the shared lead and their sum is minimal at lead zero.
    let mut lead = if let Some(target) = length {
        if lengths.is_some() || !target.is_finite() || target <= chord {
            return Err(Error::new(
                "hose_length",
                format!(
                    "length must exceed span {chord} m and cannot be combined with tangent_lengths"
                ),
            )
            .details(serde_json::json!({"span":chord,"length":target})));
        }
        let mut low = ZERO;
        let mut high = target * q(16);
        for _ in 0..100 {
            let mid = (low + high) * MID;
            let c = curve([mid; 2]);
            let mut prev = p;
            let mut arc = ZERO;
            for i in 1..=segments {
                let pos = c.point(q(i) / q(segments));
                arc += pos.distance(prev);
                prev = pos;
            }
            if arc < target {
                low = mid;
            } else {
                high = mid;
            }
        }
        [high; 2]
    } else {
        lengths.unwrap_or([chord; 2])
    };
    let mut r = curve(lead).radius();
    if lengths.is_none() && length.is_none() {
        for k in 1..=32 {
            if r >= requested {
                break;
            }
            let pair = [chord * (ONE + q(k) * (q(125) / q(1000))); 2];
            let test = curve(pair).radius();
            if test > r {
                r = test;
                lead = pair;
            }
        }
    }
    if r < requested {
        return Err(Error::new(
            "bend_radius",
            format!("Hermite minimum radius {r} m, required {requested} m"),
        )
        .details(serde_json::json!({"measured":r,"minimum":requested,"tangent_lengths":lead})));
    }
    let curve = curve(lead);
    let mut dir = start;
    let mut x = ends[0].tangent.normalize();
    let mut frames = Vec::new();
    for i in 0..=segments {
        let t = q(i) / q(segments);
        let next = if i == segments {
            -last
        } else {
            curve.velocity(t).normalize()
        };
        if next.dot(dir) < MID {
            return Err(Error::new(
                "invalid_bend",
                format!("Hermite segment {i} turns over 60 degrees, increase segments"),
            ));
        }
        x = x.transport(dir, next);
        x = next.cross(x).cross(next).normalize();
        dir = next;
        frames.push(Frame {
            p: if i == segments {
                finish
            } else {
                curve.point(t)
            },
            dir,
            x,
        });
    }
    // Shortest residual roll, distributed by arc length instead of resetting
    // the transported frame to a fixed world up at a vertical tangent.
    let end_x = ends[1].tangent;
    let roll = dir.dot(x.cross(end_x)).atan2(x.dot(end_x));
    let arc = arc_length(&frames);
    if let Some(target) = length
        && (arc - target).abs() > target * (q(1) / q(1000000000u128))
    {
        return Err(Error::new(
            "hose_length",
            format!("curve length {arc} m, requested {target} m"),
        ));
    }
    let mut distance = ZERO;
    let mut prev = p;
    for f in &mut frames {
        distance += f.p.distance(prev);
        prev = f.p;
        f.x = f.x.rotate(f.dir, roll * distance / arc);
    }
    Ok((
        frames,
        serde_json::json!({"type":"hermite","min_radius":requested,"minimum_bend_radius":r,
        "tangent_lengths":lead,"roll_deg":roll.to_degrees(),"segments":segments,"stock_length":length}),
    ))
}

fn arc_length(frames: &[Frame]) -> Q {
    frames.windows(2).map(|w| w[0].p.distance(w[1].p)).sum()
}

impl Route {
    pub fn build(
        &self,
        section: &Section,
        lookup: &impl Fn(&str) -> Result<Anchor>,
    ) -> Result<Mesh> {
        use crate::assembly::port;
        let (from, to) = match self {
            Self::Hermite { from, to, .. } | Self::Helix { from, to, .. } => (from, to),
        };
        let ends = [port(from, lookup)?, port(to, lookup)?];
        let start = ends[0].origin;
        let delta = ends[1].origin - start;
        let span = delta.length();
        if span == ZERO {
            return Err(Error::new(
                "coincident_ports",
                format!("{from} and {to} coincide"),
            ));
        }
        let (profile, inner) = samples(section)?;
        let extent = profile.iter().map(|p| p.point.length()).fold(ZERO, Q::max);
        let (mut frames, mut report) = match *self {
            Self::Hermite {
                segments,
                min_radius,
                tangent_lengths,
                length,
                ref sockets,
                ..
            } => {
                let inserted = sockets
                    .as_ref()
                    .map_or(ZERO, |s| s[0].insertion + s[1].insertion);
                hermite(
                    ends,
                    segments,
                    min_radius,
                    tangent_lengths,
                    length.map(|l| l - inserted),
                    extent,
                )?
            }
            Self::Helix {
                turns,
                radius,
                samples_per_turn,
                phase_deg,
                end_ramp_turns: ramp,
                end_flat_turns: flat,
                ..
            } => {
                let Section::Circle {
                    wall: None,
                    segments,
                    radius: wire,
                } = *section
                else {
                    return Err(Error::new(
                        "invalid_helix",
                        "helix needs a solid round wire",
                    ));
                };
                let w = wire;
                let n = q(turns);
                if !(1..=256).contains(&turns)
                    || !(12..=512).contains(&samples_per_turn)
                    || !phase_deg.is_finite()
                    || !radius.is_finite()
                    || radius <= w
                    || !(ZERO..=ONE).contains(&ramp)
                    || !(ZERO..=ONE - ramp).contains(&flat)
                    || (flat > ZERO && ramp == ZERO)
                    || (ramp + flat) * TWO > n
                    || !segments.is_multiple_of(4)
                {
                    return Err(Error::new(
                        "invalid_helix",
                        "expected 1..256 turns, radius > wire radius, 12..512 samples/turn, wire segments divisible by four, non-overlapping flat + ramp <= 1 turn and positive ramp after a flat",
                    ));
                }
                let axis = delta / span;
                if (ends[0].normal - axis).length() > (q(1) / q(100000u128))
                    || (ends[1].normal + axis).length() > (q(1) / q(100000u128))
                {
                    return Err(Error::new(
                        "misaligned_seats",
                        format!("{from} and {to} must be coaxial and oppose each other"),
                    ));
                }
                // Integral of a smoothstep pitch ramp. At either seated end
                // the wire tangent is horizontal and the wire touches the seat.
                let active = n - TWO * flat - ramp;
                let pitch = (span - TWO * w) / active;
                let gap = if turns == 1 {
                    span - q(4) * w
                } else {
                    pitch * (ONE - flat - ramp * MID) - TWO * w
                };
                if pitch <= ZERO || gap <= ZERO {
                    return Err(Error::new(
                        "coil_bind",
                        format!("compressed turn clearance {gap} m"),
                    )
                    .details(
                        serde_json::json!({"span":span,"pitch":pitch,"axial_clearance":gap}),
                    ));
                }
                let minimum = spring_radius(radius, pitch, ramp);
                if minimum <= w {
                    return Err(Error::new(
                        "bend_radius",
                        format!("coil transition radius {minimum} m must exceed wire radius {w} m"),
                    )
                    .details(serde_json::json!({"measured":minimum,"wire_radius":w})));
                }
                let radial = axis.cross(ends[0].tangent).cross(axis).normalize();
                let rise = |u: Q| {
                    let u = u - flat;
                    if u < ZERO {
                        (ZERO, ZERO)
                    } else if u >= ramp {
                        (u - MID * ramp, ONE)
                    } else {
                        let t = u / ramp;
                        (u * t * t * (ONE - MID * t), t * t * (q(3) - TWO * t))
                    }
                };
                let mut frames = Vec::new();
                let tau = TAU;
                for i in 0..=turns * samples_per_turn {
                    let u = q(i) / q(samples_per_turn);
                    let (h, slope) = if u <= MID * n {
                        rise(u)
                    } else {
                        let (v, d) = rise(n - u);
                        (active - v, d)
                    };
                    let x = radial.rotate(axis, phase_deg.to_radians() + tau * u);
                    frames.push(Frame::helix(
                        start + axis * (w + pitch * h),
                        axis,
                        x,
                        radius,
                        pitch * slope,
                    ));
                }
                let data = serde_json::json!({"type":"helix","turns":turns,"coil_radius":radius,
                    "minimum_bend_radius":minimum,
                    "wire_diameter":TWO*w,"pitch":pitch,"end_ramp_turns":ramp,"end_flat_turns":flat,"axial_clearance":gap,
                    "wire_start":frames[0].p,"wire_end":frames.last().unwrap().p});
                (frames, data)
            }
        };
        let mut seats = ends;
        if let Self::Hermite {
            sockets: Some(sockets),
            length,
            ..
        } = self
        {
            if !matches!(section, Section::Circle { .. }) {
                return Err(Error::new(
                    "invalid_socket",
                    "circular sockets require a round section",
                ));
            }
            report["stock_length"] = serde_json::json!(length);
            let mut checks = Vec::new();
            for (i, s) in sockets.iter().enumerate() {
                let gap = s.bore_radius - extent;
                if !(s.insertion > ZERO
                    && s.insertion <= s.depth
                    && gap >= ZERO
                    && gap <= s.max_radial_gap)
                {
                    return Err(Error::new("invalid_socket",format!("end {i}: insertion must fit bore depth and radial gap must fit tolerance"))
                        .details(serde_json::json!({"insertion":s.insertion,"depth":s.depth,"radial_gap":gap,"max_radial_gap":s.max_radial_gap})));
                }
                let mouth = ends[i];
                let p = mouth.origin - mouth.normal.normalize() * s.insertion;
                seats[i].origin = p;
                let j = if i == 0 { 0 } else { frames.len() - 1 };
                let lead = Frame {
                    p,
                    dir: frames[j].dir,
                    x: frames[j].x,
                };
                if i == 0 {
                    frames.insert(0, lead)
                } else {
                    frames.push(lead)
                }
                checks.push(
                    serde_json::json!({"mouth":mouth.origin,"seat":seats[i].origin,
                    "radial_gap":gap,"bottom_gap":s.depth-s.insertion,"insertion":s.insertion}),
                );
            }
            report["sockets"] = serde_json::json!(checks);
        }
        let mut mesh = skin(&frames, &profile, inner, extent)?;
        if matches!(self, Self::Helix { .. }) {
            // Seat ports lie on the axis. The wire caps are offset by the
            // coil radius, so report those separately from the seat centres.
            mesh.ports = Some(ends.map(|a| Anchor {
                normal: -a.normal,
                ..a
            }));
        }
        report["from"] = serde_json::json!(from);
        report["to"] = serde_json::json!(to);
        report["span"] = serde_json::json!(span);
        report["length"] = serde_json::json!(arc_length(&frames));
        let ports = mesh.ports.unwrap();
        report["ends"] =
            serde_json::json!(ports.iter().zip(seats).map(|(f,a)|serde_json::json!({
            "origin_error":f.origin.distance(a.origin),"normal_error":(f.normal.normalize()+a.normal.normalize()).length(),
            "tangent_error":a.tangent.distance(f.tangent)
        })).collect::<Vec<_>>());
        mesh.route = report;
        Ok(mesh)
    }
}
