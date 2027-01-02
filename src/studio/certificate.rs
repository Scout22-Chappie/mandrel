//! Additional proof for registered solids, including unequal tessellations.
//! The original topology and modification budget are explicit contract inputs.
use super::*;
use crate::fixed::*;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Budget {
    pub key: Key,
    volume_mm3: [Q; 2],
    depth_span_mm: [Q; 2],
    max_displacement_mm: Q,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Baseline {
    pub budget: Budget,
    #[serde(with = "super::numeric::points")]
    original_mm: Vec<V3>,
    faces: Vec<[usize; 3]>,
}
fn invalid(s: impl Into<String>) -> Error {
    Error::new("precision_unverified", s)
}
impl Budget {
    pub fn capture(self, rev: &Revision) -> Result<Baseline> {
        for [lo, hi] in [self.volume_mm3, self.depth_span_mm] {
            if lo <= ZERO || hi < lo {
                return Err(bad("positive ordered physical ranges required"));
            }
        }
        if self.max_displacement_mm < ZERO {
            return Err(bad("negative displacement budget"));
        }
        let g = rev.src()?.geometry(self.key, &rev.changes)?;
        if !g.removed.is_empty() {
            return Err(bad("register compact topology"));
        }
        blockout::solid(&g)?;
        Ok(Baseline {
            budget: self,
            original_mm: g.points.into_iter().collect(),
            faces: g.faces,
        })
    }
}
impl Baseline {
    pub fn check(&self, rev: &Revision) -> Result<Value> {
        let src = rev.src()?;
        let spec = &self.budget;
        let g = src.geometry(spec.key, &rev.changes)?;
        let world = src.world(spec.key.node)?;
        let camera = rev.view.camera()?.projection()?;
        if g.points.len() != self.original_mm.len()
            || g.faces != self.faces
            || !g.removed.is_empty()
        {
            return Err(invalid("topology differs from registered solid"));
        }
        let mut min = Q::MAX;
        let mut max = -Q::MAX;
        let mut displacement = ZERO;
        let mut points = Vec::with_capacity(g.points.len());
        for (&p, &base) in g.points.iter().zip(&self.original_mm) {
            let v = p;
            displacement = displacement.max(world.transform_vector3(v - base).length());
            let pos = world.transform_point3(v);
            points.push(pos);
            let depth = (camera.origin - pos).dot(camera.back);
            min = min.min(depth);
            max = max.max(depth);
        }
        let volume = blockout::solid_at(&g, &points)?;
        let span = max - min;
        let metrics = json!({"key":spec.key,"volume_mm3":volume,"span_mm":span,"displacement_mm":displacement,"budget":spec});
        if !(spec.volume_mm3[0]..=spec.volume_mm3[1]).contains(&volume)
            || !(spec.depth_span_mm[0]..=spec.depth_span_mm[1]).contains(&span)
            || displacement > spec.max_displacement_mm
        {
            return Err(Error::new(
                "constraint_conflict",
                "registered solid outside physical budget",
            )
            .details(metrics));
        }
        Ok(metrics)
    }
}
// Construct a monotone witness from both sets of breakpoints. Every
// intervening pair of spans is linear in the same parameter. Thus endpoint
// maxima suffice even when one source edge corresponds to multiple segments.
fn knots(p: &[V2]) -> Result<Vec<Q>> {
    let mut u = vec![ZERO];
    let mut length = ZERO;
    for ab in p.windows(2) {
        length += ab[0].distance(ab[1]);
        u.push(length)
    }
    if length == ZERO {
        return Err(invalid("singular correspondence parameter"));
    }
    for t in &mut u {
        *t /= length
    }
    if !length.is_finite() || length == ZERO || u.windows(2).any(|w| w[1] <= w[0]) {
        return Err(invalid("singular correspondence parameter"));
    }
    Ok(u)
}
pub(super) fn ordered(a: &[V2], b: &[V2]) -> Result<Q> {
    let x = knots(a)?;
    let y = knots(b)?;
    let mut maximum = num(0);
    for &t in x.iter().chain(&y) {
        let e = subpixel::ordered_error(a, &x, b, &y, t)?;
        if !e.is_finite() {
            return Err(invalid("nonfinite ordered residual"));
        }
        maximum = maximum.max(e)
    }
    Ok(maximum)
}
pub(super) fn registered(rev: &Revision, report: &Value) -> Result<Value> {
    let task = rev.view.contract()?;
    let src = rev.src()?;
    let camera = rev.view.camera()?.projection()?;
    if !rev.view.camera()?.calibrated
        || [
            "skins",
            "animations",
            "extensionsUsed",
            "extensionsRequired",
        ]
        .iter()
        .any(|k| {
            src.doc.get(k).is_some()
                && !(task.pose.is_some() && matches!(*k, "skins" | "animations"))
        })
        || src.doc["scenes"].as_array().is_none_or(|s| s.len() != 1)
        || src.doc["buffers"].as_array().is_none_or(|s| s.len() != 1)
        || src.doc["buffers"][0].get("uri").is_some()
    {
        return Err(invalid(
            "registered solids require static self-contained geometry and calibrated camera",
        ));
    }
    let keys = task
        .view
        .solids
        .iter()
        .map(|s| s.budget.key)
        .collect::<BTreeSet<_>>();
    if keys.len() != task.keys.len() || keys.iter().copied().ne(task.keys.iter().copied()) {
        return Err(invalid("register every reachable solid"));
    }
    let mut sections = vec![];
    for solid in &task.view.solids {
        let key = solid.budget.key;
        let mut check = solid.check(rev)?;
        let g = src.geometry(key, &rev.changes)?;
        let matrix = src.world(key.node)?;
        let mut p = vec![];
        let mut projection = num(0);
        for &v in &g.points {
            let q = matrix.transform_point3(v) - camera.origin;
            let z = if camera.perspective {
                -q.dot(camera.back)
            } else {
                ONE
            };
            p.push(
                camera.principal
                    + V2::new(q.dot(camera.right), q.dot(camera.down)) * camera.focal / z,
            );
            projection = projection.max(subpixel::projection_error(
                &camera,
                matrix,
                v,
                *p.last().unwrap(),
            )?);
        }
        let mut front_area = num(0);
        for &f in &g.faces {
            let [u, v, w] = f.map(|i| p[i]);
            front_area += (-(v - u).perp_dot(w - u) * MID).max(ZERO);
        }
        let mut arms = vec![];
        let mut projected = ZERO;
        let mut components = 0;
        for r in report["curves"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["key"] == json!(key))
        {
            let id = r["id"].as_str().unwrap();
            let l = rev.view.line(id)?;
            if src.doc["nodes"][key.node]["name"] != l.part {
                return Err(invalid(format!("{id} part identity changed")));
            }
            let vertices: Vec<usize> =
                serde_json::from_value(r["model_vertices"].clone()).map_err(bad)?;
            let mut actual: Vec<_> = vertices.iter().map(|&i| p[i]).collect();
            let mut target = l.points_px.clone();
            if l.closed {
                let sign = if l.role == "outer" {
                    components += 1;
                    ONE
                } else {
                    -ONE
                };
                projected += sign * redline::area(&actual).abs();
                let b = &rev.view.bindings[id];
                let start = vertices
                    .iter()
                    .position(|&v| v == b.vertices[0])
                    .ok_or_else(|| invalid("missing ordered first station"))?;
                actual.rotate_left(start);
                if redline::area(&actual) * redline::area(&target) < ZERO {
                    actual[1..].reverse()
                }
                actual.push(actual[0]);
                target.push(target[0]);
            }
            let d = ordered(&target, &actual)?;
            if ((d + l.approximation_px).next_up() + projection).next_up() > task.limit_px {
                return Err(invalid(format!("ordered correspondence unproved {id}"))
                    .details(json!({"ordered_px":d})));
            }
            arms.push(json!({"id":id,"ordered_max_px":d}))
        }
        if components != 1
            || projected <= ZERO
            || (front_area - projected).abs() > front_area * (num(1) / num(1000000000u128))
        {
            return Err(invalid("overlapping projected layers or wrong components"));
        }
        check["projected_area_px2"] = json!(projected);
        check["correspondence"] = json!(arms);
        sections.push(check)
    }
    Ok(json!({"solids":sections}))
}
