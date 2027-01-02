//! Solve on native scalar fields, observing assembled geometry only when a rule needs it.
//! Trials never revise Studio. One native_edit commits the accepted vector atomically.
use super::*;
use crate::{
    assembly::Anchor,
    fixed::q,
    scene::{Part, Scene},
};
use std::{cmp::Reverse, ops::Range};

pub(super) const OPS: &[&str] = &["solve_constraints"];
const MAX_VARIABLES: usize = 128;
const MAX_ROWS: usize = 2048;
const MAX_ITERATIONS: usize = 128;
const MAX_EVALUATIONS: usize = 4096;
const BACKTRACK: usize = 16;
fn tolerance() -> Q {
    ONE / q(1_000_000_000)
}
fn one() -> Q {
    ONE
}
fn hard() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    SolveConstraints {
        name: Option<String>,
        variables: Option<BTreeMap<String, Variable>>,
        constraints: Option<Vec<Rule>>,
        #[serde(default)]
        set: BTreeMap<String, Q>,
        #[serde(default)]
        local: bool,
        #[serde(default)]
        budget: Budget,
    },
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(super) struct Budget {
    iterations: usize,
    evaluations: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            iterations: 32,
            evaluations: 1024,
        }
    }
}
#[derive(Serialize)]
pub(super) struct Graph {
    variables: BTreeMap<String, Variable>,
    constraints: Vec<Rule>,
    owners: BTreeMap<String, Vec<String>>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variable {
    pointer: String,
    range: Option<[Q; 2]>,
    probe: Option<Q>,
    #[serde(default)]
    locked: bool,
}
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Scalar {
    Name(String),
    Number(Q),
}
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Point {
    Port(String),
    Coordinates([Scalar; 3]),
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    id: String,
    kind: Kind,
    #[serde(default)]
    values: Vec<Scalar>,
    #[serde(default)]
    points: Vec<Point>,
    #[serde(default)]
    parts: Vec<String>,
    #[serde(default = "hard")]
    hard: bool,
    #[serde(default = "one")]
    weight: Q,
    #[serde(default)]
    priority: u8,
    #[serde(default = "tolerance")]
    tolerance: Q,
}
macro_rules! kinds {
    ($($variant:ident => $key:literal: $description:literal),+ $(,)?) => {
        #[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
        enum Kind { $(#[serde(rename = $key)] $variant),+ }
        fn kinds() -> Value { json!([ $({"const":$key,"description":$description}),+ ]) }
    }
}
kinds! {
    Linear => "linear": "values [target,c1,x1,...]; sum(ci*xi)=target",
    FixedSize => "fixed_size": "values [dimension,target]",
    EqualRadius => "equal_radius": "values [r1,r2]",
    Ratio => "ratio": "values [a,b,k]; a=k*b",
    Linkage => "linkage": "values [output,input,gain,offset]",
    RangeLimit => "range": "values [coordinate,min,max]",
    Coincident => "coincident": "points [a,b]",
    Concentric => "concentric": "two centres or four diameter endpoints",
    Collinear => "collinear": "line endpoints then one or more points",
    Coplanar => "coplanar": "three plane points then one or more points",
    Parallel => "parallel": "two point pairs defining directions",
    Perpendicular => "perpendicular": "two point pairs defining directions",
    Tangent => "tangent": "points [a,join,b] with equal unit tangents",
    Coaxial => "coaxial": "two point pairs on the same axis",
    EqualLength => "equal_length": "two point pairs",
    EqualAngle => "equal_angle": "two triples [a,vertex,b]",
    FixedDistance => "fixed_distance": "two points; values [distance]",
    FixedAngle => "fixed_angle": "points [a,vertex,b]; values [degrees]",
    Symmetry => "symmetry": "points [a,b,planeOrigin,normalTip]",
    Centered => "centered": "points [centre,a,b]",
    UniformDistribution => "uniform_distribution": "three or more ordered points, same displacement",
    PointOnLine => "point_on_line": "points [p,lineStart,lineEnd]",
    PointOnSurface => "point_on_surface": "one point; parts [surface]",
    CurveFit => "curve_fit": "values normalized spline stations, points: samples followed by 4..64 cubic B-spline controls",
    SurfaceFit => "surface_fit": "sample points; parts [surface], closest triangle projections",
    MinimumGap => "minimum_gap": "two points or parts; values [minimum]",
    MaximumGap => "maximum_gap": "two points or parts; values [maximum]",
    Containment => "containment": "points inside solid; parts [solid]",
    Contact => "contact": "two closed parts, touching without penetration",
    NonPenetration => "non_penetration": "two closed parts, reject intersection or enclosure",
    PathLength => "path_length": "points of polyline or parts [route]; values [length]",
    MinimumBendRadius => "minimum_bend_radius": "parts [route]; values [minimum]",
    Hinge => "hinge": "two ports, opposing normals and shared pivot, optional values [twist_deg]",
    Revolute => "revolute": "two ports, opposing normals and shared pivot, optional values [twist_deg]",
    Slider => "slider": "two ports, aligned tangents, optional values [travel] along first normal",
    BallJoint => "ball_joint": "two ports, shared pivot, free rotation",
    Port => "port": "two ports, shared origin and opposing normals",
}

fn failure(status: &'static str, message: impl Into<String>) -> Error {
    let code = match status {
        "conflict" => "constraint_conflict",
        "budget_exceeded" => "constraint_budget_exceeded",
        "not_converged" => "constraint_not_converged",
        _ => "constraint_unverified",
    };
    Error::new(code, message).details(json!({"status":status,"converged":false}))
}
fn finite(n: Q) -> Result<Q> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err(failure(
            "unverified",
            "undefined constraint arithmetic or fixed-point overflow",
        ))
    }
}
fn number(v: &Value) -> Result<Q> {
    v.as_number()
        .ok_or_else(|| bad("constraint requires a numeric field, not an expression"))?
        .to_string()
        .parse()
        .map_err(bad)
}
fn part<'a>(scene: Option<&'a Scene>, id: &str) -> Result<&'a Part> {
    scene
        .and_then(|s| s.parts.iter().find(|p| p.id == id))
        .ok_or_else(|| {
            Error::new("binding_invalid", format!("unknown constraint part {id}")).part(id)
        })
}
fn anchor(scene: Option<&Scene>, name: &str) -> Result<Anchor> {
    crate::assembly::port(name, &|path| {
        let (id, key) = crate::params::reference(path)?;
        let p = part(scene, id)?;
        p.anchors
            .get(key)
            .map(|a| a.world(p.world, p.normal_matrix))
            .ok_or_else(|| Error::new("binding_invalid", format!("missing port {name}")).part(id))
    })
}
fn solid(p: &Part) -> Result<std::rc::Rc<crate::contact::Solid>> {
    if p.cloth.is_some() || p.mesh.hair.is_some() || p.volume <= ZERO {
        return Err(failure(
            "unverified",
            "solid constraint needs a closed positive-volume part",
        )
        .part(&p.id));
    }
    Ok(crate::contact::query_tree(p))
}

