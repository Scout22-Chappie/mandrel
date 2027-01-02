//! CLI acceptance lives above mesh construction. Internal cutter stock and
//! isolated material coupons still use the same geometry and UV invariants.
use crate::fixed::{q as num, *};
use crate::{
    error::{Error, Result},
    maps::Maps,
    mesh::Shape,
    scene::{Part, Scene},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Production,
    Character,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub part_id: String,
    #[serde(default)]
    pub charts: Vec<u32>,
}
pub fn raw_cages(root: &serde_json::Map<String, Value>) -> Result<()> {
    let character = root.get("grade").and_then(Value::as_str) == Some("character")
        || root.contains_key("skeleton")
        || root.contains_key("humanoid");
    {
        fn visit(v: &Value, part: &str, total: &mut usize, character: bool) -> Result<()> {
            match v {
                Value::Object(fields) => {
                    let id = fields
                        .get("part_id")
                        .and_then(Value::as_str)
                        .unwrap_or(part);
                    if (character
                        || fields.get("type").is_some_and(|t| t == "control_cage")
                        || fields.contains_key("levels"))
                        && let Some(Value::Array(points)) = fields.get("positions")
                    {
                        *total += points.len();
                        if points.len() > 512 || *total > 1536 {
                            return Err(Error::new("perfunctory_geometry","oversized raw cage; use compact subdivision controls").part(id)
                                .details(json!({"positions":points.len(),"total":total,"part_limit":512,"total_limit":1536})));
                        }
                    }
                    for child in fields.values() {
                        visit(child, id, total, character)?;
                    }
                }
                Value::Array(children) => {
                    for child in children {
                        visit(child, part, total, character)?;
                    }
                }
                _ => {}
            }
            Ok(())
        }
        let mut total = 0;
        for v in root.values() {
            visit(v, "scene", &mut total, character)?;
        }
    }
    Ok(())
}
pub fn primitive(s: &Shape) -> bool {
    match s {
        Shape::Ffd { source, .. } => return primitive(source),
        Shape::Csg { left, right, .. } => return primitive(left) || primitive(right),
        _ => {}
    }
    matches!(
        s,
        Shape::Sphere { .. }
            | Shape::Cylinder {
                bevel: None,
                socket: None,
                ..
            }
            | Shape::Cone { .. }
            | Shape::Box { bevel: None, .. }
    )
}
pub fn formal(s: &Scene) -> bool {
    s.groomed()
        || s.grade.is_some()
        || !s.regions.is_empty()
        || s.parts
            .iter()
            .zip(&s.bare)
            .any(|(p, &bare)| bare && p.mesh.triangles.len() >= 4000)
        || s.parts.len() > 4
        || s.parts
            .iter()
            .map(|p| p.mesh.triangles.len())
            .sum::<usize>()
            >= 60000
}
fn entropy(hist: &[u64]) -> Q {
    let n = num(hist.iter().sum::<u64>());
    hist.iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = num(c) / n;
            -p * p.log2()
        })
        .sum()
}
fn cotton_limit() -> Q {
    ONE / num(10)
}
fn measure(value: &Value) -> Result<Q> {
    serde_json::from_value(value.clone()).map_err(|e| {
        Error::new(
            "precision_unverified",
            format!("invalid scalar metric {value}: {e}"),
        )
    })
}

pub(crate) fn cloth_strain(p: &crate::scene::Part, f: &crate::cloth::FabricData) -> Result<Value> {
    let (peak, result) = crate::cloth::strain::audit(p, f)?;
    if peak > crate::fixed::ONE / crate::fixed::q(10) {
        return Err(Error::new(
            "excessive_cloth_strain",
            format!("{}: main yarn strain {peak} > {}", p.id, cotton_limit()),
        )
        .part(&p.id)
        .details(result));
    }
    Ok(result)
}

pub fn sculpt(s: &Scene) -> Result<Value> {
    use crate::contact::Solid;
    let mut fields = BTreeMap::new();
    // Card intersections with colliders are audited as open surfaces in
    // hair::geometry. Adjacent locks may overlap and have no solid interior.
    let mut solids = vec![];
    for (i, p) in s.parts.iter().enumerate().filter(|(_, p)| {
        p.mesh.hair.is_none()
            && s.portrait
                .as_ref()
                .and_then(|b| b.wearer.as_ref())
                .is_none_or(|w| p.id.starts_with(&w.footwear) || p.id.starts_with("leg_"))
    }) {
        if let Some(m) = &p.mesh.sdf {
            let stretch = measure(&s.uv.metrics[i]["stretch_mean"])?;
            if !(stretch <= (num(115) / num(100))
                && m.connected_solids == 1
                && m.edge_cv <= (crate::fixed::q(34) / crate::fixed::q(100))
                && m.min_normal_alignment > crate::fixed::ZERO
                && m.p99_edge_altitude_ratio <= crate::fixed::q(4)
                && p.aspect <= crate::fixed::q(8)
                && m.max_residual_mm <= (crate::fixed::q(1) / crate::fixed::q(10000)))
            {
                return Err(Error::new(
                    "sdf_quality",
                    format!("mean stretch {stretch}, ratio {}, {m:?}", p.aspect),
                )
                .part(&p.id));
            }
            fields.insert(&p.id, m);
        }
        let body = Solid::garment(p, p.positions().collect());
        solids.push((body, &p.id));
        let current = &solids.last().unwrap().0;
        for (b, name) in &solids {
            if s.anatomy.is_some() && p.id != **name {
                continue;
            }
            if let Some(w) = current.penetration(b) {
                return Err(Error::new(
                    "sculpt_penetration",
                    format!("{} vs {} at {} mm", p.id, name, w * crate::fixed::q(1000)),
                )
                .part(&p.id));
            }
        }
    }
    let n = solids.len();
    if s.anatomy.is_some() {
        return Ok(json!({"fields":fields,"self_checks":n,"pairs":"anatomy"}));
    }
    Ok(json!({"fields":fields,"self_checks":n,"pair_checks":n*(n-1)/2,"penetrations":0}))
}

