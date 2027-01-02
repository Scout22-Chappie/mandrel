//! Rigid bodies in metres, input angles in degrees. Closed chains use
//! oriented circle intersections in XY (parallel pin axes along Z).
use crate::fixed::{Affine as M, V2 as P, V3 as V, q as num, *};
use crate::{
    error::{Error, Result},
    scene::{Bounds, Part, Scene},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub param: String,
    pub range: [Q; 2],
    pub frames: usize,
    pub seconds: Q,
    pub precision_mm: Q,
    joints: Vec<Joint>,
    #[serde(default)]
    closures: Vec<Closure>,
    gauge: Option<[String; 2]>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Joint {
    Revolute {
        part: String,
        axis: V,
        angle: Drive,
    },
    Prismatic {
        part: String,
        axis: V,
        travel: Drive,
    },
    Cylindrical {
        part: String,
        axis: V,
        angle: Drive,
        travel: Drive,
    },
    Spherical {
        part: String,
        xyz: [Drive; 3],
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drive {
    limits: [Q; 2],
    #[serde(default)]
    offset: Q,
    input: Input,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Driver { ratio: Q },
    Coupler { source: String, ratio: Q },
    Screw { source: String, lead: Q },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Closure {
    anchors: [String; 2],
    crank: String,
    rod: String,
    branch: i32,
    angle_limits: [Q; 2],
    parallel: Option<Parallel>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parallel {
    pivot: String,
    outer: String,
    carrier: String,
}

#[derive(Clone, Copy)]
struct Line {
    k: Q,
    b: Q,
}
impl Line {
    fn at(self, t: Q) -> Q {
        self.b + self.k * t
    }
}
const STATIC: Line = Line { k: ZERO, b: ZERO };
struct AxisJoint {
    i: usize,
    axis: V,
    rotation: [Line; 3],
    linear: Line,
}
#[derive(Clone, Copy)]
struct Point {
    root: usize,
    local: V,
}
struct Bar {
    i: usize,
    a: P,
    b: P,
    len: Q,
    z: Q,
}
struct Loop {
    a: Point,
    b: Point,
    crank: Bar,
    rod: Bar,
    branch: Q,
    limits: [Q; 2],
    parallel: Option<(Point, Bar, Bar)>,
}
pub struct Rig {
    pub param: String,
    pub range: [Q; 2],
    pub frames: usize,
    pub seconds: Q,
    precision: Q,
    base: Vec<M>,
    root: Vec<usize>,
    relative: Vec<M>,
    joints: Vec<AxisJoint>,
    loops: Vec<Loop>,
    gauge: Option<[Point; 2]>,
    pub moving: BTreeSet<usize>,
}
fn invalid(s: impl Into<String>) -> Error {
    Error::new("invalid_motion", s)
}
fn limit(id: &str, t: Q, v: Q, [lo, hi]: [Q; 2]) -> Result<()> {
    if !v.is_finite() || !(lo..=hi).contains(&v) {
        return Err(Error::new(
            "joint_limit",
            format!("{id} at {t}: {v} outside [{lo},{hi}]"),
        )
        .details(json!({"t":t,"joint":id,"value":v,"limits":[lo,hi]})));
    }
    Ok(())
}
impl Motion {
    pub fn compile(self, parts: &[Part]) -> Result<Rig> {
        let [start, end] = self.range;
        if !crate::params::identifier(&self.param)
            || start >= end
            || !(2..=4097).contains(&self.frames)
            || !((num(1) / num(1000))..=num(3600)).contains(&self.seconds)
            || self.precision_mm <= ZERO
        {
            return Err(invalid(
                "expected named increasing range, positive precision_mm, 2..4097 frames and 0.001..3600 seconds",
            ));
        }
        let ids: BTreeMap<_, _> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.as_str(), i))
            .collect();
        let index = |id: &str| {
            ids.get(id)
                .copied()
                .ok_or_else(|| Error::new("missing_part", "unknown motion part").part(id))
        };
        let base: Vec<_> = parts.iter().map(|p| p.world).collect();
        let root: Vec<_> = (0..parts.len())
            .map(|mut i| {
                while let Some(j) = parts[i].parent {
                    i = j;
                }
                i
            })
            .collect();
        let relative: Vec<_> = root
            .iter()
            .enumerate()
            .map(|(i, &r)| base[r].inverse() * base[i])
            .collect();
        let point = |s: &str| -> Result<Point> {
            let (id, key) =
                crate::params::reference(s.strip_prefix('@').ok_or_else(|| invalid(s))?)?;
            let i = index(id)?;
            let a = parts[i]
                .anchors
                .get(key)
                .ok_or_else(|| Error::new("missing_anchor", s))?;
            Ok(Point {
                root: root[i],
                local: relative[i].transform_point3(a.origin),
            })
        };
        let mut moving = BTreeSet::new();
        let mut claim = |id: &str| -> Result<usize> {
            let i = index(id)?;
            if root[i] != i
                || !moving.insert(i)
                || base[i].basis.determinant() <= ZERO
                || base[i]
                    .basis
                    .0
                    .iter()
                    .any(|v| (v.length() - ONE).abs() > (num(1) / num(100000u128)))
            {
                return Err(invalid("joint needs a unique rigid assembly root").part(id));
            }
            Ok(i)
        };
        let mut channels = BTreeMap::<String, Line>::new();
        let mut joints = vec![];
        for j in self.joints {
            let (id, axis) = match &j {
                Joint::Revolute { part, axis, .. }
                | Joint::Prismatic { part, axis, .. }
                | Joint::Cylindrical { part, axis, .. } => (part, *axis),
                Joint::Spherical { part, .. } => (part, V::ZERO),
            };
            if !matches!(j, Joint::Spherical { .. })
                && (axis.length() - ONE).abs() > (num(1) / num(100000000u128))
            {
                return Err(invalid("expected unit axis").part(id));
            }
            let i = claim(id)?;
            let mut bind = |name: &str, d: &Drive| -> Result<Line> {
                let (src, k) = match &d.input {
                    Input::Driver { ratio } => (Line { k: ONE, b: ZERO }, *ratio),
                    Input::Coupler { source, ratio }
                    | Input::Screw {
                        source,
                        lead: ratio,
                    } => {
                        let screw = matches!(d.input, Input::Screw { .. });
                        if screw && (name != "travel" || !source.ends_with(".angle")) {
                            return Err(invalid("screw needs angle -> travel"));
                        }
                        (
                            *channels.get(source).ok_or_else(|| {
                                invalid(format!("unknown or forward channel {source}"))
                            })?,
                            if screw { *ratio / num(360) } else { *ratio },
                        )
                    }
                };
                let l = Line {
                    k: src.k * k,
                    b: src.b * k + d.offset,
                };
                let key = format!("{id}.{name}");
                for t in [start, end] {
                    limit(&key, t, l.at(t), d.limits)?;
                }
                channels.insert(key, l);
                Ok(l)
            };
            let mut rotation = [STATIC; 3];
            let mut linear = STATIC;
            match &j {
                Joint::Revolute { angle, .. } => rotation[0] = bind("angle", angle)?,
                Joint::Prismatic { travel, .. } => linear = bind("travel", travel)?,
                Joint::Cylindrical { angle, travel, .. } => {
                    rotation[0] = bind("angle", angle)?;
                    linear = bind("travel", travel)?;
                }
                Joint::Spherical { xyz, .. } => {
                    for (k, name) in ["x", "y", "z"].into_iter().enumerate() {
                        rotation[k] = bind(name, &xyz[k])?;
                    }
                }
            }
            let step = rotation.iter().map(|l| l.k.abs()).sum::<Q>() * (end - start)
                / num(self.frames - 1);
            if !step.is_finite() || step >= num(180) {
                return Err(
                    invalid("increase frames: angular step must be below 180 degrees").part(id),
                );
            }
            joints.push(AxisJoint {
                i,
                axis,
                rotation,
                linear,
            });
        }
        let mut loops = vec![];
        let mut dependencies = vec![];
        for spec in self.closures {
            let a = point(&spec.anchors[0])?;
            let b = point(&spec.anchors[1])?;
            if !matches!(spec.branch, -1 | 1) {
                return Err(invalid("branch must be +1 or -1"));
            }
            let mut bar = |id: &str| -> Result<Bar> {
                let i = claim(id)?;
                let [a, b] = [
                    point(&format!("@{id}:a"))?.local,
                    point(&format!("@{id}:b"))?.local,
                ];
                if a.z != ZERO
                    || b.z != ZERO
                    || a == b
                    || !base[i].abs_diff_eq(
                        M::from_translation(V::Z * base[i].origin.z),
                        num(1) / num(10000000u128),
                    )
                {
                    return Err(invalid(
                        "bars need distinct local XY anchors a,b and only a Z layer offset",
                    )
                    .part(id));
                }
                Ok(Bar {
                    i,
                    a: a.truncate(),
                    b: b.truncate(),
                    len: a.distance(b),
                    z: base[i].origin.z,
                })
            };
            let crank = bar(&spec.crank)?;
            let rod = bar(&spec.rod)?;
            let parallel = if let Some(p) = spec.parallel {
                let q = point(&p.pivot)?;
                let outer = bar(&p.outer)?;
                let carrier = bar(&p.carrier)?;
                dependencies.push(q.root);
                Some((q, outer, carrier))
            } else {
                None
            };
            dependencies.extend([a.root, b.root]);
            loops.push(Loop {
                a,
                b,
                crank,
                rod,
                parallel,
                limits: spec.angle_limits,
                branch: num(spec.branch),
            });
        }
        if joints.is_empty()
            || dependencies
                .iter()
                .any(|i| moving.contains(i) && !joints.iter().any(|j| j.i == *i))
        {
            return Err(invalid(
                "closure pivots need grounded or directly driven roots",
            ));
        }
        let gauge = match self.gauge {
            Some([a, b]) => Some([point(&a)?, point(&b)?]),
            None => None,
        };
        Ok(Rig {
            param: self.param,
            range: self.range,
            frames: self.frames,
            seconds: self.seconds,
            precision: self.precision_mm * (num(1) / num(1000)),
            base,
            root,
            relative,
            moving,
            joints,
            loops,
            gauge,
        })
    }
}
// Enclose the whole interval around its midpoint. Position uncertainty is
// per axis, angular uncertainty is an arc in radians around the body origin.
#[derive(Clone, Copy)]
struct Body {
    m: M,
    shift: V,
    arc: Q,
    axis: V,
}
impl Body {
    fn error(self, p: V) -> V {
        let r = p.length() * self.arc.min(TWO);
        self.shift
            + if self.axis == V::ZERO {
                V::splat(r)
            } else {
                V::from_array(
                    (V::splat(ONE) - self.axis * self.axis)
                        .max(V::ZERO)
                        .to_array()
                        .map(Q::sqrt),
                ) * r
            }
    }
}
struct State {
    bodies: Vec<Body>,
    uncertain: bool,
    residual: Q,
    parallel: Q,
    gap: Option<Q>,
}
impl State {
    fn at(&self, p: Point) -> V {
        self.bodies[p.root].m.transform_point3(p.local)
    }
    fn xy(&self, p: Point) -> (P, Q) {
        (
            self.at(p).truncate(),
            self.bodies[p.root].error(p.local).truncate().length(),
        )
    }
}
impl Bar {
    fn place(&self, s: &mut State, a: P, b: P, drift: Q, arc: Q) -> Q {
        let angle = (self.b - self.a).angle_to(b - a);
        let rot = M::from_axis_angle(V::Z, angle);
        let shift = a.extend(self.z) - rot.transform_vector3(self.a.extend(ZERO));
        let m = M::from_translation(shift) * rot;
        s.bodies[self.i] = Body {
            m,
            shift: P::splat(drift + self.a.length() * arc.min(TWO)).extend(ZERO),
            arc,
            axis: V::Z,
        };
        let actual = m.transform_point3(self.b.extend(ZERO)).truncate();
        s.residual = s.residual.max(actual.distance(b));
        angle.to_degrees()
    }
}
impl Rig {
    fn solve(&self, parts: &[Part], t: Q, h: Q) -> Result<State> {
        let mut s = State {
            bodies: self
                .base
                .iter()
                .map(|&m| Body {
                    m,
                    shift: V::ZERO,
                    arc: ZERO,
                    axis: V::ZERO,
                })
                .collect(),
            uncertain: false,
            residual: ZERO,
            parallel: ZERO,
            gap: None,
        };
        for j in &self.joints {
            let i = j.i;
            let [x, y, z] = j.rotation.map(|l| l.at(t).to_radians());
            let r = if j.axis == V::ZERO {
                M::from_axis_angle(V::Z, z)
                    * M::from_axis_angle(V::Y, y)
                    * M::from_axis_angle(V::X, x)
            } else {
                M::from_axis_angle(j.axis, x)
            };
            let center = self.base[i].origin;
            let m = M::from_translation(center + j.axis * j.linear.at(t))
                * r
                * M::from_translation(-center)
                * self.base[i];
            s.bodies[i] = Body {
                m,
                shift: j.axis.abs() * j.linear.k.abs() * h,
                arc: j.rotation.iter().map(|l| l.k.abs().to_radians()).sum::<Q>() * h,
                axis: j.axis,
            };
        }
        for l in &self.loops {
            let (a, ea) = s.xy(l.a);
            let (b, eb) = s.xy(l.b);
            let d = a.distance(b);
            let (r, q) = (l.crank.len, l.rod.len);
            let fail = |code, reason: &str| {
                Error::new(code,format!("{} / {} at {t}: {reason}",parts[l.crank.i].id,parts[l.rod.i].id))
                .details(json!({"t":t,"pair":[parts[l.crank.i].id,parts[l.rod.i].id],"distance":d,"radii":[r,q]}))
            };
            let inner = (r - q).abs();
            if d > r + q + (num(1) / num(10000000000u128))
                || d < inner - (num(1) / num(10000000000u128))
            {
                return Err(fail("unreachable", "disjoint closure circles"));
            }
            if d <= inner + (num(1) / num(10000000000u128))
                || d >= r + q - (num(1) / num(10000000000u128))
            {
                return Err(fail("singular_joint", "zero loop Jacobian"));
            }
            let beta = |x: Q, u: Q, v: Q| ((x * x + u * u - v * v) / (TWO * x * u)).acos();
            let joint = a + P::from_angle(l.branch * beta(d, r, q)).rotate((b - a) * (r / d));
            let e = ea + eb;
            let (low, high) = (d - e, d + e);
            // acos((d²+u²-v²)/2du) has at most one stationary point.
            let arc = |u: Q, v: Q| {
                if low <= inner || high >= r + q {
                    return TAU;
                }
                let mid = beta(d, u, v);
                let mut span = (beta(low, u, v) - mid)
                    .abs()
                    .max((beta(high, u, v) - mid).abs());
                if u > v {
                    let stationary = (u * u - v * v).sqrt();
                    if stationary > low && stationary < high {
                        span = span.max((beta(stationary, u, v) - mid).abs());
                    }
                }
                span + (e / d).asin()
            };
            let da = arc(r, q);
            let db = arc(q, r);
            let angle = l.crank.place(&mut s, a, joint, ea, da);
            l.rod.place(&mut s, b, joint, eb, db);
            limit(&parts[l.crank.i].id, t, angle, l.limits)?;
            s.uncertain |= low <= inner + (num(1) / num(10000000000u128))
                || high >= r + q - (num(1) / num(10000000000u128))
                || angle - da.to_degrees() < l.limits[0]
                || angle + da.to_degrees() > l.limits[1];
            if let Some((p, outer, carrier)) = &l.parallel {
                let (c, ec) = s.xy(*p);
                if ea != ZERO || ec != ZERO {
                    return Err(invalid("parallelogram needs fixed ground pivots"));
                }
                let tip = c + (joint - a);
                let baseline = c - a;
                if baseline.length() < (num(1) / num(10000000000u128))
                    || (joint - a).perp_dot(baseline).abs()
                        < (num(1) / num(10000000000u128)) * r * baseline.length()
                {
                    return Err(fail("singular_joint", "collinear parallelogram"));
                }
                s.uncertain |= (joint - a).perp_dot(baseline).abs() <= r * da * baseline.length();
                outer.place(&mut s, c, tip, ZERO, da);
                carrier.place(&mut s, joint, tip, r * da.min(TWO), ZERO);
                let actual = s.bodies[carrier.i]
                    .m
                    .transform_vector3((carrier.b - carrier.a).extend(ZERO))
                    .truncate();
                s.parallel = s
                    .parallel
                    .max(actual.normalize().perp_dot(baseline.normalize()).abs());
            }
            if !s.residual.is_finite()
                || s.residual > (num(1) / num(100000000u128))
                || s.parallel > (num(1) / num(1000000000u128))
            {
                return Err(Error::new("closure_residual","pin coincidence or parallel constraint failed").details(json!({"t":t,"pair":[parts[l.crank.i].id,parts[l.rod.i].id],"parallel":s.parallel,"residual":s.residual})));
            }
        }
        s.gap = self.gauge.map(|[a, b]| s.at(a).distance(s.at(b)));
        Ok(s)
    }
    pub fn transforms(&self, parts: &[Part], t: Q) -> Result<Vec<M>> {
        limit(&self.param, t, t, self.range)?;
        Ok(self
            .solve(parts, t, ZERO)?
            .bodies
            .iter()
            .map(|b| b.m)
            .collect())
    }
}
impl Scene {
    pub fn set_motion(&mut self, t: Q) -> Result<()> {
        let rig = self
            .motion
            .as_ref()
            .ok_or_else(|| invalid("scene has no motion"))?;
        let poses = rig.transforms(&self.parts, t)?;
        for (i, p) in self.parts.iter_mut().enumerate() {
            let r = rig.root[i];
            if rig.moving.contains(&r) {
                if r == i {
                    p.local = poses[i];
                }
                let world = poses[r] * rig.relative[i];
                p.world = world;
                p.normal_matrix = world.basis.inverse().transpose();
                p.bounds = Bounds::from_points(p.positions());
            }
        }
        self.bounds =
            Bounds::from_points(self.parts.iter().flat_map(|p| [p.bounds.min, p.bounds.max]));
        self.pose.values.insert(rig.param.clone(), t);
        Ok(())
    }
}

// Radial projections bound distance between mating shafts and hollow solids
// even through arbitrarily many turns. Include edge minima and triangles
// piercing the axis, not only the vertex radii.
fn annulus(part: &Part, m: M, origin: V, axis: V) -> [Q; 2] {
    let u = axis.any_orthonormal_vector();
    let v = axis.cross(u);
    let mut hi = ZERO;
    let p: Vec<_> = part
        .mesh
        .positions
        .iter()
        .map(|p| {
            let q = m.transform_point3(*p) - origin;
            let xy = P::new(q.dot(u), q.dot(v));
            hi = hi.max(xy.length_squared());
            xy
        })
        .collect();
    let mut lo = hi;
    for f in &part.mesh.triangles {
        let [a, b, c] = f.indices.map(|k| p[k as usize]);
        let mut positive = true;
        let mut negative = true;
        for (a, b) in [(a, b), (b, c), (c, a)] {
            let cross = a.perp_dot(b);
            positive &= cross > ZERO;
            negative &= cross < ZERO;
            let d = b - a;
            let q = if d == P::ZERO {
                a
            } else {
                a + d * (-d.dot(a) / d.length_squared()).clamp(ZERO, ONE)
            };
            lo = lo.min(q.length_squared());
        }
        if positive || negative {
            lo = ZERO;
            break;
        }
    }
    [lo.sqrt(), hi.sqrt()]
}
#[derive(Clone, Copy)]
struct Pair {
    i: usize,
    j: usize,
    radial: Q,
}
struct Box3 {
    lo: V,
    hi: V,
    delta: V,
    m: M,
}
impl Box3 {
    fn distance(&self, b: &Self, h: Q) -> Q {
        ((self.lo - b.hi).max(b.lo - self.hi) - (self.delta + b.delta) * h)
            .max(V::ZERO)
            .length()
    }
}
impl Rig {
    // Relative revolutions preserve both distances to their common pin.
    fn radial(&self, parts: &[Part], s: &State, i: usize, j: usize) -> Q {
        let mut axes = vec![];
        let (a, b) = (self.root[i], self.root[j]);
        let fixed = |i| !self.moving.contains(&i);
        let m = |i: usize| s.bodies[self.root[i]].m * self.relative[i];
        for (a, b) in [(a, b), (b, a)] {
            if let Some(ja) = self.joints.iter().find(|k| k.i == a)
                && ja.axis != V::ZERO
            {
                let axis = ja.axis;
                let center = self.base[a].origin;
                let spin = ja.rotation[0].k != ZERO;
                if fixed(b) {
                    axes.push((center, axis));
                    if !spin {
                        axes.extend([i, j].map(|k| (m(k).origin, axis)));
                    }
                } else if let Some(jb) = self.joints.iter().find(|k| k.i == b)
                    && (jb.axis == axis || jb.axis == -axis)
                    && jb.rotation[0].k == ZERO
                {
                    axes.push((center, axis));
                }
            }
            for l in &self.loops {
                let pin = |p| s.at(p);
                if a == l.crank.i && fixed(b) && fixed(l.a.root) {
                    axes.push((pin(l.a), V::Z));
                }
                // A spherical or tilted pivot can change the projected radius.
                let planar = self.joints.iter().any(|j| {
                    j.i == b
                        && j.axis != V::ZERO
                        && (j.rotation[0].k == ZERO || j.axis.abs() == V::Z)
                });
                if a == l.rod.i && ((b == l.b.root && planar) || (fixed(b) && fixed(l.b.root))) {
                    axes.push((pin(l.b), V::Z));
                }
                let tip = s.bodies[l.crank.i]
                    .m
                    .transform_point3(l.crank.b.extend(ZERO));
                if a == l.crank.i && b == l.rod.i {
                    axes.push((tip, V::Z));
                }
                if let Some((p, outer, carrier)) = &l.parallel {
                    if a == outer.i && fixed(b) {
                        axes.push((pin(*p), V::Z));
                    }
                    if b == carrier.i {
                        if a == l.crank.i || a == l.rod.i {
                            axes.push((tip, V::Z));
                        }
                        if a == outer.i {
                            axes.push((tip + pin(*p) - pin(l.a), V::Z));
                        }
                    }
                }
            }
        }
        axes.into_iter()
            .map(|(o, ax)| {
                let x = annulus(&parts[i], m(i), o, ax);
                let y = annulus(&parts[j], m(j), o, ax);
                (x[0] - y[1]).max(y[0] - x[1]) - (num(3) / num(100000000u128))
            })
            .fold(ZERO, Q::max)
    }
    pub fn scan(&self, parts: &[Part]) -> Result<Value> {
        use crate::contact::Solid;
        let [start, end] = self.range;
        let mut active = vec![];
        for i in 0..parts.len() {
            for j in i + 1..parts.len() {
                let (a, b) = (self.root[i], self.root[j]);
                if a != b && (self.moving.contains(&a) || self.moving.contains(&b)) {
                    active.push(Pair { i, j, radial: ZERO });
                }
            }
        }
        if active.is_empty() {
            return Err(invalid("no independent bodies to scan"));
        }
        let count = active.len();
        let extents: Vec<_> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let b = Bounds::from_points(p.mesh.positions.iter().copied());
                let (lo, hi) = (b.min, b.max);
                let radius = p
                    .mesh
                    .positions
                    .iter()
                    .map(|v| self.relative[i].transform_point3(*v).length())
                    .fold(ZERO, Q::max);
                ((lo + hi) * MID, (hi - lo) * MID, radius)
            })
            .collect();
        let mut best = Q::MAX;
        let mut witness = Value::Null;
        let mut samples = 0;
        let mut intervals = 0;
        let mut max_parallel = ZERO;
        let mut certified = Q::MAX;
        let mut rejected_boxes = 0usize;
        let mut rejected_annuli = 0usize;
        let mut narrow = 0usize;
        let mut max_residual = ZERO;
        let mut gauges = vec![];
        let mut queue = vec![
            (start, end, active.clone(), 0),
            (end, end, active.clone(), 0),
            (start, start, active, 0),
        ];
        while let Some((low, high, mut pairs, depth)) = queue.pop() {
            let t = (low + high) * MID;
            let h = (high - low) * MID;
            let s = self.solve(parts, t, h)?;
            samples += 1;
            max_parallel = max_parallel.max(s.parallel);
            max_residual = max_residual.max(s.residual);
            if h == ZERO
                && let Some(g) = s.gap
            {
                gauges.push(json!({"t":t,"mm":g*num(1000)}));
            }
            let boxes: Vec<_> = extents
                .iter()
                .enumerate()
                .map(|(i, &(c, d, r))| {
                    let b = s.bodies[self.root[i]];
                    let m = b.m * self.relative[i];
                    let center = m.transform_point3(c);
                    let e = m.basis.0[0].abs() * d.x
                        + m.basis.0[1].abs() * d.y
                        + m.basis.0[2].abs() * d.z;
                    Box3 {
                        lo: center - e,
                        hi: center + e,
                        delta: b.error(V::X * r),
                        m,
                    }
                })
                .collect();
            if h == ZERO {
                pairs.sort_by(|a, b| {
                    let gap = |p: &Pair| boxes[p.i].distance(&boxes[p.j], ZERO);
                    gap(a).cmp(&gap(b))
                });
            }
            let solids: Vec<_> = parts
                .iter()
                .zip(&boxes)
                .map(|(p, b)| std::cell::LazyCell::new(move || Solid::placed(p, b.m)))
                .collect();
            let mut next = vec![];
            for mut p in pairs {
                let Pair { i, j, .. } = p;
                let (a, b) = (&boxes[i], &boxes[j]);
                let cutoff = if h == ZERO {
                    best
                } else {
                    (best - self.precision).max(num(1) / num(1000000000u128))
                };
                let lower = a.distance(b, ONE);
                if lower >= cutoff {
                    if h > ZERO {
                        certified = certified.min(lower);
                        rejected_boxes += 1;
                    }
                    continue;
                }
                if h > ZERO && depth == 0 {
                    p.radial = self.radial(parts, &s, i, j);
                }
                if p.radial >= cutoff {
                    certified = certified.min(p.radial);
                    rejected_annuli += 1;
                    continue;
                }
                let drift = a.delta.length() + b.delta.length();
                // The first query has no upper bound yet. Only finite cutoffs
                // can be expanded by the interval drift.
                let cap = if best == Q::MAX {
                    Q::MAX
                } else {
                    let cap = cutoff + drift + num(1) / num(1000000000000u128);
                    if !cap.is_finite() {
                        return Err(Error::new(
                            "motion_unresolved",
                            "distance bound exceeds fixed-point range",
                        ));
                    }
                    cap
                };
                narrow += 1;
                let d = solids[i].separation(&solids[j], cap);
                if !d.is_finite() {
                    return Err(Error::new("motion_unresolved", "nonfinite separation"));
                }
                if (d <= (num(1) / num(1000000000u128)) && d < cap)
                    || (t == start && a.distance(b, ZERO) == ZERO && solids[i].enclosed(&solids[j]))
                {
                    return Err(Error::new(
                        "motion_collision",
                        format!("{} / {} at {t}", parts[i].id, parts[j].id),
                    )
                    .details(
                        json!({"t":t,"interval":[low,high],"pair":[parts[i].id,parts[j].id]}),
                    ));
                }
                if d < best && d < cap {
                    best = d;
                    witness = json!({"t":t,"pair":[parts[i].id,parts[j].id]});
                }
                if h > ZERO
                    && d < cap
                    && d - drift < (best - self.precision).max(num(1) / num(1000000000u128))
                {
                    next.push(p);
                } else if h > ZERO {
                    certified = certified.min(d - drift);
                }
            }
            if s.uncertain || !next.is_empty() {
                if depth >= 44 || t == low || t == high {
                    return Err(Error::new("motion_unresolved","cannot certify interval").details(json!({"interval":[low,high],"t":t,"pair":next.first().map(|p|[&parts[p.i].id,&parts[p.j].id])})));
                }
                queue.push((t, high, next.clone(), depth + 1));
                queue.push((low, t, next, depth + 1));
            } else if h > ZERO {
                intervals += 1;
            }
        }
        Ok(
            json!({"param":self.param,"range":self.range,"dynamic_pairs":count,"samples":samples,"certified_intervals":intervals,
            "min_dynamic_clearance":best,"unit":"m","t_star":witness["t"],"nearest_pair":witness["pair"],
            "lower_bound":certified.min(best),"precision_mm":self.precision*num(1000),
            "box_certificates":rejected_boxes,"annulus_certificates":rejected_annuli,"triangle_queries":narrow,
            "closure_pairs":self.loops.iter().map(|l|json!({"pins":[parts[l.crank.i].id,parts[l.rod.i].id],
                "branch":l.branch,"parallel":l.parallel.as_ref().map(|(_,outer,carrier)|[&parts[outer.i].id,&parts[carrier.i].id])})).collect::<Vec<_>>(),
            "max_parallel_error_sin":max_parallel,"max_closure_residual":max_residual,"gauge":gauges,
            "method":"adaptive rigid displacement bounds + annuli + triangle BVH"}),
        )
    }
}