type Values = BTreeMap<String, Q>;
impl Scalar {
    fn get(&self, x: &Values) -> Result<Q> {
        match self {
            Self::Name(k) => x
                .get(k)
                .copied()
                .ok_or_else(|| bad(format!("unknown variable {k}"))),
            Self::Number(n) => Ok(*n),
        }
    }
}
impl Rule {
    fn needs_scene(&self) -> bool {
        !self.parts.is_empty() || self.points.iter().any(|p| matches!(p, Point::Port(_)))
    }
    fn names(&self) -> impl Iterator<Item = &str> {
        self.values
            .iter()
            .chain(self.points.iter().flat_map(|p| match p {
                Point::Coordinates(v) => v.as_slice(),
                Point::Port(_) => &[],
            }))
            .filter_map(|v| match v {
                Scalar::Name(k) => Some(k.as_str()),
                _ => None,
            })
    }
    fn tier(&self) -> (bool, Reverse<u8>) {
        (!self.hard, Reverse(self.priority))
    }

    // One signed row per scalar coordinate. Do not differentiate a vector's
    // norm at its zero: it loses orientation and incorrectly collapses rank.
    fn residual(
        &self,
        x: &Values,
        scene: Option<&Scene>,
        rows: &mut Vec<Q>,
        scratch: &mut Scratch,
    ) -> Result<()> {
        use Kind::*;
        let Scratch {
            values: v,
            points: p,
        } = scratch;
        v.clear();
        for s in &self.values {
            v.push(s.get(x)?);
        }
        let invalid = || bad(format!("invalid arguments for constraint {}", self.id));
        let unit = |d: V3| {
            d.try_normalize()
                .ok_or_else(|| failure("unverified", "degenerate constraint direction"))
        };
        let angle = |a: V3, b: V3, c: V3| (a - b).angle_between(c - b).to_degrees();
        let positive = |e| Ok::<_, Error>(finite(e)?.max(ZERO));
        if matches!(self.kind, Hinge | Revolute | Slider | BallJoint | Port) {
            let [Point::Port(a), Point::Port(b)] = self.points.as_slice() else {
                return Err(invalid());
            };
            if !self.parts.is_empty()
                || v.len() > 1
                || (matches!(self.kind, Port | BallJoint) && !v.is_empty())
                || a == b
            {
                return Err(invalid());
            }
            let (a, b) = (anchor(scene, a)?, anchor(scene, b)?);
            let delta = b.origin - a.origin;
            if self.kind == Slider {
                rows.extend(
                    (delta - a.normal * v.first().copied().unwrap_or_else(|| delta.dot(a.normal)))
                        .to_array(),
                );
                rows.extend((a.tangent - b.tangent).to_array());
            } else {
                rows.extend(delta.to_array());
                if let Some(twist) = v.first() {
                    rows.extend(
                        (a.tangent.rotate(a.normal, twist.to_radians()) - b.tangent).to_array(),
                    );
                }
            }
            if self.kind != BallJoint {
                rows.extend((a.normal + b.normal).to_array());
            }
            return Ok(());
        }
        p.clear();
        for point in &self.points {
            p.push(match point {
                Point::Port(s) => anchor(scene, s)?.origin,
                Point::Coordinates([a, b, c]) => V3::new(a.get(x)?, b.get(x)?, c.get(x)?),
            });
        }
        match (self.kind, v.as_slice(), p.as_slice(), self.parts.as_slice()) {
            (Linear, [target, terms @ ..], [], [])
                if !terms.is_empty() && terms.len().is_multiple_of(2) =>
            {
                rows.push(
                    terms
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| pair[0] * pair[1])
                        .sum::<Q>()
                        - *target,
                );
            }
            (FixedSize, [a, b], [], []) => rows.push(*a - *b),
            (EqualRadius, [a, b], [], []) if *a >= ZERO && *b >= ZERO => rows.push(*a - *b),
            (Ratio, [a, b, k], [], []) => rows.push(*a - *b * *k),
            (Linkage, [a, b, k, c], [], []) => rows.push(*a - *b * *k - *c),
            (RangeLimit, [a, lo, hi], [], []) if lo <= hi => rows.push(*a - (*a).clamp(*lo, *hi)),
            (Coincident | Concentric, [], [a, b], []) => rows.extend((*a - *b).to_array()),
            (Concentric, [], [a, b, c, d], []) => {
                rows.extend(((*a + *b - *c - *d) * MID).to_array())
            }
            (Centered, [], [p, a, b], []) => rows.extend((*p - (*a + *b) * MID).to_array()),
            (Collinear, [], [a, b, rest @ ..], []) if !rest.is_empty() => {
                let n = unit(*b - *a)?;
                for c in rest {
                    rows.extend((*c - *a).cross(n).to_array());
                }
            }
            (PointOnLine, [], [p, a, b], []) => {
                rows.extend((*p - *a).cross(unit(*b - *a)?).to_array())
            }
            (Coplanar, [], [a, b, c, rest @ ..], []) if !rest.is_empty() => {
                let n = unit((*b - *a).cross(*c - *a))?;
                rows.extend(rest.iter().map(|p| (*p - *a).dot(n)));
            }
            (Parallel | Coaxial, [], [a, b, c, d], []) => {
                let n = unit(*b - *a)?;
                rows.extend(n.cross(unit(*d - *c)?).to_array());
                if self.kind == Coaxial {
                    rows.extend((*c - *a).cross(n).to_array());
                }
            }
            (Perpendicular, [], [a, b, c, d], []) => rows.push(unit(*b - *a)?.dot(unit(*d - *c)?)),
            (Tangent, [], [a, b, c], []) => {
                rows.extend((unit(*b - *a)? - unit(*c - *b)?).to_array())
            }
            (EqualLength, [], [a, b, c, d], []) => rows.push(a.distance(*b) - c.distance(*d)),
            (FixedAngle, [target], [a, b, c], []) if (ZERO..=q(180)).contains(target) => {
                rows.push(angle(*a, *b, *c) - *target)
            }
            (EqualAngle, [], [a, b, c, d, e, f], []) => {
                rows.push(angle(*a, *b, *c) - angle(*d, *e, *f))
            }
            (Symmetry, [], [a, b, o, t], []) => {
                let n = unit(*t - *o)?;
                rows.extend((*a - *b - n * (TWO * (*a - *o).dot(n))).to_array());
            }
            (UniformDistribution, [], pts, []) if pts.len() >= 3 => {
                for t in pts.windows(3) {
                    rows.extend((t[0] + t[2] - TWO * t[1]).to_array());
                }
            }
            (PointOnSurface | SurfaceFit | Containment, [], pts, [id])
                if !pts.is_empty() && (self.kind != PointOnSurface || pts.len() == 1) =>
            {
                let surface = part(scene, id)?;
                let tree = if self.kind == Containment {
                    solid(surface)?
                } else {
                    crate::contact::query_tree(surface)
                };
                for &p in pts {
                    if self.kind == Containment {
                        rows.push(positive(tree.signed_distance(p).0)?);
                    } else {
                        rows.extend((p - tree.closest_surface(p)).to_array());
                    }
                }
            }
            (CurveFit, stations, pts, [])
                if !stations.is_empty()
                    && (stations.len() + 4..=stations.len() + 64).contains(&pts.len()) =>
            {
                let (samples, controls) = pts.split_at(stations.len());
                let axis = crate::parametric::Axis::new(controls.len(), 3, None)?;
                for (&t, &sample) in stations.iter().zip(samples) {
                    if !(ZERO..=ONE).contains(&t) {
                        return Err(invalid());
                    }
                    let target = axis
                        .basis(t * q(controls.len() - 3))
                        .terms()
                        .map(|(i, b, _)| controls[i] * b)
                        .sum::<V3>();
                    rows.extend((sample - target).to_array());
                }
            }
            (FixedDistance | MinimumGap | MaximumGap, [target], [a, b], []) if *target >= ZERO => {
                let d = a.distance(*b) - *target;
                rows.push(match self.kind {
                    MinimumGap => positive(-d)?,
                    MaximumGap => positive(d)?,
                    _ => d,
                });
            }
            (MinimumGap | MaximumGap | Contact | NonPenetration, values, [], [a, b]) if a != b => {
                let target = match (self.kind, values) {
                    (MinimumGap | MaximumGap, [t]) if *t >= ZERO => *t,
                    (Contact | NonPenetration, []) => ZERO,
                    _ => return Err(invalid()),
                };
                let (a, b) = (solid(part(scene, a)?)?, solid(part(scene, b)?)?);
                let (distance, _, penetrating) = a.posed_contact(&b, true, true);
                if penetrating {
                    return Err(failure("conflict", "interpenetrating solids: separate parts before solving")
                        .details(json!({"status":"conflict","converged":false,"constraint":self.id,"parts":self.parts,"reason":"penetration"})));
                }
                rows.push(match self.kind {
                    MinimumGap => positive(target - distance)?,
                    MaximumGap => positive(distance - target)?,
                    Contact => distance,
                    _ => ZERO,
                });
            }
            (PathLength, [target], pts, []) if pts.len() >= 2 && *target > ZERO => {
                rows.push(pts.windows(2).map(|p| p[0].distance(p[1])).sum::<Q>() - *target);
            }
            (PathLength | MinimumBendRadius, [target], [], [id]) if *target > ZERO => {
                let route = &part(scene, id)?.mesh.route;
                rows.push(if self.kind == PathLength {
                    number(&route["length"])? - *target
                } else {
                    positive(*target - number(&route["minimum_bend_radius"])?)?
                });
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

// Keep the owning IDs at each level, including nested machining features.
// A reordered array must not silently redirect a stored graph to another part.
fn binding(doc: &Value, pointer: &str) -> Result<Vec<String>> {
    let wrong = || {
        Error::new(
            "binding_invalid",
            format!("expected existing scalar in params, parts, templates or instances: {pointer}"),
        )
    };
    let fields = pointer
        .strip_prefix('/')
        .ok_or_else(wrong)?
        .split('/')
        .collect::<Vec<_>>();
    match fields.as_slice() {
        ["params", key] | ["params", key, "default"] if crate::params::identifier(key) => (),
        ["parts" | "instances", _, _, ..] | ["templates", _, _, _, ..] => (),
        _ => return Err(wrong()),
    }
    let mut owners = vec![];
    let mut value = doc;
    for key in fields {
        if key.split('~').skip(1).any(|s| !s.starts_with(['0', '1'])) {
            return Err(wrong());
        }
        value = value.pointer(&format!("/{key}")).ok_or_else(wrong)?;
        for label in ["part_id", "id", "template", "type"] {
            if let Some(id) = value.get(label).and_then(Value::as_str) {
                owners.push(format!("{label}={id}"));
            }
        }
    }
    if !value.is_number() {
        return Err(wrong());
    }
    Ok(owners)
}
struct Axis<'a> {
    name: &'a str,
    range: [Q; 2],
    probe: Q,
}
impl Graph {
    fn create(
        doc: &Value,
        variables: BTreeMap<String, Variable>,
        mut constraints: Vec<Rule>,
    ) -> Result<Self> {
        if variables.is_empty() || constraints.is_empty() {
            return Err(bad("need variables and constraints"));
        }
        if variables.len() > MAX_VARIABLES || constraints.len() > MAX_ROWS {
            return Err(failure(
                "budget_exceeded",
                "too many variables or constraints",
            ));
        }
        let mut pointers = BTreeSet::new();
        let mut owners = BTreeMap::new();
        for (name, v) in &variables {
            if !crate::params::identifier(name)
                || !pointers.insert(&v.pointer)
                || v.probe.is_some_and(|p| p <= ZERO)
                || v.range.is_some_and(|[a, b]| a >= b)
            {
                return Err(bad(format!(
                    "invalid variable {name}: require unique pointer, positive probe and ascending range"
                )));
            }
            owners.insert(name.clone(), binding(doc, &v.pointer)?);
        }
        let mut ids = BTreeSet::new();
        let mut inputs = 0;
        for c in &constraints {
            inputs += c.points.len() + c.values.len() + c.parts.len();
            if inputs > MAX_ROWS * 8 {
                return Err(failure("budget_exceeded", "too many rule inputs"));
            }
            if c.id.trim().is_empty()
                || !ids.insert(&c.id)
                || c.weight <= ZERO
                || c.tolerance < ZERO
            {
                return Err(bad(
                    "need unique constraint ids, positive weights and nonnegative tolerances",
                ));
            }
            for key in c.names() {
                if !variables.contains_key(key) {
                    return Err(bad(format!("unknown variable {key}")));
                }
            }
        }
        constraints.sort_by(|a, b| (a.tier(), &a.id).cmp(&(b.tier(), &b.id)));
        Ok(Self {
            variables,
            constraints,
            owners,
        })
    }
    fn scope<'a>(&'a self, set: &'a Values, local: bool) -> Result<BTreeSet<&'a str>> {
        for key in set.keys() {
            if !self.variables.contains_key(key) {
                return Err(bad(format!("unknown driver {key}")));
            }
        }
        if local && set.is_empty() {
            return Err(bad("local solve needs at least one set driver"));
        }
        // Geometry may depend transitively on templates, attachments and expressions.
        if !local || self.constraints.iter().any(Rule::needs_scene) {
            return Ok(self.variables.keys().map(String::as_str).collect());
        }
        let mut names = set.keys().map(String::as_str).collect::<BTreeSet<_>>();
        loop {
            let before = names.len();
            for c in &self.constraints {
                if c.names().any(|key| names.contains(key)) {
                    names.extend(c.names());
                }
            }
            if names.len() == before {
                return Ok(names);
            }
        }
    }
    fn inputs<'a>(
        &'a self,
        doc: &Value,
        set: &Values,
        local: bool,
    ) -> Result<(Values, Vec<Axis<'a>>)> {
        let scope = self.scope(set, local)?;
        let mut x = Values::new();
        let mut axes = vec![];
        for (key, var) in &self.variables {
            if binding(doc, &var.pointer)? != self.owners[key] {
                return Err(Error::new(
                    "binding_invalid",
                    format!("owner changed for {}; bind a new graph", var.pointer),
                ));
            }
            let value = match set.get(key) {
                Some(n) => *n,
                None => number(doc.pointer(&var.pointer).unwrap())?,
            };
            let mut limits = var.range.unwrap_or([-Q::MAX, Q::MAX]);
            if var.pointer.starts_with("/params/")
                && let Some(base) = var.pointer.strip_suffix("/default")
            {
                let p = doc
                    .pointer(base)
                    .ok_or_else(|| bad("missing bounded parameter"))?;
                limits[0] = limits[0].max(number(&p["min"])?);
                limits[1] = limits[1].min(number(&p["max"])?);
            }
            if !(limits[0]..=limits[1]).contains(&value) {
                return Err(failure("conflict",format!("{key} outside permitted range")).details(json!({"status":"conflict","converged":false,"parameter":key,"actual":value,"expected":limits})));
            }
            x.insert(key.clone(), value);
            if scope.contains(key.as_str())
                && !set.contains_key(key)
                && !var.locked
                && limits[0] < limits[1]
            {
                axes.push(Axis {
                    name: key,
                    range: limits,
                    probe: var.probe.unwrap_or(ONE / q(1 << 26)),
                });
            }
        }
        // Intersect provable scalar bounds before attempting any nonlinear steps.
        for axis in &axes {
            let [mut lo, mut hi] = axis.range;
            for c in &self.constraints {
                if !c.hard || !c.parts.is_empty() || !c.points.is_empty() {
                    continue;
                }
                let (a, b) = match (c.kind, c.values.as_slice()) {
                    (Kind::FixedSize | Kind::EqualRadius, [Scalar::Name(key), v])
                        if key == axis.name =>
                    {
                        (v, v)
                    }
                    (Kind::RangeLimit, [Scalar::Name(key), a, b]) if key == axis.name => (a, b),
                    _ => continue,
                };
                let fixed = |s: &Scalar| !matches!(s,Scalar::Name(k) if axes.iter().any(|axis| axis.name==k));
                if fixed(a) && fixed(b) {
                    lo = lo.max(finite(a.get(&x)? - c.tolerance)?);
                    hi = hi.min(finite(b.get(&x)? + c.tolerance)?);
                    if lo > hi {
                        return Err(failure(
                            "conflict",
                            format!("inconsistent hard bounds for {} at {}", axis.name, c.id),
                        ));
                    }
                }
            }
        }
        Ok((x, axes))
    }
}

#[derive(Default)]
struct Scratch {
    values: Vec<Q>,
    points: Vec<V3>,
}
struct Sample {
    residual: Vec<Q>,
    spans: Vec<Range<usize>>,
    merit: Vec<Q>,
    hard_met: bool,
    soft_met: bool,
}
impl Sample {
    fn error(&self, index: usize) -> Q {
        self.residual[self.spans[index].clone()]
            .iter()
            .map(|r| r.abs())
            .max()
            .unwrap_or(ZERO)
    }
    fn diagnostics(&self, rules: &[Rule]) -> Vec<Value> {
        rules.iter().enumerate().map(|(i,r)| {
            let error=self.error(i);
            json!({"id":r.id,"kind":r.kind,"hard":r.hard,"priority":r.priority,"weight":r.weight,
                "max_abs_residual":error,"tolerance":r.tolerance,"met":error<=r.tolerance,
                "rows":self.spans[i].len()})
        }).collect()
    }
}
struct System<'a> {
    graph: &'a Graph,
    project: Option<native::Project>,
    budget: Budget,
    evaluations: usize,
    scratch: Scratch,
}
impl System<'_> {
    fn scene(&mut self, x: &Values) -> Result<Option<Scene>> {
        if self.evaluations >= self.budget.evaluations {
            return Err(failure("budget_exceeded", "constraint evaluation budget exhausted").details(json!({"status":"budget_exceeded","converged":false,"evaluations":self.evaluations,"budget":self.budget})));
        }
        self.evaluations += 1;
        if let Some(project) = &mut self.project {
            for (name, v) in &self.graph.variables {
                let slot = project
                    .doc
                    .pointer_mut(&v.pointer)
                    .ok_or_else(|| bad("missing project field"))?;
                if number(slot)? != x[name] {
                    *slot = json!(x[name]);
                }
            }
            let scene = Scene::incremental(
                crate::script::expand(&project.path, project.bytes()?)?,
                &project.path,
            )
            .map_err(|e| {
                failure(
                    "unverified",
                    format!("native evaluation failed: {}", e.message),
                )
                .details(json!({"status":"unverified","converged":false,"cause":e}))
            })?;
            Ok(Some(scene))
        } else {
            Ok(None)
        }
    }
    fn evaluate(&mut self, x: &Values) -> Result<Sample> {
        let scene = self.scene(x)?;
        let mut sample = Sample {
            residual: vec![],
            spans: Vec::with_capacity(self.graph.constraints.len()),
            merit: vec![],
            hard_met: true,
            soft_met: true,
        };
        let mut tier = None;
        for r in &self.graph.constraints {
            if tier != Some(r.tier()) {
                tier = Some(r.tier());
                sample.merit.push(ZERO);
            }
            let from = sample.residual.len();
            r.residual(x, scene.as_ref(), &mut sample.residual, &mut self.scratch)
                .map_err(|mut e| {
                    e.message = format!("{}: {}", r.id, e.message);
                    e
                })?;
            if sample.residual.len() > MAX_ROWS {
                return Err(failure(
                    "budget_exceeded",
                    "too many scalar constraint rows",
                ));
            }
            sample.spans.push(from..sample.residual.len());
            let mut met = true;
            let mut squared = ZERO;
            for &v in &sample.residual[from..] {
                met &= finite(v)?.abs() <= r.tolerance;
                squared += v * v;
            }
            if r.hard {
                sample.hard_met &= met;
            } else {
                sample.soft_met &= met;
            }
            if !r.hard || !met {
                let sum = sample.merit.last_mut().unwrap();
                *sum = finite(*sum + squared * r.weight)?;
            }
        }
        Ok(sample)
    }
    // Scalar-only rows outside a variable's dependency list have an exact
    // zero derivative. Do not re-evaluate their geometry or allocate reports.
    fn probe(&mut self, x: &Values, name: &str, sample: &Sample, h: Q) -> Result<Vec<Q>> {
        let scene = self.scene(x)?;
        let mut column = Vec::with_capacity(sample.residual.len());
        for (r, span) in self.graph.constraints.iter().zip(&sample.spans) {
            if !r.needs_scene() && !r.names().any(|key| key == name) {
                column.resize(span.end, ZERO);
                continue;
            }
            r.residual(x, scene.as_ref(), &mut column, &mut self.scratch)
                .map_err(|mut e| {
                    e.message = format!("{} probe {name}: {}", r.id, e.message);
                    e
                })?;
            for i in span.clone() {
                column[i] = finite((column[i] - sample.residual[i]) / h)?;
            }
        }
        Ok(column)
    }
    fn linearize(&mut self, x: &mut Values, axes: &[Axis<'_>], sample: &Sample) -> Result<Step> {
        let mut jacobian = Vec::with_capacity(axes.len());
        for a in axes {
            let here = x[a.name];
            let [lo, hi] = a.range;
            let forward = here + a.probe;
            let next = if forward.is_finite() && forward <= hi {
                forward
            } else {
                let backward = here - a.probe;
                if backward.is_finite() && backward >= lo {
                    backward
                } else if here < hi {
                    hi
                } else {
                    lo
                }
            };
            *x.get_mut(a.name).unwrap() = next;
            let probe = self.probe(x, a.name, sample, finite(next - here)?);
            let column = match probe {
                Err(e) if penetration(&e) => {
                    // At exact contact the forward derivative may lie inside
                    // the other solid. Use the admissible one-sided derivative.
                    let opposite = finite(here - (next - here))?;
                    if !(lo..=hi).contains(&opposite) {
                        return Err(e);
                    }
                    *x.get_mut(a.name).unwrap() = opposite;
                    self.probe(x, a.name, sample, opposite - here)?
                }
                result => result?,
            };
            *x.get_mut(a.name).unwrap() = here;
            jacobian.push(column);
        }
        step(&self.graph.constraints, sample, &jacobian)
    }
    fn solve(&mut self, x: &mut Values, axes: &[Axis<'_>]) -> Result<Value> {
        let mut sample = self.evaluate(x)?;
        let graph = self.graph;
        let rules = &graph.constraints;
        for iteration in 0..=self.budget.iterations {
            let step = self.linearize(x, axes, &sample)?;
            let mut stationary = true;
            for (a, &d) in axes.iter().zip(&step.delta) {
                let here = x[a.name];
                let to = finite(here + d)?.clamp(a.range[0], a.range[1]);
                stationary &= finite(to - here)?.abs()
                    <= here.abs().max(ONE) / q(1_000_000_000_000_000_000u64);
            }
            let diagnostics = || sample.diagnostics(rules);
            if sample.hard_met && (sample.soft_met || stationary) {
                let dof = axes.len() - step.hard_rank;
                let redundant = step.hard_rows.saturating_sub(step.hard_rank);
                let max = rules
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.hard)
                    .map(|(i, _)| sample.error(i))
                    .max()
                    .unwrap_or(ZERO);
                let status = if dof > 0 {
                    "underconstrained"
                } else if redundant > 0 {
                    "overconstrained"
                } else if max == ZERO {
                    "satisfied"
                } else {
                    "within_tolerance"
                };
                return Ok(
                    json!({"status":status,"converged":true,"hard_met":true,"soft_met":sample.soft_met,
                    "stop":if sample.soft_met {"tolerances"} else {"projected_stationary"},
                    "iterations":iteration,"evaluations":self.evaluations,"budget":self.budget,
                    "hard_rank":step.hard_rank,"dof":dof,"redundant_rows":redundant,"max_hard_residual":max,
                    "error_bound":{"scope":"evaluated Q127.128 hard residuals","norm":"max_abs_coordinate","upper":max},
                    "underconstrained":dof>0,"overconstrained":redundant>0,
                    "free":axes.iter().map(|a|a.name).collect::<Vec<_>>(),"constraints":diagnostics()}),
                );
            }
            let budget = self.budget;
            let error = |status, evaluations| {
                failure(status,"no converged constraint solution; native fields unchanged")
                .details(json!({"status":status,"converged":false,"iterations":iteration,"evaluations":evaluations,"budget":budget,"hard_rank":step.hard_rank,"constraints":diagnostics()}))
            };
            if axes.is_empty() {
                return Err(error("conflict", self.evaluations));
            }
            if iteration == self.budget.iterations {
                return Err(error("budget_exceeded", self.evaluations));
            }
            let base = axes.iter().map(|a| x[a.name]).collect::<Vec<_>>();
            let mut fraction = ONE;
            let mut accepted = None;
            for _ in 0..BACKTRACK {
                let mut moved = false;
                for ((a, &start), &d) in axes.iter().zip(&base).zip(&step.delta) {
                    let next = finite(start + d * fraction)?.clamp(a.range[0], a.range[1]);
                    moved |= next != start;
                    *x.get_mut(a.name).unwrap() = next;
                }
                if !moved {
                    break;
                }
                let trial = match self.evaluate(x) {
                    Err(e) if penetration(&e) => {
                        fraction *= MID;
                        continue;
                    }
                    result => result?,
                };
                if trial.merit < sample.merit || (trial.hard_met && trial.soft_met) {
                    accepted = Some(trial);
                    break;
                }
                fraction *= MID;
            }
            sample = accepted.ok_or_else(|| error("not_converged", self.evaluations))?;
        }
        unreachable!()
    }
}
fn penetration(e: &Error) -> bool {
    e.code == "constraint_conflict"
        && e.details
            .as_ref()
            .is_some_and(|d| d["reason"] == "penetration")
}
struct Step {
    delta: Vec<Q>,
    hard_rank: usize,
    hard_rows: usize,
}
// Each tier uses the existing pivoted least-squares engine in the null space
// of all earlier tiers. Residuals include their already predicted displacement.
fn step(rules: &[Rule], sample: &Sample, jacobian: &[Vec<Q>]) -> Result<Step> {
    let n = jacobian.len();
    let mut step = Step {
        delta: vec![ZERO; n],
        hard_rank: 0,
        hard_rows: 0,
    };
    if n == 0 {
        return Ok(step);
    }
    let mut protected = vec![Vec::new(); n];
    let mut start = 0;
    while start < rules.len() {
        let tier = rules[start].tier();
        let end = start + rules[start..].partition_point(|r| r.tier() == tier);
        let mut residual = vec![];
        let mut columns = vec![Vec::new(); n];
        for (offset, r) in rules[start..end].iter().enumerate() {
            let scale = r.weight.sqrt();
            for i in sample.spans[start + offset].clone() {
                let mut value = sample.residual[i];
                let mut active = false;
                for (j, col) in jacobian.iter().enumerate() {
                    value += col[i] * step.delta[j];
                    active |= col[i] != ZERO;
                    columns[j].push(finite(scale * col[i])?);
                }
                if r.hard && active {
                    step.hard_rows += 1;
                }
                residual.push(finite(scale * value)?);
            }
        }
        let result = joint::solve(columns, &protected, &residual)
            .map_err(|e| failure("unverified", e.message))?;
        if rules[start].hard {
            step.hard_rank = result.constrained + result.rank;
        }
        for (d, change) in step.delta.iter_mut().zip(result.delta) {
            *d = finite(*d + change)?;
        }
        if end < rules.len() {
            let range = sample.spans[start].start..sample.spans[end - 1].end;
            for (to, col) in protected.iter_mut().zip(jacobian) {
                to.extend_from_slice(&col[range.clone()]);
            }
        }
        start = end;
    }
    Ok(step)
}

