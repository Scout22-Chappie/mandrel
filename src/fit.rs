//! Author an editable, compact deformation from marked observations.
//! Coordinates are world mm and continuous pixels from the top left.
use crate::fixed::{q as num, *};
use crate::{
    error::{Error, Result},
    scene::Scene,
    script,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_fit", e.to_string())
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
pub enum Lens {
    Perspective { distance_mm: Q, focal_px: Q },
    Ortho { px_per_mm: Q },
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub(crate) target_mm: V3,
    pub(crate) principal_px: V2,
    yaw_deg: Q,
    pitch_deg: Q,
    roll_deg: Q,
    pub(crate) lens: Lens,
    pub calibrated: bool,
}
pub struct Projection {
    pub origin: V3,
    pub right: V3,
    pub down: V3,
    pub back: V3,
    pub focal: Q,
    pub perspective: bool,
    pub principal: V2,
}
impl Camera {
    pub fn projection(&self) -> Result<Projection> {
        let [right, up, back] = V3::AXES.map(|p| {
            p.rotate(V3::Z, self.roll_deg.to_radians())
                .rotate(V3::X, -self.pitch_deg.to_radians())
                .rotate(V3::Y, self.yaw_deg.to_radians())
        });
        let (d, focal, perspective) = match self.lens {
            Lens::Perspective {
                distance_mm,
                focal_px,
            } if distance_mm > ZERO => (distance_mm, focal_px, true),
            Lens::Ortho { px_per_mm } => (ZERO, px_per_mm, false),
            _ => return Err(bad("camera must be in front of its target")),
        };
        let origin = self.target_mm + back * d;
        if ![right, up, back].iter().all(|a| a.is_finite())
            || !origin.is_finite()
            || !self.principal_px.is_finite()
            || !(focal > ZERO && focal.is_finite())
        {
            return Err(bad("invalid camera"));
        }
        Ok(Projection {
            origin,
            right,
            down: -up,
            back,
            focal,
            perspective,
            principal: self.principal_px,
        })
    }
}
impl Projection {
    pub fn unproject(&self, p: V2, depth: Q) -> Result<V3> {
        if self.perspective && depth <= ZERO {
            return Err(bad("point behind camera"));
        }
        let q = (p - self.principal) * (if self.perspective { depth } else { ONE } / self.focal);
        let w = self.origin - self.back * depth + self.right * q.x + self.down * q.y;
        if !w.is_finite() {
            return Err(bad("invalid inverse projection"));
        }
        Ok(w)
    }
    pub fn plane(&self, p: V2, plane: [Q; 4]) -> Result<V3> {
        let [x, y, z, d] = plane;
        let n = V3::new(x, y, z);
        let a = if self.perspective {
            self.origin
        } else {
            self.unproject(p, ZERO)?
        };
        let v = if self.perspective {
            self.unproject(p, ONE)? - a
        } else {
            -self.back
        };
        let t = (d - n.dot(a)) / n.dot(v);
        if !t.is_finite() {
            return Err(bad("singular ray-plane intersection"));
        }
        self.unproject(p, t)
    }
    pub fn project(&self, p: impl Into<V3>) -> Result<(V2, [V3; 2])> {
        let q = p.into() - self.origin;
        let dz = if self.perspective {
            -self.back
        } else {
            V3::ZERO
        };
        let z = if self.perspective { q.dot(dz) } else { ONE };
        if z <= ZERO {
            return Err(bad("landmark behind camera"));
        }
        let scale = self.focal / z;
        let xy = V2::new(self.right.dot(q), self.down.dot(q)) * scale;
        let j = [
            self.right * scale - dz * (xy.x / z),
            self.down * scale - dz * (xy.y / z),
        ];
        if !(xy.is_finite() && j.iter().all(|v| v.is_finite())) {
            return Err(bad("non-finite projection"));
        }
        Ok((xy + self.principal, j))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    pixel: V2,
    weight: Q,
    normal: Option<V2>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    id: String,
    image: PathBuf,
    camera: Camera,
    #[serde(default)]
    holdout: bool,
    marks: BTreeMap<String, Option<Mark>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    part_id: String,
    views: Vec<View>,
    #[serde(default)]
    vertices: BTreeMap<String, usize>,
    radius_mm: Q,
    prior_px_per_mm: Q,
    max_offset_mm: Q,
    metric_scale_known: bool,
}
fn marks<'a>(
    s: &'a Scene,
    part: &str,
) -> Result<(&'a crate::scene::Part, BTreeMap<String, usize>)> {
    let p = s
        .parts
        .iter()
        .find(|p| p.id == part)
        .ok_or_else(|| bad(format!("unknown part {part}")))?;
    let ids = match part {
        "head" if s.portrait.is_some() => s.facial_points.clone(),
        "anatomy" if s.human.is_some() => s.human.as_ref().unwrap().vertices.clone(),
        _ => BTreeMap::new(),
    };
    Ok((p, ids))
}
fn placement(part: &crate::scene::Part) -> (Matrix3, V3) {
    (part.world.basis, part.world.origin)
}
fn point(p: &crate::scene::Part, id: usize) -> Result<V3> {
    let &v = p
        .mesh
        .positions
        .get(id)
        .ok_or_else(|| bad(format!("vertex {id} out of range")))?;
    let (matrix, t) = placement(p);
    Ok((matrix * v + t) * num(1000))
}
pub fn landmarks(path: &Path, part: &str) -> Result<Value> {
    let s = Scene::load(path, &Default::default())?;
    let (p, ids) = marks(&s, part)?;
    let mut out = json!({});
    for (id, v) in ids {
        out[id] = json!({"vertex":v,"world_mm":point(p,v)?})
    }
    Ok(json!({"landmarks":out,"vertices":p.mesh.positions.len(),"part_id":part}))
}
struct Observation<'a> {
    view: &'a View,
    camera: Projection,
}
impl Mark {
    fn residual(&self, r: V2, j: [V3; 2]) -> [(Q, V3); 2] {
        if let Some(n) = self.normal {
            [(r.dot(n), j[0] * n.x + j[1] * n.y), (ZERO, V3::ZERO)]
        } else {
            [(r.x, j[0]), (r.y, j[1])]
        }
    }
}
// Damped Gauss-Newton around the authored shape. A single ray cannot
// determine depth. The prior fixes the corresponding null space.
fn solve(origin: V3, id: &str, views: &[Observation], reg: Q) -> Result<Option<(V3, bool)>> {
    let mut p = origin;
    let mut constrained = false;
    for _ in 0..16 {
        let mut h = Matrix3::ZERO;
        let mut b = (origin - p) * reg;
        for o in views.iter().filter(|o| !o.view.holdout) {
            let Some(Some(m)) = o.view.marks.get(id) else {
                continue;
            };
            let (q, j) = o.camera.project(p)?;
            for (r, g) in m.residual(m.pixel - q, j) {
                h += Matrix3::from_cols(g * g.x, g * g.y, g * g.z) * m.weight;
                b += g * (m.weight * r);
            }
        }
        if h == Matrix3::ZERO {
            return Ok(None);
        }
        let trace = h.0[0].x + h.0[1].y + h.0[2].z;
        constrained = h.determinant() > (num(1) / num(1000000u128)) * trace.powi(3);
        let step = (h + Matrix3::IDENTITY * reg).solve(b);
        if !step.is_finite() {
            return Err(bad(format!("singular system at {id}")));
        }
        p += step;
        if step.length() < (num(1) / num(10000000u128)) {
            break;
        }
    }
    Ok(Some((p, constrained)))
}
pub fn fit(source: &Path, file: &Path, out: &Path) -> Result<Value> {
    if source.parent() != out.parent()
        || [source, file].contains(&out)
        || out.extension().is_none_or(|x| x != "json")
    {
        return Err(bad("write a separate JSON in the project directory"));
    }
    let mut doc = script::document(source)?;
    let job: Job = serde_json::from_slice(&script::read(file)?).map_err(bad)?;
    if !(job.radius_mm > ZERO
        && job.max_offset_mm > ZERO
        && job.prior_px_per_mm >= (num(1) / num(100000u128))
        && job.prior_px_per_mm <= num(10000))
    {
        return Err(bad(
            "expected positive radius and offset limit, prior in 1e-5..1e4",
        ));
    }
    let s = Scene::load(source, &Default::default())?;
    let (part, mut labels) = marks(&s, &job.part_id)?;
    for (id, v) in job.vertices {
        crate::scene::check_id(&id)?;
        point(part, v)?;
        if labels.insert(id.clone(), v).is_some() {
            return Err(bad(format!("duplicate landmark {id}")));
        }
    }
    let mut obs = Vec::new();
    let mut ids = BTreeSet::new();
    let mut audit = json!({});
    for view in &job.views {
        crate::scene::check_id(&view.id)?;
        if audit.get(&view.id).is_some() {
            return Err(bad("duplicate camera id"));
        }
        let image = file.parent().unwrap().join(&view.image);
        let (w, h, _, hash) = crate::sample::read(&image, false, None)?;
        let camera = view.camera.projection()?;
        let mut visible = 0;
        for (key, mark) in &view.marks {
            if !labels.contains_key(key) {
                return Err(bad(format!("unknown landmark {key}")));
            }
            if let Some(m) = mark {
                if !(m.pixel.min_element() >= ZERO
                    && m.pixel.x < num(w)
                    && m.pixel.y < num(h)
                    && m.weight > ZERO
                    && m.weight <= ONE)
                    || m.normal
                        .is_some_and(|v| (v.length() - ONE).abs() > (num(1) / num(100000u128)))
                {
                    return Err(bad(format!("{}: invalid mark {key}", view.id)));
                }
                ids.insert(key.clone());
                visible += 1;
            }
        }
        if visible == 0 {
            return Err(bad(format!("{}: no visible points", view.id)));
        }
        audit[&view.id] = json!({"holdout":view.holdout,"calibrated":view.camera.calibrated,"dimensions":[w,h],"image_hash":format!("{hash:016x}"),"visible":visible});
        obs.push(Observation { view, camera })
    }
    let (matrix, t) = placement(part);
    let mut pairs = Vec::new();
    let mut points = json!({});
    for id in &ids {
        let a = point(part, labels[id])?;
        if let Some((b, full)) = solve(a, id, &obs, job.prior_px_per_mm.powi(2))? {
            if b.distance(a) > job.max_offset_mm {
                return Err(bad(format!(
                    "{id}: displacement {} mm exceeds limit",
                    b.distance(a)
                )));
            }
            pairs.push([a, b].map(|p| matrix.solve(p - t * num(1000))));
            points[id] = json!({"full_rank":full,"target_mm":b,"origin_mm":a});
        }
    }
    if pairs.is_empty() {
        return Err(bad("no visible fitting observations"));
    }
    let host = match job.part_id.as_str() {
        "head" if s.portrait.is_some() => &mut doc["portrait"],
        "anatomy" if s.human.is_some() => &mut doc["humanoid"],
        id => {
            let shape = &mut doc["parts"]
                .as_array_mut()
                .and_then(|a| a.iter_mut().find(|p| p["part_id"] == id))
                .ok_or_else(|| bad("expected a generated body or an explicit subdivision part"))?["shape"];
            match shape["type"].as_str() {
                Some("subdiv") => &mut shape["cage"],
                Some("anatomical_loft") => shape,
                _ => return Err(bad("target needs an editable subdivision surface")),
            }
        }
    };
    host.as_object_mut()
        .ok_or_else(|| bad("expected shape object"))?
        .entry("warps")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| bad("expected warps array"))?
        .push(json!({"radius_mm":job.radius_mm,"landmarks":pairs}));
    let data = serde_json::to_vec_pretty(&doc).map_err(bad)?;
    let result = Scene::from_source(script::expand(out, data.clone())?, out, &Default::default())?;
    let (fitted, _) = marks(&result, &job.part_id)?;
    if fitted.mesh.positions.len() != part.mesh.positions.len() {
        return Err(bad("vertex correspondence changed"));
    }
    crate::edit::intersections(&fitted.mesh).map_err(|e| e.part(&job.part_id))?;
    for o in obs {
        let mut initial = ZERO;
        let mut sum = ZERO;
        let mut n = 0;
        let mut residuals = json!({});
        for (id, m) in &o.view.marks {
            let Some(m) = m else { continue };
            let error = |p: &crate::scene::Part| -> Result<Q> {
                let (x, j) = o.camera.project(point(p, labels[id])?)?;
                Ok(m.residual(m.pixel - x, j).iter().map(|v| v.0 * v.0).sum())
            };
            initial += error(part)?;
            let r = error(fitted)?;
            sum += r;
            n += 1;
            residuals[id] = json!(r.sqrt());
        }
        let a = &mut audit[&o.view.id];
        a["before_rms_px"] = json!((initial / num(n)).sqrt());
        a["rms_px"] = json!((sum / num(n)).sqrt());
        a["residual_px"] = residuals;
    }
    std::fs::write(out, data).map_err(|e| Error::file(out, e))?;
    Ok(
        json!({"project":out,"observations":audit,"landmarks":points,"metric_scale_known":job.metric_scale_known,"unobserved":"estimated_from_prior"}),
    )
}