// Normal variation per millimetre on the anterior cheek. Measure both
// tails and the largest individual jump so a narrow ridge cannot hide in
// a smooth region. Rebuild normals from topology, before normal mapping.
fn facial_curvature(mesh: &crate::mesh::Mesh) -> Result<Value> {
    use crate::fixed::*;
    let ns = crate::subdiv::normals(mesh)?;
    let mut stats = json!({});
    for (zone, y0, y1, min_x, max_x) in [
        (
            "infraorbital",
            -num(19),
            -(num(80) / num(10)),
            num(22),
            num(52),
        ),
        ("malar", -num(42), -num(19), num(25), num(55)),
    ] {
        let mut values = Vec::new();
        let mut worst = (ZERO, V3::ZERO);
        for t in &mesh.triangles {
            for k in 0..3 {
                let i = t.indices[k] as usize;
                let j = t.indices[(k + 1) % 3] as usize;
                if j <= i {
                    continue;
                }
                let (a, b) = (mesh.positions[i] * num(1000), mesh.positions[j] * num(1000));
                let p = (a + b) * MID;
                if p.z < num(74) || !(min_x..max_x).contains(&p.x.abs()) || !(y0..y1).contains(&p.y)
                {
                    continue;
                }
                let curvature = ns[i].distance(ns[j]) / a.distance(b);
                if !curvature.is_finite() {
                    return Err(Error::new(
                        "facial_curvature_spike",
                        "non-finite local curvature",
                    ));
                }
                if curvature > worst.0 {
                    worst = (curvature, p)
                }
                values.push(curvature);
            }
        }
        if values.len() < 100 {
            return Err(Error::new(
                "perfunctory_face",
                format!("insufficient {zone} samples"),
            ));
        }
        values.sort_unstable();
        let p99 = values[values.len() * 99 / 100];
        let audit = json!({"edges":values.len(),"p99_per_mm":p99,"peak_per_mm":worst.0,"position_mm":worst.1});
        // Keep sustained bends above a 6.7 mm radius and isolated
        // peaks above ~3.1 mm on the smooth skin band.
        if p99 > (num(15) / num(100)) || worst.0 > (num(32) / num(100)) {
            return Err(Error::new(
                "facial_curvature_spike",
                format!("{zone}: p99 {p99}, peak {} /mm at {}", worst.0, worst.1),
            )
            .part("head")
            .details(audit));
        }
        stats[zone] = audit;
    }
    Ok(stats)
}

#[test]
fn reject_infraorbital_spike() {
    let mut s = Scene::load(
        std::path::Path::new("models/head_01_east_asian_portrait/portrait.json"),
        &crate::params::Values::new(),
    )
    .unwrap();
    let mesh = &mut s.parts.iter_mut().find(|p| p.id == "head").unwrap().mesh;
    facial_curvature(mesh).unwrap();
    use crate::fixed::*;
    let center = V3::new(num(34), -num(12), num(96)) / num(1000);
    let p = mesh
        .positions
        .iter_mut()
        .min_by(|a, b| a.distance_squared(center).cmp(&b.distance_squared(center)))
        .unwrap();
    p.z += num(4) / num(1000);
    assert_eq!(
        facial_curvature(mesh).unwrap_err().code,
        "facial_curvature_spike"
    );
}

// Used by both the compatibility gate and scoped BRDF diversity rules.
pub(crate) fn brdf_count<'a>(s: &Scene, parts: impl Iterator<Item = &'a Part>) -> usize {
    let mut slots = vec![];
    for p in parts {
        let m = &s.materials[p.material];
        let signature = [
            m.roughness,
            m.metallic,
            m.opacity,
            m.clearcoat.as_ref().map_or(ZERO, |c| c.factor),
        ];
        if slots.iter().all(|other: &[Q; 4]| {
            other
                .iter()
                .zip(signature)
                .map(|(x, y)| (*x - y).powi(2))
                .sum::<Q>()
                >= (num(75) / num(1000)) * (num(75) / num(1000))
        }) {
            slots.push(signature);
        }
    }
    slots.len()
}