impl Op {
    pub(super) fn run(self, session: &mut Session) -> Result<Value> {
        let Self::SolveConstraints {
            name,
            variables,
            constraints,
            set,
            local,
            budget,
        } = self;
        if name.as_ref().is_some_and(|s| s.trim().is_empty())
            || budget.iterations > MAX_ITERATIONS
            || budget.evaluations > MAX_EVALUATIONS
        {
            return Err(bad("empty graph name or constraint budget over limit"));
        }
        let rev = &session.current;
        let doc = &rev
            .native
            .as_deref()
            .ok_or_else(|| bad("solve_constraints requires native_open"))?
            .doc;
        let create = variables.is_some();
        let graph = match (variables, constraints) {
            (Some(vars), Some(rules)) => {
                if name.as_ref().is_some_and(|k| rev.graphs.contains_key(k)) {
                    return Err(bad(
                        "graph name in use; omit definitions to reuse or choose a new name",
                    ));
                }
                Arc::new(Graph::create(doc, vars, rules)?)
            }
            (None, None) => name
                .as_ref()
                .and_then(|k| rev.graphs.get(k))
                .cloned()
                .ok_or_else(|| {
                    bad("provide variables and constraints or an existing graph name")
                })?,
            _ => return Err(bad("supply variables and constraints together")),
        };
        let (mut x, axes) = graph.inputs(doc, &set, local)?;
        let project = if graph.constraints.iter().any(Rule::needs_scene) {
            let project = rev.project()?;
            project.require_embedded()?;
            Some(project)
        } else {
            None
        };
        let mut system = System {
            graph: &graph,
            project,
            budget,
            evaluations: 0,
            scratch: Scratch::default(),
        };
        let mut result = system.solve(&mut x, &axes)?;
        let mut changes = vec![];
        for (key, v) in &graph.variables {
            if x[key] != number(doc.pointer(&v.pointer).unwrap())? {
                changes.push(native::Change {
                    pointer: v.pointer.clone(),
                    value: json!(x[key]),
                });
            }
        }
        if !changes.is_empty() {
            let mut edit = session.native_edit(changes).map_err(|mut error| {
                // A numerical solution is not a valid edit until native
                // expressions, topology and frozen bindings also accept it.
                let details = error.details.get_or_insert_with(|| Box::new(json!({})));
                if !details.is_object() {
                    **details = json!({"evidence": details.take()});
                }
                details["status"] = json!("unverified");
                details["converged"] = json!(false);
                error
            })?;
            result["changes"] = edit["changes"].take();
            result["rebind_required"] = edit["rebind_required"].take();
        } else {
            result["changes"] = json!([]);
            result["rebind_required"] = json!(false);
            if create && name.is_some() {
                session.revise();
            }
        }
        result["values"] = json!(x);
        result["name"] = json!(name);
        if create && let Some(key) = name {
            Arc::make_mut(&mut session.current)
                .graphs
                .insert(key, graph);
        }
        Ok(result)
    }
}

pub(super) fn describe(_name: &str) -> Value {
    let scalar =
        json!({"oneOf":[{"type":"number"},{"type":"string","description":"variable name"}]});
    let point = json!({"oneOf":[{"type":"string","description":"@part:anchor"},{"type":"array","minItems":3,"maxItems":3,"items":scalar}]});
    let variable = json!({"type":"object","additionalProperties":false,"required":["pointer"],"properties":{
        "pointer":{"type":"string","pattern":"^/(params|parts|templates|instances)/"},
        "locked":{"type":"boolean","default":false},"probe":{"type":"number","exclusiveMinimum":0,"default":ONE/q(1<<26)},
        "range":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}}}});
    let rule = json!({"type":"object","additionalProperties":false,"required":["id","kind"],"properties":{
        "id":{"type":"string","minLength":1},"kind":{"oneOf":kinds()},
        "values":{"type":"array","items":scalar},"points":{"type":"array","items":point},"parts":{"type":"array","items":{"type":"string"}},
        "weight":{"type":"number","exclusiveMinimum":0,"default":1},"priority":{"type":"integer","minimum":0,"maximum":255,"default":0},
        "tolerance":{"type":"number","minimum":0,"default":tolerance()},"hard":{"type":"boolean","default":true}}});
    json!({"description":"Solve native scalar, geometry and assembly constraints; set pins drivers for this solve. Reuse a named graph by omitting variables and constraints.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["op"],"properties":{
            "op":{"const":OPS[0]},"name":{"type":"string","minLength":1},
            "variables":{"type":"object","minProperties":1,"maxProperties":MAX_VARIABLES,"additionalProperties":variable},
            "constraints":{"type":"array","minItems":1,"maxItems":MAX_ROWS,"items":rule},
            "set":{"type":"object","additionalProperties":{"type":"number"}},"local":{"type":"boolean","default":false},
            "budget":{"type":"object","additionalProperties":false,"default":Budget::default(),"properties":{
                "iterations":{"type":"integer","minimum":0,"maximum":MAX_ITERATIONS},"evaluations":{"type":"integer","minimum":0,"maximum":MAX_EVALUATIONS}}}},
            "oneOf":[{"required":["variables","constraints"]},{"required":["name"],"not":{"anyOf":[{"required":["variables"]},{"required":["constraints"]}]}}]},
        "example":{"op":OPS[0],"variables":{"w":{"pointer":"/parts/0/shape/size/0"}},"constraints":[{"id":"width","kind":"fixed_size","values":["w",2]}]},
        "units":"native fields; points and distances in metres, angles in degrees", "preconditions":["native_open","numeric JSON pointers; geometry rules require embedded dependencies"],
        "changes_topology":true,"undoable":true,"error_codes":["invalid_studio","constraint_conflict","constraint_unverified","constraint_not_converged","constraint_budget_exceeded","binding_invalid"],
        "outputSchema":{"type":"object","properties":{
            "status":{"enum":["satisfied","within_tolerance","underconstrained","overconstrained"]},
            "converged":{"const":true},"hard_met":{"const":true},"soft_met":{"type":"boolean"},
            "dof":{"type":"integer"},"hard_rank":{"type":"integer"},"iterations":{"type":"integer"},"evaluations":{"type":"integer"},
            "values":{"type":"object","additionalProperties":{"type":"number"}},"changes":{"type":"array"},"constraints":{"type":"array"},
            "error_bound":{"type":"object"},"rebind_required":{"type":"boolean"}}}})
}