pub fn geometry(s: &Scene) -> Result<Value> {
    for material in &s.materials {
        if let Some(f) = &material.finish
            && (matches!(f.pattern, crate::material::Pattern::Veins) && material.emissive == [0; 3]
                || matches!(f.pattern, crate::material::Pattern::Chitin)
                    && material
                        .clearcoat
                        .as_ref()
                        .is_none_or(|c| c.factor == crate::fixed::ZERO))
        {
            return Err(Error::new(
                "perfunctory_materials",
                format!(
                    "{}: veins require emission, chitin requires clearcoat",
                    material.id
                ),
            )
            .part(&material.id));
        }
    }
    let character = s.grade == Some(Grade::Character);
    let vertices: usize = s.parts.iter().map(|p| p.mesh.positions.len()).sum();
    let triangles: usize = s.parts.iter().map(|p| p.mesh.triangles.len()).sum();
    let fail = |id: &str, msg: String| Error::new("perfunctory_geometry", msg).part(id);
    let biggest = s
        .parts
        .iter()
        .max_by_key(|p| p.mesh.positions.len())
        .unwrap();
    let (min_v, min_t) = if character {
        (30000, 60000)
    } else {
        (2000, 4000)
    };
    if vertices < min_v || triangles < min_t {
        return Err(fail(
            &biggest.id,
            format!("shared vertices {vertices}/{min_v}, triangles {triangles}/{min_t}"),
        ));
    }
    let mut raw = ZERO;
    let mut total = ZERO;
    let mut worst = (ZERO, 0);
    let mut hist = [0u64; 32];
    let mut variation = [ZERO; 2];
    let mut regions = BTreeMap::new();
    let mut densities = BTreeMap::new();
    let mut active_total = 0;
    for (i, p) in s.parts.iter().enumerate() {
        let pos: Vec<_> = p.positions().collect();
        let mut area = vec![ZERO; pos.len()];
        let mut curvature = vec![ZERO; pos.len()];
        let mut normals = vec![V3::ZERO; pos.len()];
        let mut links = vec![vec![]; pos.len()];
        let mut local = ZERO;
        for t in &p.mesh.triangles {
            let [a, b, c] = t.indices.map(|v| pos[v as usize]);
            let cross = (b - a).cross(c - a);
            let da = cross.length() / num(6);
            local += num(3) * da;
            for j in 0..3 {
                let v = t.indices[j] as usize;
                let w = t.indices[(j + 1) % 3] as usize;
                area[v] += da;
                normals[v] += cross;
                links[v].push(w);
            }
        }
        total += local;
        if s.bare[i] {
            raw += local;
            if local > worst.0 {
                worst = (local, i);
            }
        }
        for n in &mut normals {
            *n = n.normalize();
        }
        // Divergence of the normal field integrated on each triangle.
        for t in &p.mesh.triangles {
            let [a, b, c] = t.indices.map(|v| pos[v as usize]);
            let [u, v, w] = t.indices.map(|i| normals[i as usize]);
            let n = (b - a).cross(c - a).normalize();
            let h = ((v - u).dot((c - a).cross(n)) + (w - u).dot(n.cross(b - a))) / num(12);
            for id in t.indices {
                curvature[id as usize] += h;
            }
        }
        let scale = local.sqrt();
        let mut active = vec![false; pos.len()];
        for v in 0..pos.len() {
            let h = curvature[v] / area[v] * scale;
            let bin = (num(16) + h.signum() * (ONE + h.abs()).log2() * TWO)
                .floor()
                .clamp(ZERO, num(31))
                .int() as usize;
            hist[bin] += 1;
            let mut fine = ZERO;
            let mut coarse = ZERO;
            for &w in &links[v] {
                fine = fine.max(normals[v].distance(normals[w]));
                for &u in &links[w] {
                    coarse = coarse.max(normals[v].distance(normals[u]));
                }
            }
            variation[0] += fine;
            variation[1] += coarse;
            active[v] = fine > (num(12) / num(1000)) && coarse > (num(2) / num(100));
            active_total += usize::from(active[v]);
        }
        for (name, r) in &s.regions {
            if r.part_id != p.id {
                continue;
            }
            let mut shared = BTreeSet::new();
            let mut surface = ZERO;
            for (t, uv) in p.mesh.triangles.iter().zip(&s.uv.parts[i]) {
                if r.charts.is_empty() || r.charts.contains(&uv.island) {
                    shared.extend(t.indices.into_iter().filter(|&v| active[v as usize]));
                    let [a, b, c] = t.indices.map(|v| pos[v as usize]);
                    surface += (b - a).cross(c - a).length() * MID;
                }
            }
            if surface <= ZERO || !surface.is_finite() {
                return Err(fail(name, "empty region surface".to_owned()));
            }
            densities.insert(name.as_str(), num(shared.len()) / surface);
            regions.insert(name.as_str(),json!({"effective_vertices":shared.len(),"surface":surface,"density":num(shared.len())/surface}));
        }
    }
    let fraction = raw / total;
    let bits = entropy(&hist);
    let [fine, coarse] = variation.map(|x| x / num(vertices));
    let limit = if character {
        num(15) / num(100)
    } else {
        num(95) / num(100)
    };
    if fraction > limit {
        return Err(fail(
            &s.parts[worst.1].id,
            format!("bare primitive surface ratio {fraction:.6} > {limit}"),
        )
        .details(json!({"bare_area_ratio":fraction,"entropy":bits})));
    }
    if bits < if character { TWO } else { num(65) / num(100) }
        || fine < (num(9) / num(1000))
        || coarse < (num(16) / num(1000))
        || active_total < min_v / 2
    {
        return Err(fail(
            &biggest.id,
            format!(
                "ineffective subdivision: entropy {bits}, normal changes {fine}/{coarse}, active {active_total}"
            ),
        ));
    }
    if character {
        let mut assigned = BTreeMap::new();
        let mut requirements = vec![];
        if let Some(anatomy) = &s.anatomy {
            anatomy.require_regions(s, &mut requirements)?;
        } else if s.portrait.is_some() {
            requirements.extend([
                ("head", 12000, num(50000)),
                ("iris_L", 1200, num(20000)),
                ("iris_R", 1200, num(20000)),
                ("ear_L", 1200, num(20000)),
                ("ear_R", 1200, num(20000)),
            ]);
        } else {
            requirements.push(("head", 3500, num(30000)));
        }
        if s.anatomy.is_none() && s.portrait.as_ref().is_none_or(|p| p.wearer.is_some()) {
            requirements.extend([
                ("torso", 2000, num(3000)),
                ("hand_l", 1200, num(20000)),
                ("hand_r", 1200, num(20000)),
                ("garment", 3500, num(2200)),
            ]);
        }
        for (name, min, density) in requirements {
            let Some(stat) = regions.get(name) else {
                return Err(fail(name, format!("missing region {name}")));
            };
            let region = &s.regions[name];
            let i = s
                .parts
                .iter()
                .position(|p| p.id == region.part_id)
                .expect("measured region");
            let keys = s.uv.parts[i]
                .iter()
                .map(|f| f.island)
                .collect::<BTreeSet<_>>();
            if region.charts.iter().any(|c| !keys.contains(c)) {
                return Err(fail(&region.part_id, format!("unknown UV chart in {name}")));
            }
            for chart in keys
                .into_iter()
                .filter(|c| region.charts.is_empty() || region.charts.contains(c))
            {
                if let Some(other) = assigned.insert((i, chart), name) {
                    return Err(fail(
                        &region.part_id,
                        format!("chart {chart} reused for {other} and {name}"),
                    ));
                }
            }
            if stat["effective_vertices"].as_u64().unwrap() < min || densities[name] < density {
                return Err(fail(
                    &s.regions[name].part_id,
                    format!("{name} needs {min} effective vertices and {density}/m²"),
                )
                .details(stat.clone()));
            }
        }
    }
    let slots = brdf_count(s, s.parts.iter());
    let min = if character { 6 } else { 2 };
    if slots < min {
        return Err(Error::new(
            "perfunctory_materials",
            format!("{slots} distinct used BRDF slots, need {min}"),
        )
        .part(&biggest.id));
    }
    // Stochastic variation alone is not evidence of a structured finish.
    // Uniform materials can coexist with authored surfaces under the same
    // geometry, BRDF and real texel requirements.
    for p in &s.parts {
        let m = &s.materials[p.material];
        if let Some(g) = &m.graph {
            use crate::graph::Node::*;
            let noise = g.nodes.values().any(|n| {
                matches!(
                    n,
                    Noise { .. } | Fbm { .. } | Streak { .. } | Voronoi { .. }
                )
            });
            let design = g.nodes.values().any(|n| {
                matches!(
                    n,
                    Stroke { .. }
                        | Sample { .. }
                        | PhotoBlend { .. }
                        | Distance { .. }
                        | Tile { .. }
                        | PanelGrid { .. }
                        | HexGrid { .. }
                        | Sdf2d { .. }
                        | Stencil { .. }
                        | Wave { .. }
                        | Curvature
                        | Thickness
                        | Elevation
                        | SurfaceNormal
                )
            });
            if noise && !design && m.finish.is_none() {
                return Err(Error::new(
                    "perfunctory_materials",
                    "unstructured noise is the only source of variation",
                )
                .part(&p.id)
                .details(json!({"material":m.id})));
            }
        }
    }
    let mut report = json!({"grade":if character{"character"}else{"production"},"vertices":vertices,"triangles":triangles,"active":active_total,"bare_area_ratio":fraction,"curvature_histogram":hist,"entropy":bits,"normal_change":[fine,coarse],"regions":regions,"brdf_count":slots});
    if s.groomed() {
        report["hair"] = crate::hair::geometry(s)?;
    }
    if s.sculpted() {
        report["sculpt"] = sculpt(s)?;
    }
    if s.parts.iter().any(|p| p.cloth.is_some()) {
        report["cloth"] = crate::cloth::audit(&s.parts)?;
        // A single similarity transform must account for the full paper.
        // Check lengths independently of physical stretch after draping.
        for (i, part) in s.parts.iter().enumerate() {
            let Some(data) = &part.cloth else { continue };
            let mut scale = None;
            let mut distortion = ZERO;
            for (face, uv) in s.uv.parts[i].iter().zip(&data.yarn) {
                for k in 0..3 {
                    let j = (k + 1) % 3;
                    let r = face.uv[j].distance(face.uv[k]) / uv[j].distance(uv[k]);
                    let relative = r / *scale.get_or_insert(r);
                    if !relative.is_finite() {
                        return Err(Error::new("invalid_paper_uv", "invalid metric").part(&part.id));
                    }
                    distortion = distortion.max((relative - ONE).abs());
                }
            }
            if distortion > (num(2) / num(1000)) {
                return Err(Error::new(
                    "invalid_paper_uv",
                    format!("paper distortion {distortion}"),
                )
                .part(&part.id));
            }
            report["cloth"][&part.id]["paper_max_relative_error"] = json!(distortion);
        }
    }
    if character {
        report["anatomy"] = if let Some(anatomy) = &s.anatomy {
            anatomy.audit(s)?
        } else if let Some(b) = &s.portrait {
            report["facial_curvature"] =
                facial_curvature(&s.parts.iter().find(|p| p.id == "head").unwrap().mesh)?;
            let mut audit = b.audit(s)?;
            if b.wearer.is_some() {
                let rig = s.rig.as_ref().unwrap();
                let action = rig.transforms(crate::fixed::MID);
                let a = &s.facial_points;
                let head = &s
                    .parts
                    .iter()
                    .find(|p| p.id == "head")
                    .unwrap()
                    .mesh
                    .positions;
                let height = (head[a["crown"]].y - s.bounds.min.y) * num(1000);
                let count = height / measure(&audit["features"]["height"]["measured_mm"])?;
                require_range("head_count", count, num(72) / num(10), num(8))?;
                let (lo, hi) = head
                    .iter()
                    .filter(|p| (-(num(28) / num(100))..-(num(21) / num(100))).contains(&p.y))
                    .fold((Q::MAX, -Q::MAX), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
                let width = (hi - lo) * num(1000);
                let shoulders = width / measure(&audit["features"]["face_width"]["measured_mm"])?;
                require_range(
                    "shoulder_head",
                    shoulders,
                    num(23) / num(10),
                    num(305) / num(100),
                )?;
                audit["body"] = json!({"heads":count,"shoulder_to_head":shoulders,"height_mm":height,"joints":rig.joints.len()});
                for (tag, id) in [("L", "arm_right"), ("R", "arm_left")] {
                    let i = s.parts.iter().position(|p| p.id == id).unwrap();
                    let pts = &s.parts[i].mesh.positions;
                    let center = |d: usize, t: usize, idle: bool| {
                        (0..6)
                            .map(|j| {
                                let k = a[&format!("{tag}_{d}_{t}_{j}")];
                                if idle {
                                    rig.weights[i][k].matrix(&action).transform_point3(pts[k])
                                } else {
                                    pts[k]
                                }
                            })
                            .sum::<V3>()
                            / num(6)
                    };
                    audit["body"][tag] = fingers(tag, center, |name| {
                        rig.joints
                            .iter()
                            .find(|j| j.id == name)
                            .unwrap()
                            .rotation
                            .length()
                    })?;
                }
                for (id, row) in report["cloth"].as_object().unwrap() {
                    if measure(&row["strain"]["main"]["peak"])? >= cotton_limit() {
                        return Err(
                            Error::new("excessive_cloth_strain", "strict cotton limit").part(id)
                        );
                    }
                }
            }
            audit
        } else {
            character_gate(s)?
        };
    }
    Ok(report)
}

use crate::texture_stats::{Decision, Metric, Moment, Stats};
// Only the legacy JSON presentation uses fractional numbers. Gate decisions
// below are made from the unrounded integer measurements.
fn display(v: &Metric) -> Q {
    const SCALE: u64 = 1_000_000_000_000_000;
    num(v.decimal_units(SCALE)) / num(SCALE)
}
impl Stats {
    fn distribution(&self) -> Value {
        let n = num(self.n);
        json!({"texels":self.n,"luma_std8":display(&self.l.deviation(self.n,257000)),
            "roughness_mean":num(self.r.sum)/(num(65535)*n),"roughness_std":display(&self.r.deviation(self.n,65535)),
            "metallic_mean":num(self.metallic.sum)/(num(65535)*n),"metallic_ge_half_fraction":num(self.metal_texels)/n,
            "ao_mean":num(self.ao.sum)/(num(65535)*n),"rms_slope":display(&self.rms())})
    }
    fn report(&self, id: &str, character: bool) -> Result<Value> {
        let mut values = vec![];
        let mut evidence = json!({});
        for (channel, metric, m, p, q) in self.measures(character) {
            let verdict = m.compare(p, q);
            let v = display(&m);
            let limit = num(p) / num(q);
            let proof = json!({"lo":m.lo.to_string(),"hi":m.hi.to_string(),"denominator":m.denominator.to_string(),
                "squared":m.squared,"limit_ratio":[p,q]});
            if verdict != Decision::Above {
                let (code, reason) = if verdict == Decision::Unresolved {
                    (
                        "precision_unverified",
                        format!("{channel}.{metric} straddles {limit}"),
                    )
                } else {
                    (
                        "perfunctory_texture",
                        format!("{channel}.{metric} {v} <= {limit}"),
                    )
                };
                return Err(Error::new(code, reason)
                    .part(id)
                    .details(json!({"channel":channel,"metric":metric,
                    "measured":v,"minimum_exclusive":limit,"proof":proof})));
            }
            values.push(v);
            evidence[channel][metric] = proof;
        }
        Ok(
            json!({"texels":self.n,"luma_std8":values[1],"chroma_std8":values[2],"gradient_entropy":values[3],
            "rms_slope":values[4],"active":values[5],"roughness_std8":values[6],"ao_std8":values[7],"proof":evidence}),
        )
    }
}

// Retain the face region even when head and body share a watertight mesh.
pub fn owner(scene: &Scene, part: usize, chart: u32) -> u32 {
    let head = scene.regions.get("head").is_some_and(|h| {
        h.part_id == scene.parts[part].id && (h.charts.is_empty() || h.charts.contains(&chart))
    });
    ((part as u32 + 1) << 1) | u32::from(head)
}
// Reconstruct the four sample positions on saved maps. Gutters and padded
// transparent background are never allowed to contribute to the variance.
pub(crate) fn raster(scene: &Scene, atlas: usize) -> Vec<u32> {
    let size = scene.uv.sets[atlas].size;
    let mut owner = vec![0; (size * size) as usize];
    for (i, faces) in scene.uv.parts.iter().enumerate() {
        if scene.parts[i].atlas != atlas || scene.parts[i].owner != i {
            continue;
        }
        for f in faces {
            let label = self::owner(scene, i, f.island);
            let [a, b, c] = f.uv.map(|p| p.stored_uv() * num(size));
            let [x0, y0] = a.min(b).min(c).to_array().map(|v| v.floor().int() as u32);
            let [x1, y1] = a.max(b).max(c).to_array().map(|v| v.ceil().int() as u32);
            let sign = (b - a).perp_dot(c - a).signum();
            for y in y0..y1 {
                for x in x0..x1 {
                    let k = (x + size * y) as usize;
                    if owner[k] != 0 {
                        continue;
                    }
                    for (u, v) in [
                        ((num(25) / num(100)), (num(25) / num(100))),
                        ((num(75) / num(100)), (num(25) / num(100))),
                        ((num(25) / num(100)), (num(75) / num(100))),
                        ((num(75) / num(100)), (num(75) / num(100))),
                    ] {
                        let q = V2::new(num(x) + u, num(y) + v);
                        if (b - a).perp_dot(q - a) * sign >= ZERO
                            && (c - b).perp_dot(q - b) * sign >= ZERO
                            && (a - c).perp_dot(q - c) * sign >= ZERO
                        {
                            owner[k] = label;
                            break;
                        }
                    }
                }
            }
        }
    }
    owner
}
pub fn texture(scene: &Scene, atlas: usize, maps: &[Vec<u8>], owners: &[u32]) -> Result<Value> {
    let character = scene.grade == Some(Grade::Character);
    let fabric = scene
        .parts
        .iter()
        .any(|p| p.atlas == atlas && p.cloth.is_some());
    let mut sum = Stats::default();
    let mut head = Stats::default();
    let mut by_part: Vec<_> = scene.parts.iter().map(|_| Stats::default()).collect();
    let luminous: Vec<_> = scene
        .parts
        .iter()
        .map(|p| {
            p.atlas == atlas
                && scene.materials[p.material]
                    .finish
                    .as_ref()
                    .is_some_and(|f| matches!(f.pattern, crate::material::Pattern::Veins))
        })
        .collect();
    let mut emission: Vec<Moment> = scene.parts.iter().map(|_| Moment::default()).collect();
    let mut last = 0;
    let fiber = scene.fiber_atlas(atlas);
    let wide = scene.bake.as_ref().unwrap().bit_depth == 16;
    let channels: Vec<_> = maps
        .iter()
        .map(|m| crate::maps::Samples { data: m, wide })
        .collect();
    for (k, &id) in owners.iter().enumerate() {
        if fiber && channels[0].code(k * 4 + 3) < 97 * 257 {
            last = 0;
            continue;
        }
        if id != 0 {
            let adjacent = id == last && !k.is_multiple_of(scene.uv.sets[atlas].size as usize);
            sum.sample(&channels, k, adjacent);
            let i = (id >> 1) as usize - 1;
            if luminous[i] {
                emission[i].add(
                    (0..3)
                        .map(|c| i64::from(channels[3].code(4 * k + c)))
                        .max()
                        .unwrap(),
                );
            }
            if character || fabric || luminous[i] || !scene.graph.code.is_empty() {
                by_part[(id >> 1) as usize - 1].sample(&channels, k, adjacent);
                if id & 1 != 0 {
                    head.sample(&channels, k, adjacent);
                }
            }
        }
        last = id;
    }
    let set = &scene.uv.sets[atlas];
    let masks = fiber
        .then(|| crate::hair::texture(scene, atlas, &maps[0]))
        .transpose()?;
    let mut result = sum.report(&set.id, character)?;
    if !scene.graph.code.is_empty() {
        for (p, stats) in scene.parts.iter().zip(&by_part) {
            if p.atlas == atlas && stats.n > 0 {
                result["distributions"][&p.id] = stats.distribution();
            }
        }
    }
    for (i, &active) in luminous.iter().enumerate() {
        if active {
            let n = by_part[i].n;
            let dev = emission[i].deviation(n, 257);
            let sigma = if n == 0 { ZERO } else { display(&dev) };
            if n < 128 || dev.lo < 64 * dev.denominator {
                return Err(Error::new(
                    "perfunctory_texture",
                    format!("vein emission: {n} texels, std {sigma}"),
                )
                .part(&scene.parts[i].id));
            }
            result["emission_std"][&scene.parts[i].id] = json!(sigma);
        }
    }
    if let Some(audit) = masks {
        result["fiber"] = audit;
    }
    if fabric {
        for (p, stats) in scene.parts.iter().zip(&by_part) {
            if p.atlas == atlas && p.cloth.is_some() {
                result["parts"][&p.id] = stats.report(&p.id, true)?;
            }
        }
    }
    if character {
        let region = &scene.regions["head"];
        if scene
            .parts
            .iter()
            .any(|p| p.id == region.part_id && p.atlas == atlas)
        {
            result["head"] = head.report(&region.part_id, true)?;
        }
        for (p, stats) in scene.parts.iter().zip(by_part) {
            if p.atlas == atlas
                && scene.materials[p.material].opacity == crate::fixed::ONE
                && stats.n >= 2048
            {
                result["parts"][&p.id] = stats.report(&p.id, true)?;
            }
        }
    }
    Ok(result)
}
pub fn saved(scene: &Scene, maps: &Maps) -> Result<Value> {
    let mut report = json!({});
    for (i, set) in scene.uv.sets.iter().enumerate() {
        let channels = if scene.materials.iter().any(|m| {
            m.finish
                .as_ref()
                .is_some_and(|f| matches!(f.pattern, crate::material::Pattern::Veins))
        }) {
            4
        } else {
            3
        };
        let pixels: Vec<_> = (0..channels)
            .map(|k| maps.decode(i, k, set.size))
            .collect::<Result<_>>()?;
        report[&set.id] = texture(scene, i, &pixels, &raster(scene, i))?;
    }
    Ok(report)
}

// Profile measurements never call Stats::report: its cutoffs belong solely
// to the legacy grade. Only read base colour and only for requested atlases.
pub(crate) fn profile_luma(
    scene: &Scene,
    maps: &Maps,
    wanted: &BTreeSet<usize>,
) -> Result<BTreeMap<usize, (Q, u64)>> {
    let mut result = BTreeMap::new();
    for (atlas, set) in scene.uv.sets.iter().enumerate() {
        if !wanted.iter().any(|&i| scene.parts[i].atlas == atlas) {
            continue;
        }
        let data = maps.decode(atlas, 0, set.size)?;
        let channel = crate::maps::Samples {
            data: &data,
            wide: maps.bit_depth == 16,
        };
        let fiber = scene.fiber_atlas(atlas);
        let mut sums = BTreeMap::<usize, (Moment, u64)>::new();
        for (k, label) in raster(scene, atlas).into_iter().enumerate() {
            if label == 0 || (fiber && channel.code(4 * k + 3) < 97 * 257) {
                continue;
            }
            let i = (label >> 1) as usize - 1;
            if wanted.contains(&i) {
                let (sum, n) = sums.entry(i).or_default();
                let [r, g, b] = [0, 1, 2].map(|j| i64::from(channel.code(4 * k + j)));
                sum.add(213 * r + 715 * g + 72 * b);
                *n += 1;
            }
        }
        for (i, (sum, n)) in sums {
            result.insert(i, (display(&sum.deviation(n, 257000)), n));
        }
    }
    Ok(result)
}

// Open panels have valid boundary fans. Count undirected incidence and join
// face corners through shared edges; disjoint fans detect a pinched vertex
// even when every edge has exactly two faces.
#[derive(Default)]
pub(crate) struct Surface {
    pub boundary: usize,
    pub boundary_edge: Option<[u32; 2]>,
    pub nonmanifold_vertex: Option<u32>,
    pub reversed_edge: Option<[u32; 2]>,
    pub degenerate: usize,
    pub first_degenerate: Option<usize>,
    pub bad_normals: usize,
    pub first_bad_normal: Option<[usize; 2]>,
    pub area: Q,
    pub signed_volume: Q,
    pub angle: Q,
    pub sharpest_edge: Option<[u32; 2]>,
    pub angle_entropy: Q,
}

impl Surface {
    pub fn measure(p: &Part, angles: bool, normals: bool) -> Result<Self> {
        fn root(links: &mut [usize], mut k: usize) -> usize {
            while links[k] != k {
                links[k] = links[links[k]];
                k = links[k];
            }
            k
        }
        let points = p.positions().collect::<Vec<_>>();
        let faces = &p.mesh.triangles;
        let mut links: Vec<_> = (0..3 * faces.len()).collect();
        let mut edges = BTreeMap::<[u32; 2], (usize, usize, usize)>::new();
        let mut directions = if angles {
            Vec::with_capacity(faces.len())
        } else {
            Vec::new()
        };
        let mut hist = [0u64; 18];
        let mut s = Self::default();
        for (i, t) in faces.iter().enumerate() {
            let [a, b, c] = t.indices.map(|j| points[j as usize]);
            let cross = (b - a).cross(c - a) * p.parity;
            let length = cross.length();
            if !length.is_finite() {
                return Err(Error::new("precision_unverified", "surface area overflow").part(&p.id));
            }
            if length == ZERO {
                s.degenerate += 1;
                s.first_degenerate.get_or_insert(i);
            }
            s.area += length * MID;
            s.signed_volume += (a - points[0]).dot(cross);
            if angles {
                directions.push(if length == ZERO {
                    V3::ZERO
                } else {
                    cross / length
                });
            }
            for k in 0..3 {
                if normals {
                    let dot = (p.normal_matrix * t.normals[k]).dot(cross);
                    if !dot.is_finite() || dot <= ZERO {
                        s.bad_normals += 1;
                        s.first_bad_normal.get_or_insert([i, k]);
                    }
                }
                let (u, v) = (t.indices[k], t.indices[(k + 1) % 3]);
                let key = [u.min(v), u.max(v)];
                let (j, h, count) = edges.entry(key).or_insert((i, k, 0));
                *count += 1;
                if *count == 1 {
                    continue;
                }
                if *count > 2 {
                    s.nonmanifold_vertex.get_or_insert(u);
                    continue;
                }
                let same = faces[*j].indices[*h] == u;
                if same {
                    s.reversed_edge.get_or_insert(key);
                }
                for d in 0..2 {
                    let a = root(&mut links, i * 3 + (k + d) % 3);
                    let b = root(&mut links, *j * 3 + (*h + if same { d } else { 1 - d }) % 3);
                    links[a] = b;
                }
                if angles && length > ZERO && directions[*j] != V3::ZERO {
                    let (n, other) = (directions[i], directions[*j]);
                    let angle = other.cross(n).length().atan2(other.dot(n)).to_degrees();
                    if !angle.is_finite() {
                        return Err(
                            Error::new("precision_unverified", "undefined edge angle").part(&p.id)
                        );
                    }
                    hist[((angle / num(10)).int() as usize).min(17)] += 1;
                    if angle > s.angle || s.sharpest_edge.is_none() {
                        s.angle = angle;
                        s.sharpest_edge = Some(key);
                    }
                }
            }
        }
        if !s.area.is_finite() || !s.signed_volume.is_finite() {
            return Err(
                Error::new("precision_unverified", "surface integral overflow").part(&p.id),
            );
        }
        s.signed_volume /= num(6);
        for (edge, (_, _, count)) in edges {
            if count == 1 {
                s.boundary += 1;
                s.boundary_edge.get_or_insert(edge);
            }
        }
        let mut fans = vec![None; points.len()];
        for (corner, &vertex) in faces.iter().flat_map(|t| &t.indices).enumerate() {
            let component = root(&mut links, corner);
            if fans[vertex as usize]
                .replace(component)
                .is_some_and(|old| old != component)
            {
                s.nonmanifold_vertex.get_or_insert(vertex);
            }
        }
        if angles {
            s.angle_entropy = entropy(&hist);
        }
        Ok(s)
    }

    pub fn solid(&self) -> bool {
        self.boundary == 0
            && self.nonmanifold_vertex.is_none()
            && self.reversed_edge.is_none()
            && self.degenerate == 0
            && self.signed_volume > ZERO
    }
}

// Minimum of the inward chords at face centroids, not a lower bound on
// continuous wall thickness. An unresolved sample invalidates the estimate.
pub(crate) fn sampled_wall(p: &Part, tree: &crate::contact::Solid) -> Result<(Q, usize)> {
    let points = p.positions().collect::<Vec<_>>();
    let mut minimum = (Q::MAX, 0);
    for i in 0..p.mesh.triangles.len() {
        let first = tree
            .wall_chord(i, p.parity, |j| {
                p.mesh.triangles[j].indices.map(|v| points[v as usize])
            })
            .map_err(|e| e.part(&p.id))?;
        if first < minimum.0 {
            minimum = (first, i);
        }
    }
    Ok((minimum.0 * num(1000), minimum.1))
}

fn anatomy_error(msg: impl Into<String>) -> Error {
    Error::new("perfunctory_anatomy", msg).part("anatomy")
}
fn require_range(metric: &str, x: Q, a: Q, b: Q) -> Result<()> {
    if !(a..=b).contains(&x) {
        return Err(anatomy_error(format!("{metric}: {x}, require [{a},{b}]"))
            .details(json!({"metric":metric,"value":x,"range":[a,b]})));
    }
    Ok(())
}
fn proportions(at: impl Fn(&str) -> V3, floor: Q) -> Result<Value> {
    let chin = at("chin");
    let crown = at("crown");
    let h = crown.y - chin.y;
    let w = (at("temple_l").x - at("temple_r").x).abs();
    let heads = (crown.y - floor) / h;
    let shoulders = (at("deltoid_l").x - at("deltoid_r").x).abs() / w;
    require_range("head_count", heads, num(72) / num(10), num(8))?;
    require_range(
        "shoulder_head",
        shoulders,
        num(23) / num(10),
        num(305) / num(100),
    )?;
    // The lower and upper arcs must both turn around the occipital pole.
    let pole = at("nape11");
    let rear = [
        at("cervical"),
        at("nape0"),
        at("nape2"),
        at("nape5"),
        pole,
        at("nape15"),
        at("nape17"),
        at("nape19"),
    ];
    let slopes: Vec<_> = rear
        .windows(2)
        .map(|q| {
            let d = q[1] - q[0];
            d.z.atan2(d.y).to_degrees()
        })
        .collect();
    require_range(
        "occipital_projection",
        (rear[0].z - pole.z) / w,
        num(26) / num(100),
        num(56) / num(100),
    )?;
    require_range("occipital_turn", slopes[5] - slopes[1], num(52), num(125))?;
    for q in slopes.windows(2) {
        require_range("posterior_slope_change", (q[1] - q[0]).abs(), ZERO, num(39))?;
    }
    let jaw = (at("jaw").y - chin.y) / h;
    require_range("mandible_rise", jaw, num(65) / num(1000), num(2) / num(10))?;
    let sub = at("submental");
    let angle = |a: V3| a.y.atan2(a.z).to_degrees();
    let neck = [angle(sub - at("throat")), angle(chin - sub)];
    for d in neck {
        require_range("submental_slope", d, num(8), num(70))?;
    }
    require_range("jaw_transition", (neck[0] - neck[1]).abs(), ZERO, num(37))?;
    Ok(
        json!({"heads":heads,"shoulder_to_head":shoulders,"posterior_slopes_deg":slopes,"jaw_rise":jaw,"submental_slopes_deg":neck}),
    )
}
fn fingers(
    tag: &str,
    center: impl Fn(usize, usize, bool) -> V3,
    flex: impl Fn(&str) -> Q,
) -> Result<Value> {
    let distal = center(1, 955, false) - center(1, 90, false);
    let across = center(3, 90, false) - center(0, 90, false);
    let n = distal.cross(across).normalize();
    let thumb = center(4, 955, false) - center(4, 90, false);
    let angle = thumb
        .dot(n)
        .abs()
        .atan2(thumb.dot(across.normalize()).abs())
        .to_degrees();
    require_range("thumb_opposition", angle, num(24), num(66))?;
    let mut gradients = vec![];
    for (i, id) in ["index", "middle", "ring", "little"]
        .into_iter()
        .enumerate()
    {
        let [m, p, d] = [0, 1, 2].map(|k| flex(&format!("{id}{k}_{tag}")));
        require_range("MCP", m, num(4), num(28))?;
        require_range("PIP", p, m + ONE, num(38))?;
        require_range("DIP", d, num(3), p - ONE)?;
        let bend = |idle| {
            let [a, b, c, e] = [90, 450, 750, 955].map(|k| center(i, k, idle));
            [
                (b - a).angle_between(c - b).to_degrees(),
                (c - b).angle_between(e - c).to_degrees(),
            ]
        };
        let bind = bend(false);
        let idle = bend(true);
        for k in 0..2 {
            require_range("deformed_finger_flexion", idle[k] - bind[k], ONE, num(40))?;
        }
        gradients.push(json!({"finger":id,"mcp_pip_dip_deg":[m,p,d],"bind":bind,"idle":idle}));
    }
    Ok(json!({"opposition_deg":angle,"flexion":gradients}))
}
fn fit(
    s: &Scene,
    l: &crate::human::Landmarks,
    pose: &str,
    transforms: Option<&[crate::fixed::Affine]>,
) -> Result<Value> {
    let mut solids = vec![];
    let mut pairs = 0;
    let rig = s.rig.as_ref().unwrap();
    for (i, p) in s.parts.iter().enumerate() {
        let vertices = p
            .positions()
            .enumerate()
            .map(|(k, v)| transforms.map_or(v, |t| rig.weights[i][k].matrix(t).transform_point3(v)))
            .collect();
        let a = crate::contact::Solid::garment(p, vertices);
        solids.push(a);
        for (j, b) in solids.iter().enumerate() {
            let q = &s.parts[j];
            if l.tissue.contains(&p.id) && l.tissue.contains(&q.id) && (i != j || p.id != "anatomy")
            {
                continue;
            }
            pairs += 1;
            if let Some(point) = solids[i].penetration(b) {
                return Err(Error::new(
                    "garment_penetration",
                    format!("{pose}: {} / {} at {point}", p.id, q.id),
                )
                .part(&p.id)
                .details(json!({"pose":pose,"pair":[p.id,q.id],"point":point})));
            }
        }
    }
    Ok(json!({"pairs":pairs,"penetrations":0}))
}
fn character_gate(s: &Scene) -> Result<Value> {
    let l = s
        .human
        .as_ref()
        .ok_or_else(|| anatomy_error("missing semantic landmarks"))?;
    let rig = s.rig.as_ref().unwrap();
    let i = s.parts.iter().position(|p| p.id == "anatomy").unwrap();
    let pts = &s.parts[i].mesh.positions;
    let at = |id: &str| pts[l.vertices[id]];
    let mut report = proportions(at, s.bounds.min.y)?;
    let action = rig.transforms(crate::fixed::MID);
    for tag in ["L", "R"] {
        let center = |d: usize, t: usize, idle: bool| {
            (0..6)
                .map(|j| {
                    let k = l.vertices[&format!("{tag}_{d}_{t}_{j}")];
                    if idle {
                        rig.weights[i][k].matrix(&action).transform_point3(pts[k])
                    } else {
                        pts[k]
                    }
                })
                .sum::<V3>()
                / num(6)
        };
        report[tag] = fingers(tag, center, |id| {
            rig.joints
                .iter()
                .find(|j| j.id == id)
                .unwrap()
                .rotation
                .length()
        })?;
    }
    report["tissue"] = json!(l.tissue);
    report["hair"] = json!(l.locks);
    report["bind"] = fit(s, l, "bind", None)?;
    report["idle"] = fit(s, l, "idle", Some(&action))?;
    Ok(report)
}

#[cfg(test)]
mod character_tests {
    use super::*;
    #[test]
    fn reject_raw_character_cages_before_deserialization() {
        let raw = |n| json!({"part_id":"dump","shape":{"type":"subdiv","cage":{"positions":vec![[0,0,0];n]}}});
        for v in [
            json!({"grade":"character","parts":[raw(513)]}),
            json!({"skeleton":[],"templates":{"x":[raw(512),raw(512),raw(512),raw(1)]}}),
        ] {
            let e = raw_cages(v.as_object().unwrap()).unwrap_err();
            assert_eq!(e.code, "perfunctory_geometry");
            assert_eq!(e.part_id.as_deref(), Some("dump"));
        }
    }

    #[test]
    fn reject_flat_skull_jaw_thumb_straight_fingers_and_crossed_sling() {
        let params = json!({
            "stature_mm":1756,"shoulder_width_mm":424,"chest_scale":1,
            "head":{"width_mm":154,"occiput_depth_mm":106,"chin_mm":1520,"eye_spacing_mm":63,"orbit_depth_mm":9,"nose_projection_mm":21,"mouth_width_mm":49},
            "hands":{"opposition_deg":47,"spread":1,"length_scale":1},
            "hair":{"counts":[16,18,16],"fringe_mm":0,"sweep":(num(4)/num(10)),"seed":307},
            "uniform":{"ease_mm":24,"strap_width_mm":38,"strap_offset_mm":0,"pocket_x_mm":110,"fold_depth_mm":4},
            "idle":{"chest_deg":2,"head_turn_deg":6,"flexion_deg":[10,19,9]}
        });
        let pattern: crate::human::Pattern = serde_json::from_value(params.clone()).unwrap();
        let slots: BTreeSet<_> = pattern
            .build()
            .unwrap()
            .pieces
            .into_iter()
            .map(|(e, _)| e.material)
            .collect();
        let materials: Vec<_> = slots
            .into_iter()
            .enumerate()
            .map(|(i, id)| json!({"id":id,"color":[112,78,52],"roughness":(num(24)/num(100))+(num(2)/num(100))*num(i)}))
            .collect();
        let data=serde_json::to_vec(&json!({"grade":"character","humanoid":params,"materials":materials,
            "bake":{"resolution":4096,"seed":27,"ao_samples":2,"ao_radius":(num(4)/num(100)),"edge_width":(num(1)/num(1000))}})).unwrap();
        assert!(data.len() < 100000);
        let mut s = Scene::parse(&data).unwrap();
        let i = s.parts.iter().position(|p| p.id == "anatomy").unwrap();
        let l = s.human.as_ref().unwrap();
        let at = |id: &str| s.parts[i].mesh.positions[l.vertices[id]];
        let floor = s.bounds.min.y;
        proportions(at, floor).unwrap();
        for (id, v) in [
            ("crown", at("crown") + V3::Y * (num(8) / num(100))),
            ("deltoid_l", at("temple_l")),
            ("nape11", at("cervical")),
            ("jaw", at("chin")),
            ("submental", at("chin") - V3::Z * (num(2) / num(100))),
        ] {
            assert_eq!(
                proportions(|name| if name == id { v } else { at(name) }, floor)
                    .unwrap_err()
                    .code,
                "perfunctory_anatomy"
            );
        }
        let ids: Vec<_> = l
            .vertices
            .iter()
            .filter(|(name, _)| name.starts_with("L_4_955"))
            .map(|(_, i)| *i)
            .collect();
        let pts = &mut s.parts[i].mesh.positions;
        let original: Vec<_> = ids.iter().map(|&k| pts[k]).collect();
        let center = |d, t| {
            (0..6)
                .map(|j| pts[l.vertices[&format!("L_{d}_{t}_{j}")]])
                .sum::<crate::fixed::V3>()
                / crate::fixed::q(6)
        };
        let n = (center(1, 955) - center(1, 90))
            .cross(center(3, 90) - center(0, 90))
            .normalize();
        let delta = n.dot(center(4, 955) - center(4, 90)) * n;
        for &k in &ids {
            pts[k] -= delta;
        }
        assert!(
            character_gate(&s)
                .unwrap_err()
                .message
                .contains("thumb_opposition")
        );
        for (k, v) in ids.into_iter().zip(original) {
            s.parts[i].mesh.positions[k] = v;
        }
        let j = s
            .rig
            .as_ref()
            .unwrap()
            .joints
            .iter()
            .position(|j| j.id == "index1_L")
            .unwrap();
        let rest = s.rig.as_ref().unwrap().joints[j].rotation;
        s.rig.as_mut().unwrap().joints[j].rotation = crate::fixed::V3::ZERO;
        assert!(character_gate(&s).unwrap_err().message.contains("PIP"));
        s.rig.as_mut().unwrap().joints[j].rotation = rest;
        let sling = s.parts.iter_mut().find(|p| p.id == "sling").unwrap();
        for v in &mut sling.mesh.positions {
            v.x += crate::fixed::ONE / crate::fixed::q(20);
        }
        let e = character_gate(&s).unwrap_err();
        assert_eq!(e.code, "garment_penetration");
        assert_eq!(e.part_id.as_deref(), Some("sling"));
        let sling = s.parts.iter_mut().find(|p| p.id == "sling").unwrap();
        for v in &mut sling.mesh.positions {
            v.x -= crate::fixed::ONE / crate::fixed::q(20);
        }
        crate::skinning::apply(&mut s, true).unwrap();
    }
}

#[cfg(test)]
#[test]
fn sewn_outfit_rejects_crossed_shell_and_nonmetric_paper() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/cloth_01_draped_outfit/outfit.json"
    ))
    .unwrap();
    let mut s = Scene::parse(&bytes).unwrap();
    let report = geometry(&s).unwrap();
    for id in ["tee", "trousers"] {
        let stat = &report["cloth"][id];
        assert!(measure(&stat["paper_max_relative_error"]).unwrap() < (num(2) / num(1000)));
        assert!(stat["sewn_pairs"].as_u64().unwrap() > 100);
        assert_eq!(stat["seam_residual_mm"], json!(0));
        assert!(measure(&stat["settling_rms_mm"]).unwrap() < (num(58) / num(100)));
    }
    for name in ["last_left", "last_right"] {
        assert!(
            report["cloth"]["trousers"]["contact_projections"][name]
                .as_u64()
                .unwrap()
                > 0
        );
    }
    let i = s.parts.iter().position(|p| p.id == "tee").unwrap();
    let q = s.uv.parts[i][0].uv[0];
    s.uv.parts[i][0].uv[0].x += num(1) / num(1000);
    assert_eq!(geometry(&s).unwrap_err().code, "invalid_paper_uv");
    s.uv.parts[i][0].uv[0] = q;
    // Translate a complete shell, preserving its individual triangle quality.
    s.parts[i].world = crate::fixed::Affine::from_translation(
        -crate::fixed::V3::Y * (crate::fixed::q(12) / crate::fixed::q(100)),
    );
    assert_eq!(geometry(&s).unwrap_err().code, "garment_penetration");
}

#[cfg(test)]
#[test]
fn reject_excessive_sculpt_residual_and_embedded_part() {
    let sphere = |id: &str, r: u32| {
        json!({"part_id":id,"material":"plain","shape":{"type":"sdf",
      "cell_mm":(num(15)/num(10)),"edge_mm":(num(177)/num(100)),"bounds_mm":[[-18,-18,-18],[18,18,18]],
      "field":{"type":"ellipsoid","radii":[r,r,r],"center":[0,0,0]}}})
    };
    let spec = json!({"materials":[{"id":"plain","color":[155,155,155]}],"parts":[sphere("core",7),sphere("outside",14)]});
    let mut s = Scene::parse(&serde_json::to_vec(&spec).unwrap()).unwrap();
    assert_eq!(sculpt(&s).unwrap_err().code, "sculpt_penetration");
    s.parts[0].mesh.sdf.as_mut().unwrap().max_residual_mm =
        crate::fixed::ONE / crate::fixed::q(1000);
    assert_eq!(sculpt(&s).unwrap_err().code, "sdf_quality");
}
