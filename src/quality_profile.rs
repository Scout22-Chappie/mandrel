//! Read and freeze a check policy before choosing a gate. Named profiles
//! operate on evaluated bind geometry; only `legacy` invokes the old grade.
use crate::fixed::{q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    quality_gate::{self, Surface},
    scene::{Bounds, Part, Scene},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Preset {
    Basic,
    Engineering,
    Manufacturing,
    GameLowpoly,
    GameHighpoly,
    Stylized,
    Realistic,
    Character,
    Architecture,
    Organic,
    Print,
    Production,
    Custom,
    Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Id {
    Closed,
    Manifold,
    SelfIntersection,
    DuplicateVertices,
    DegenerateTriangles,
    NormalDirection,
    Orientation,
    WallThicknessMm,
    WidthMm,
    HeightMm,
    DepthMm,
    MaxEdgeAltitudeRatio,
    GapMm,
    Contact,
    Collision,
    UvOverlap,
    SkinWeights,
    ClothStrain,
    Vertices,
    Triangles,
    Materials,
    BrdfCount,
    Roughness,
    Metallic,
    MaxDihedralDeg,
    CurvatureEntropy,
    VerticesPerM2,
    BareAreaRatio,
    VisualHierarchy,
    TextureDetail,
    HeightRatio,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Scene,
    Part,
    Pair,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Limits {
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<Q>,
}

fn min(value: Q) -> Limits {
    Limits {
        min: Some(value),
        max: None,
    }
}
fn max(value: Q) -> Limits {
    Limits {
        min: None,
        max: Some(value),
    }
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| bad(e.to_string()))
}
impl Limits {
    fn parse(value: Value, default: Option<Self>) -> Result<Self> {
        let limits = if value.is_number() {
            let n = decode(value)?;
            if default.is_some_and(|r| r.max.is_some() && r.min.is_none()) {
                max(n)
            } else if default.is_some_and(|r| r.min.is_some() && r.max.is_none()) {
                min(n)
            } else {
                Self {
                    min: Some(n),
                    max: Some(n),
                }
            }
        } else if value.is_array() {
            let [lo, hi] = decode::<[Q; 2]>(value)?;
            Self {
                min: Some(lo),
                max: Some(hi),
            }
        } else {
            decode(value)?
        };
        if (limits.min.is_none() && limits.max.is_none())
            || limits.min.is_some_and(|n| n < ZERO)
            || limits.max.is_some_and(|n| n < limits.min.unwrap_or(ZERO))
        {
            return Err(bad("threshold must specify ordered nonnegative bounds"));
        }
        Ok(limits)
    }

    fn error(self, actual: Q) -> Q {
        if let Some(lo) = self.min
            && actual < lo
        {
            lo - actual
        } else if let Some(hi) = self.max
            && actual > hi
        {
            actual - hi
        } else {
            ZERO
        }
    }
}

impl Id {
    fn scope(self) -> Scope {
        use Id::*;
        match self {
            Contact | Collision | GapMm => Scope::Pair,
            Vertices | Triangles | Materials | BrdfCount | BareAreaRatio | VisualHierarchy => {
                Scope::Scene
            }
            _ => Scope::Part,
        }
    }

    fn default_limits(self) -> Option<Limits> {
        use Id::*;
        Some(match self {
            Closed | Manifold | Orientation | Contact => min(ONE),
            SelfIntersection | DuplicateVertices | DegenerateTriangles | NormalDirection
            | Collision | UvOverlap | SkinWeights => max(ZERO),
            ClothStrain => max(ONE / num(10)),
            MaxEdgeAltitudeRatio => max(num(8)),
            MaxDihedralDeg => max(num(90)),
            TextureDetail => min(num(65) / num(100)),
            _ => return None,
        })
    }

    fn layer(self) -> &'static str {
        use Id::*;
        match self {
            Vertices | Triangles | Materials | BrdfCount | Roughness | Metallic
            | MaxDihedralDeg | CurvatureEntropy | VerticesPerM2 | BareAreaRatio
            | VisualHierarchy | TextureDetail | HeightRatio => "creative",
            _ => "engineering",
        }
    }

    fn suggestion(self) -> &'static str {
        use Id::*;
        match self {
            Closed => "Inspect boundary loops; close only unintended openings.",
            Manifold => "Split disconnected vertex fans or remove excess faces on an edge.",
            SelfIntersection => "Separate the reported faces and inspect the surrounding patch.",
            DuplicateVertices => "Inspect coincident vertices and seam attributes before welding.",
            DegenerateTriangles | MaxEdgeAltitudeRatio => {
                "Retriangulate the reported patch or increase its minimum altitude."
            }
            NormalDirection => "Rebuild corner normals after checking face winding.",
            Orientation => {
                "Check boundary edges, face winding and the sign of the enclosed volume."
            }
            WallThicknessMm => "Increase the local shell offset and recheck the opposing surface.",
            WidthMm | HeightMm | DepthMm => {
                "Adjust the corresponding world-space extent or transform."
            }
            GapMm | Contact | Collision => {
                "Adjust the relative transform at the reported witness points."
            }
            UvOverlap => "Split or repack the overlapping UV charts.",
            SkinWeights => "Check joint indices and normalize nonnegative skin weights.",
            ClothStrain => "Adjust the pattern or drape at the peak strain.",
            Vertices | Triangles | VerticesPerM2 => {
                "Adjust subdivision or simplify while preserving the silhouette."
            }
            Materials | BrdfCount | Roughness | Metallic => {
                "Review assigned materials and BRDF factors."
            }
            MaxDihedralDeg | CurvatureEntropy => {
                "Review feature edges, bevels and curvature distribution."
            }
            BareAreaRatio | VisualHierarchy => {
                "Review the area distribution of the selected parts."
            }
            TextureDetail => "Inspect covered base-color texels and bake current maps.",
            HeightRatio => "Adjust the selected part's height relative to the scene.",
        }
    }
}

#[derive(Debug, Clone)]
struct Rule {
    id: Id,
    severity: Severity,
    threshold: Limits,
    tolerance: Q,
    scope: Scope,
    target: Vec<String>,
    exceptions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Override {
    id: Id,
    enabled: Option<bool>,
    severity: Option<Severity>,
    threshold: Option<Value>,
    tolerance: Option<Q>,
    scope: Option<Scope>,
    target: Option<Value>,
    #[serde(default)]
    exceptions: Vec<String>,
}

impl Override {
    fn compile(self, base: Option<&Rule>) -> Result<Option<Rule>> {
        let id = self.id;
        let enabled = self.enabled.unwrap_or(true);
        let default = base.map(|r| r.threshold).or_else(|| id.default_limits());
        let threshold = self
            .threshold
            .map(|v| Limits::parse(v, default))
            .transpose()?
            .or(default);
        let tolerance = self.tolerance.unwrap_or(ZERO);
        let scope = self.scope.unwrap_or_else(|| id.scope());
        if tolerance < ZERO {
            return Err(bad("tolerance must be nonnegative"));
        }
        if scope != id.scope()
            && !(scope == Scope::Part && id.scope() == Scope::Scene)
            && !(scope == Scope::Scene && matches!(id, Id::WidthMm | Id::HeightMm | Id::DepthMm))
        {
            return Err(bad(format!("invalid scope {scope:?} for {id:?}")));
        }
        let target = match self.target {
            None => vec![],
            Some(Value::String(name)) => vec![name],
            Some(v) => {
                let list = decode::<Vec<String>>(v)?;
                if list.is_empty() {
                    return Err(bad("target must not be empty"));
                }
                list
            }
        };
        if !enabled {
            return Ok(None);
        }
        Ok(Some(Rule {
            id,
            severity: self
                .severity
                .or_else(|| base.map(|r| r.severity))
                .unwrap_or(Severity::Error),
            threshold: threshold.ok_or_else(|| bad(format!("specify threshold for {id:?}")))?,
            tolerance,
            scope,
            target,
            exceptions: self.exceptions,
        }))
    }
}

impl Preset {
    fn apply(self, rules: &mut BTreeMap<Id, Rule>) {
        use Id::*;
        use Severity::{Error, Warning};
        let mut add = |id: Id, severity, threshold| {
            rules.insert(
                id,
                Rule {
                    id,
                    severity,
                    threshold,
                    tolerance: ZERO,
                    scope: id.scope(),
                    target: vec![],
                    exceptions: vec![],
                },
            );
        };
        if matches!(self, Self::Engineering | Self::Manufacturing | Self::Print) {
            for id in [
                Manifold,
                DegenerateTriangles,
                NormalDirection,
                SelfIntersection,
                UvOverlap,
                SkinWeights,
            ] {
                add(id, Error, id.default_limits().unwrap());
            }
            add(DuplicateVertices, Warning, max(ZERO));
        }
        match self {
            Self::Basic | Self::Custom | Self::Legacy | Self::Engineering => {}
            Self::Manufacturing | Self::Print => {
                add(Closed, Error, min(ONE));
                add(Orientation, Error, min(ONE));
                add(Collision, Error, max(ZERO));
                if self == Self::Print {
                    add(WallThicknessMm, Error, min(ONE));
                } else {
                    add(MaxEdgeAltitudeRatio, Warning, max(num(8)));
                }
            }
            Self::GameLowpoly | Self::GameHighpoly => {
                let low = self == Self::GameLowpoly;
                add(
                    Triangles,
                    Error,
                    max(num(if low { 10_000 } else { 1_000_000 })),
                );
                add(Materials, Warning, max(num(if low { 4 } else { 32 })));
                add(SkinWeights, Error, max(ZERO));
            }
            Self::Stylized => {
                add(VisualHierarchy, Warning, min(ONE / num(5)));
                add(BrdfCount, Warning, max(num(8)));
            }
            Self::Realistic => {
                add(BrdfCount, Warning, min(TWO));
                add(
                    TextureDetail,
                    Error,
                    TextureDetail.default_limits().unwrap(),
                );
            }
            Self::Character | Self::Production => {
                let character = self == Self::Character;
                add(
                    Vertices,
                    Error,
                    min(num(if character { 30_000 } else { 2_000 })),
                );
                add(
                    Triangles,
                    Error,
                    min(num(if character { 60_000 } else { 4_000 })),
                );
                add(
                    BareAreaRatio,
                    Error,
                    max(num(if character { 15 } else { 95 }) / num(100)),
                );
                add(BrdfCount, Error, min(num(if character { 6 } else { 2 })));
                if character {
                    add(SkinWeights, Error, max(ZERO));
                }
            }
            Self::Architecture => {
                add(Manifold, Error, min(ONE));
                add(NormalDirection, Error, max(ZERO));
                add(MaxEdgeAltitudeRatio, Warning, max(num(100)));
            }
            Self::Organic => {
                add(SelfIntersection, Error, max(ZERO));
                add(MaxDihedralDeg, Warning, max(num(90)));
                add(CurvatureEntropy, Warning, min(ONE));
            }
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Document {
    preset: Option<Preset>,
    #[serde(default)]
    presets: Vec<Preset>,
    rules: Option<Value>,
    requirements: Option<Contract>,
}

#[derive(Debug, Clone)]
pub struct Profile {
    presets: Vec<Preset>,
    rules: Vec<Rule>,
    requirements: Option<Contract>,
    fingerprint: u64,
}

impl Profile {
    pub fn load(path: &Path) -> Result<Self> {
        if let Some(name) = path.to_str()
            && let Ok(preset) = Preset::deserialize(serde::de::value::StrDeserializer::<
                serde::de::value::Error,
            >::new(name))
        {
            return Self::compile(
                Document {
                    preset: Some(preset),
                    ..Document::default()
                },
                name.as_bytes(),
            );
        }
        let bytes = crate::script::read(path)?;
        let input = crate::studio::strict_json(&bytes)?;
        let doc = if input.get("kind").is_some() {
            Document {
                requirements: Some(decode(input)?),
                ..Document::default()
            }
        } else {
            if !input.is_object() || input.as_object().unwrap().values().any(Value::is_null) {
                return Err(bad("expected a profile object, not null fields"));
            }
            decode(input)?
        };
        Self::compile(doc, &bytes)
    }

    fn compile(mut doc: Document, bytes: &[u8]) -> Result<Self> {
        if let Some(preset) = doc.preset {
            doc.presets.insert(0, preset);
        }
        if doc.presets.contains(&Preset::Legacy)
            && (doc.presets.len() != 1 || doc.rules.is_some() || doc.requirements.is_some())
        {
            return Err(bad(
                "legacy is the unmodified compatibility gate; use production for overrides",
            ));
        }
        let mut defaults = BTreeMap::new();
        for preset in &doc.presets {
            preset.apply(&mut defaults);
        }
        let patches = match doc.rules {
            None => vec![],
            Some(Value::Object(map)) => map
                .into_iter()
                .map(|(name, mut v)| {
                    let fields = v
                        .as_object_mut()
                        .ok_or_else(|| bad("each rule must be an object"))?;
                    if fields.insert("id".into(), Value::String(name)).is_some() {
                        return Err(bad("do not repeat the rule ID inside a keyed rule"));
                    }
                    Ok(v)
                })
                .collect::<Result<Vec<_>>>()?,
            Some(Value::Array(list)) => list,
            Some(_) => return Err(bad("rules must be a keyed object or array")),
        };
        if doc.presets.is_empty() && patches.is_empty() && doc.requirements.is_none() {
            return Err(bad("specify a preset, rules or requirements"));
        }
        if doc.presets.is_empty() {
            doc.presets.push(Preset::Custom);
        }
        let mut overridden = BTreeSet::new();
        let mut rules = vec![];
        for v in patches {
            let fields = v
                .as_object()
                .ok_or_else(|| bad("each rule must be an object"))?;
            if fields.values().any(Value::is_null)
                || v.get("threshold")
                    .and_then(Value::as_object)
                    .is_some_and(|o| o.values().any(Value::is_null))
            {
                return Err(bad("rule fields cannot be null"));
            }
            let patch: Override = decode(v)?;
            let id = patch.id;
            overridden.insert(id);
            if let Some(rule) = patch.compile(defaults.get(&id))? {
                rules.push(rule);
            }
        }
        rules.extend(
            defaults
                .into_values()
                .filter(|r| !overridden.contains(&r.id)),
        );
        Ok(Self {
            presets: doc.presets,
            rules,
            requirements: doc.requirements,
            fingerprint: crate::material::fingerprint(bytes),
        })
    }

    pub fn legacy(&self) -> bool {
        self.presets == [Preset::Legacy]
    }
}

type Sample = (Q, Value);

fn flag(test: bool) -> Q {
    if test { ONE } else { ZERO }
}

fn unavailable(why: &str) -> Error {
    Error::new("quality_unverified", why)
}

impl Rule {
    fn select(&self, scene: &Scene, names: &BTreeMap<&str, usize>) -> Result<Vec<usize>> {
        let resolve = |ids: &[String]| -> Result<BTreeSet<usize>> {
            let mut indices = BTreeSet::new();
            for id in ids {
                let &i = names
                    .get(id.as_str())
                    .ok_or_else(|| bad(format!("unknown part {id}")))?;
                if !indices.insert(i) {
                    return Err(bad(format!("duplicate part {id}")));
                }
            }
            Ok(indices)
        };
        let wanted = resolve(&self.target)?;
        let except = resolve(&self.exceptions)?;
        let selected: Vec<_> = (0..scene.parts.len())
            .filter(|i| (wanted.is_empty() || wanted.contains(i)) && !except.contains(i))
            .collect();
        if selected.is_empty()
            || (self.scope == Scope::Pair
                && selected.len() < 2
                && !(self.id == Id::Collision && self.target.is_empty()))
        {
            return Err(bad(format!("not enough selected parts for {:?}", self.id)));
        }
        Ok(selected)
    }
}

#[derive(Default)]
struct Report {
    measurements: Vec<Value>,
    errors: usize,
    warnings: usize,
    failed: usize,
}

impl Report {
    fn record(
        &mut self,
        rule: &Rule,
        scene: &Scene,
        indices: &[usize],
        measured: Result<Sample>,
    ) -> Result<()> {
        if self.measurements.len() == 65_536 {
            return Err(Error::new(
                "quality_budget_exceeded",
                "more than 65536 measurements; narrow the rule target",
            ));
        }
        let objects: Vec<_> = indices.iter().map(|&i| &scene.parts[i].id).collect();
        let (actual, error, mut location, status) = match measured {
            Ok((n, at)) => {
                let delta = rule.threshold.error(n);
                if !n.is_finite() || !delta.is_finite() {
                    return Err(Error::new(
                        "precision_unverified",
                        "profile measurement outside fixed range",
                    )
                    .part(objects[0])
                    .details(json!({"rule_id":rule.id})));
                }
                let status = if delta == ZERO {
                    "pass"
                } else if delta <= rule.tolerance {
                    "within_tolerance"
                } else {
                    "fail"
                };
                (Some(n), Some(delta), at, status)
            }
            Err(e) if matches!(e.code, "quality_unverified" | "precision_unverified") => (
                None,
                None,
                json!({"reason":e.message,"details":e.details}),
                "unverified",
            ),
            Err(e) => return Err(e),
        };
        let passed = error.is_some_and(|delta| delta <= rule.tolerance);
        if !passed {
            self.failed += 1;
            self.errors += usize::from(rule.severity == Severity::Error);
            self.warnings += usize::from(rule.severity == Severity::Warning);
        }
        if indices.len() == 1 {
            location["part_id"] = json!(objects[0]);
        }
        location["scope"] = json!(rule.scope);
        self.measurements.push(json!({
            "rule_id":rule.id,"layer":rule.id.layer(),"affected_objects":objects,
            "actual":actual,"expected":rule.threshold,"error":error,"tolerance":rule.tolerance,
            "severity":rule.severity,"status":status,"passed":passed,"location":location,
            "suggestions":if passed { vec![] } else { vec![rule.id.suggestion()] },
            "auto_repairable":false
        }));
        Ok(())
    }
}

// A profile is read-only. Share world-space evidence across all rules in
// this check, never across scene revisions without the existing BVH key.
struct Evidence<'a> {
    scene: &'a Scene,
    surfaces: BTreeMap<usize, Surface>,
    luma: BTreeMap<usize, (Q, u64)>,
    trees: BTreeMap<usize, PartTrees>,
}

// A cached full BVH also tests vertex containment. Open patches must not
// participate in that implicit test: only classify the closed side explicitly.
#[derive(Default)]
struct PartTrees {
    full: std::cell::OnceCell<std::rc::Rc<Solid>>,
    patch: std::cell::OnceCell<Solid>,
}

impl PartTrees {
    fn full(&self, p: &Part) -> &Solid {
        self.full.get_or_init(|| crate::contact::query_tree(p))
    }

    fn patch(&self, p: &Part) -> &Solid {
        self.patch.get_or_init(|| {
            Solid::surface(
                &p.positions().collect::<Vec<_>>(),
                p.mesh.triangles.iter().enumerate(),
                p.parity,
            )
        })
    }
}

fn contact(
    (a, p, closed): (&PartTrees, &Part, bool),
    (b, q, other_closed): (&PartTrees, &Part, bool),
) -> (Q, [V3; 2], bool) {
    if closed && other_closed {
        let (left, right) = (a.full(p), b.full(q));
        if std::ptr::eq(left, right) {
            // query_tree keys include the complete mesh and world transform.
            // The BVH's self-query deliberately skips adjacent triangles;
            // these are two distinct instances of the same closed volume.
            let point = p.world.transform_point3(p.mesh.positions[0]);
            return (ZERO, [point; 2], true);
        }
        let (distance, witness, penetrating) = left.posed_contact(right, true, true);
        // Strict interior samples also detect coincident closed shells,
        // whose edges and vertices all lie on the other boundary.
        let penetrating = penetrating || distance == ZERO && left.intrusion(right, None).is_some();
        (distance, witness, penetrating)
    } else {
        a.patch(p).posed_contact(b.patch(q), closed, other_closed)
    }
}

impl Evidence<'_> {
    fn tree(&self, i: usize) -> &Solid {
        self.trees[&i].full(&self.scene.parts[i])
    }

    fn sample(&self, id: Id, selection: &[usize]) -> Result<Sample> {
        use Id::*;
        let scene = self.scene;
        let i = selection[0];
        let p = &scene.parts[i];
        let parts = || selection.iter().map(|&k| &scene.parts[k]);
        let surface = || &self.surfaces[&i];
        // The atlas recorded world areas during parameterization. A density
        // budget alone does not need a second topology pass.
        let area = |k: usize| decode::<Q>(scene.uv.metrics[k]["surface_area"].clone());
        let value = |v| Ok((v, json!({})));
        match id {
            Vertices => value(num(parts().map(|p| p.mesh.positions.len()).sum::<usize>())),
            Triangles => value(num(parts().map(|p| p.mesh.triangles.len()).sum::<usize>())),
            Materials => value(num(parts()
                .map(|p| p.material)
                .collect::<BTreeSet<_>>()
                .len())),
            BrdfCount => value(num(quality_gate::brdf_count(scene, parts()))),
            Roughness | Metallic => {
                let material = &scene.materials[p.material];
                Ok((
                    if id == Roughness {
                        material.roughness
                    } else {
                        material.metallic
                    },
                    json!({"material":material.id}),
                ))
            }
            WidthMm | HeightMm | DepthMm => {
                let bounds = parts().fold(p.bounds, |b, part| Bounds {
                    min: b.min.min(part.bounds.min),
                    max: b.max.max(part.bounds.max),
                });
                let axis = match id {
                    WidthMm => 0,
                    HeightMm => 1,
                    _ => 2,
                };
                Ok((
                    bounds.extent()[axis] * num(1000),
                    json!({"axis":(["x","y","z"][axis]),"bounds_m":bounds}),
                ))
            }
            HeightRatio => {
                let height = p.bounds.extent().y;
                if height == ZERO {
                    return Err(unavailable("height ratio requires a nonzero Y extent"));
                }
                Ok((
                    scene.bounds.extent().y / height,
                    json!({"axis":"y","bounds_m":p.bounds}),
                ))
            }
            MaxEdgeAltitudeRatio => Ok((p.aspect, json!({"face":p.worst_face}))),
            Closed => {
                let s = surface();
                Ok((
                    flag(s.boundary == 0),
                    json!({"edge":s.boundary_edge,"boundary_edges":s.boundary}),
                ))
            }
            Manifold => {
                let v = surface().nonmanifold_vertex;
                Ok((flag(v.is_none()), json!({"vertex":v})))
            }
            Orientation => {
                let s = surface();
                Ok((
                    flag(s.solid()),
                    json!({"edge":s.reversed_edge.or(s.boundary_edge),"signed_volume_m3":s.signed_volume}),
                ))
            }
            DegenerateTriangles => Ok((
                num(surface().degenerate),
                json!({"face":surface().first_degenerate}),
            )),
            NormalDirection => Ok((
                num(surface().bad_normals),
                json!({"face_corner":surface().first_bad_normal}),
            )),
            DuplicateVertices => {
                let mut seen = BTreeMap::new();
                let mut count = 0;
                let mut pair = None;
                for (v, point) in p.positions().enumerate() {
                    if let Some(previous) = seen.insert(point, v) {
                        pair.get_or_insert([previous, v]);
                        count += 1;
                    }
                }
                Ok((num(count), json!({"vertices":pair})))
            }
            SelfIntersection => {
                let hit = self.tree(i).self_hit(&p.mesh);
                Ok((flag(hit.is_some()), json!({"faces":hit})))
            }
            WallThicknessMm => {
                if !surface().solid() {
                    return Err(unavailable(
                        "inward wall chords require a closed outward manifold",
                    ));
                }
                let (distance, face) = quality_gate::sampled_wall(p, self.tree(i))?;
                Ok((
                    distance,
                    json!({"face":face,"samples":p.mesh.triangles.len(),
                    "method":"inward_face_centroid_chords","continuous_minimum_certified":false}),
                ))
            }
            Collision | GapMm | Contact => {
                let j = selection[1];
                let closed = [surface().solid(), self.surfaces[&j].solid()];
                let (distance, points, penetration) = contact(
                    (&self.trees[&i], p, closed[0]),
                    (&self.trees[&j], &scene.parts[j], closed[1]),
                );
                let mm = distance * num(1000);
                let witness = points.map(|point| point * num(1000));
                if !mm.is_finite() || !witness.iter().all(|point| point.is_finite()) {
                    return Err(unavailable("contact witness outside fixed range"));
                }
                let n = match id {
                    Collision => flag(penetration),
                    Contact => flag(!penetration && mm == ZERO),
                    _ => mm,
                };
                Ok((
                    n,
                    json!({"distance_mm":mm,"witness_mm":witness,"penetration":penetration,"solid":closed}),
                ))
            }
            UvOverlap => {
                // Atlas::build has tested interiors both at full precision
                // and after storage rounding. Deliberate shared owners count once.
                let ratio = decode(scene.uv.metrics[i]["overlap_ratio"].clone())?;
                Ok((
                    ratio,
                    json!({"atlas":scene.uv.sets[p.atlas].id,"owner":scene.parts[p.owner].id}),
                ))
            }
            SkinWeights => {
                let Some(rig) = &scene.rig else {
                    return Ok((ZERO, json!({"skinned_vertices":0})));
                };
                let mut count = 0;
                let mut first = None;
                for (k, row) in rig.weights[i].iter().enumerate() {
                    if row.weights.iter().any(|w| !(ZERO..=ONE).contains(w))
                        || (row.weights.iter().copied().sum::<Q>() - ONE).abs() > ONE / num(100_000)
                        || row
                            .joints
                            .iter()
                            .zip(row.weights)
                            .any(|(&j, w)| w > ZERO && usize::from(j) >= rig.joints.len())
                    {
                        first.get_or_insert(k);
                        count += 1;
                    }
                }
                Ok((
                    num(count),
                    json!({"vertex":first,"skinned_vertices":rig.weights[i].len()}),
                ))
            }
            ClothStrain => {
                let fabric = p
                    .cloth
                    .as_ref()
                    .ok_or_else(|| unavailable("part has no fabric data"))?;
                let (peak, mut row) = crate::cloth::strain::audit(p, fabric)?;
                Ok((peak, json!({"worst":row["worst"].take()})))
            }
            MaxDihedralDeg | CurvatureEntropy => {
                let s = surface();
                Ok((
                    if id == MaxDihedralDeg {
                        s.angle
                    } else {
                        s.angle_entropy
                    },
                    json!({"sharpest_edge":s.sharpest_edge}),
                ))
            }
            VerticesPerM2 => {
                let area = area(i)?;
                Ok((num(p.mesh.positions.len()) / area, json!({"area_m2":area})))
            }
            BareAreaRatio | VisualHierarchy => {
                let mut total = ZERO;
                let mut bare = ZERO;
                let mut largest = (ZERO, i);
                for &j in selection {
                    let area = area(j)?;
                    total += area;
                    if scene.bare[j] {
                        bare += area;
                    }
                    if area > largest.0 {
                        largest = (area, j);
                    }
                }
                Ok((
                    (if id == BareAreaRatio { bare } else { largest.0 }) / total,
                    json!({"largest_part":scene.parts[largest.1].id}),
                ))
            }
            TextureDetail => {
                let &(luma, count) = self.luma.get(&p.owner).ok_or_else(|| {
                    unavailable("no covered texels; configure bake and supply current maps")
                })?;
                Ok((
                    luma,
                    json!({"atlas":scene.uv.sets[p.atlas].id,"owner":scene.parts[p.owner].id,
                    "metric":"base_color.luma_std8","covered_texels":count}),
                ))
            }
        }
    }
}

impl Profile {
    pub fn audit(&self, scene: &Scene, maps_dir: &Path, geometry_only: bool) -> Result<Value> {
        if self.legacy() {
            return Err(bad("legacy must use the grade gate"));
        }
        let names = if self
            .rules
            .iter()
            .any(|r| !r.target.is_empty() || !r.exceptions.is_empty())
        {
            scene
                .parts
                .iter()
                .enumerate()
                .map(|(i, p)| (p.id.as_str(), i))
                .collect()
        } else {
            BTreeMap::new()
        };
        let mut trees = BTreeMap::new();
        let mut requested = BTreeMap::<usize, (bool, bool)>::new();
        let mut wanted = BTreeSet::new();
        let mut bound = Vec::new();
        for rule in &self.rules {
            use Id::*;
            let selection = rule.select(scene, &names)?;
            if matches!(
                rule.id,
                SelfIntersection | Contact | GapMm | Collision | WallThicknessMm
            ) {
                for &i in &selection {
                    trees.entry(i).or_default();
                }
            }
            match rule.id {
                Closed | Manifold | Orientation | DegenerateTriangles | NormalDirection
                | WallThicknessMm | Contact | GapMm | Collision | MaxDihedralDeg
                | CurvatureEntropy => {
                    for &i in &selection {
                        let options = requested.entry(i).or_default();
                        options.0 |= matches!(rule.id, MaxDihedralDeg | CurvatureEntropy);
                        options.1 |= rule.id == NormalDirection;
                    }
                }
                TextureDetail => {
                    if geometry_only {
                        return Err(bad(
                            "texture_detail requires saved maps; remove --geometry-only or disable this rule",
                        ));
                    }
                    wanted.extend(selection.iter().map(|&k| scene.parts[k].owner));
                }
                _ => {}
            }
            bound.push((rule, selection));
        }
        let mut result = if let Some(contract) = &self.requirements {
            requirements(scene, contract)?
        } else {
            json!({"scope":"evaluated native bind geometry and selected material evidence"})
        };
        let mut evidence = Evidence {
            scene,
            surfaces: BTreeMap::new(),
            luma: BTreeMap::new(),
            trees,
        };
        for (i, (angles, normals)) in requested {
            evidence
                .surfaces
                .insert(i, Surface::measure(&scene.parts[i], angles, normals)?);
        }
        if !wanted.is_empty()
            && scene.bake.is_some()
            && maps_dir
                .try_exists()
                .map_err(|e| Error::file(maps_dir, e))?
        {
            let maps = crate::maps::Maps::load(scene, maps_dir)?;
            evidence.luma = quality_gate::profile_luma(scene, &maps, &wanted)?;
        }
        let mut report = Report::default();
        for (rule, selection) in bound {
            let mut measure =
                |ids: &[usize]| report.record(rule, scene, ids, evidence.sample(rule.id, ids));
            match rule.scope {
                Scope::Scene => measure(&selection)?,
                Scope::Part => {
                    for &i in &selection {
                        measure(&[i])?;
                    }
                }
                Scope::Pair => {
                    // Report a bulk proof for disjoint bounds instead of
                    // emitting a quadratic number of empty collision rows.
                    let mut disjoint = 0usize;
                    for (k, &i) in selection.iter().enumerate() {
                        for &j in &selection[k + 1..] {
                            if rule.id == Id::Collision
                                && rule.threshold.error(ZERO) <= rule.tolerance
                            {
                                let (a, b) = (scene.parts[i].bounds, scene.parts[j].bounds);
                                if (a.max.min(b.max) - a.min.max(b.min)).min_element() < ZERO {
                                    disjoint += 1;
                                    continue;
                                }
                            }
                            measure(&[i, j])?;
                        }
                    }
                    if disjoint != 0 {
                        report.record(
                            rule,
                            scene,
                            &selection,
                            Ok((
                                ZERO,
                                json!({"method":"disjoint_world_bounds","pair_count":disjoint}),
                            )),
                        )?;
                    }
                }
            }
        }
        result["input_fingerprint"] = json!(self.fingerprint.to_string());
        result["presets"] = json!(self.presets);
        result["basic"] = json!({"status":"pass","parts":scene.parts.len(),"materials":scene.materials.len(),
            "vertices":scene.parts.iter().map(|p|p.mesh.positions.len()).sum::<usize>(),
            "triangles":scene.parts.iter().map(|p|p.mesh.triangles.len()).sum::<usize>()});
        result["summary"] = json!({"measurements":report.measurements.len(),"errors":report.errors,
            "warnings":report.warnings,"outside_limits_or_unverified":report.failed});
        result["measurements"] = Value::Array(report.measurements);
        if report.errors > 0 {
            let mut error = Error::new(
                "quality_profile_failed",
                format!("{} blocking quality findings", report.errors),
            );
            if let Some(first) = result["measurements"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["passed"] == false && r["severity"] == "error")
                && let Some(id) = first["affected_objects"][0].as_str()
            {
                error = error.part(id);
            }
            return Err(error.details(result));
        }
        Ok(result)
    }
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Industrial,
    Organic,
    Character,
    Apparel,
    Assembly,
    Stylized,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Contract {
    kind: Kind,
    parts: BTreeMap<String, Requirement>,
    #[serde(default)]
    gaps: Vec<Gap>,
    #[serde(default)]
    axes: Vec<Axis>,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Requirement {
    size_mm: V3,
    tolerance_mm: Q,
    material: String,
    roughness: [Q; 2],
    metallic: [Q; 2],
    max_dihedral_deg: Option<Q>,
    min_vertices_per_m2: Option<Q>,
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Gap {
    a: String,
    b: String,
    range_mm: [Q; 2],
}
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Axis {
    part: String,
    origin_mm: V3,
    direction: V3,
    ring: Vec<usize>,
    radius_mm: Q,
    tolerance_mm: Q,
}
fn bad(s: impl Into<String>) -> Error {
    Error::new("invalid_quality_profile", s)
}
fn interval([a, b]: [Q; 2]) -> bool {
    a >= ZERO && a <= b && b <= ONE
}
fn requirements(scene: &Scene, policy: &Contract) -> Result<Value> {
    let names = scene
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect::<BTreeMap<_, _>>();
    if !names
        .keys()
        .copied()
        .eq(policy.parts.keys().map(String::as_str))
    {
        return Err(bad("profile must cover exactly the full evaluated part set").details(json!({"actual":names.keys().collect::<Vec<_>>(),"required":policy.parts.keys().collect::<Vec<_>>()})));
    }
    let find = |name: &str| {
        names
            .get(name)
            .copied()
            .ok_or_else(|| bad(format!("unknown part {name}")))
    };
    match policy.kind {
        Kind::Apparel if !scene.groomed() && !scene.parts.iter().any(|p| p.cloth.is_some()) => {
            return Err(bad("apparel profile needs cloth or groom evidence"));
        }
        Kind::Assembly if policy.gaps.is_empty() => {
            return Err(bad("assembly needs explicit gap or support ranges"));
        }
        Kind::Organic | Kind::Stylized
            if policy
                .parts
                .values()
                .any(|r| r.max_dihedral_deg.is_none() || r.min_vertices_per_m2.is_none()) =>
        {
            return Err(bad(
                "declare intended edge angle and density for every surface",
            ));
        }
        _ => {}
    }
    let mut results = BTreeMap::new();
    let mut solids = Vec::new();
    for p in &scene.parts {
        let rule = &policy.parts[&p.id];
        if rule.size_mm.min_element() <= ZERO
            || rule.tolerance_mm < ZERO
            || !interval(rule.roughness)
            || !interval(rule.metallic)
            || rule
                .max_dihedral_deg
                .is_some_and(|x| !(ZERO..=num(180)).contains(&x))
            || rule.min_vertices_per_m2.is_some_and(|x| x <= ZERO)
        {
            return Err(bad("expected positive dimensions, nonnegative tolerance, ordered BRDF intervals and physical angles").part(&p.id));
        }
        let size = p.bounds.extent() * num(1000);
        let m = &scene.materials[p.material];
        let surface = Surface::measure(p, true, false)?;
        let area = surface.area;
        let max_angle = surface.angle;
        let density = num(p.mesh.positions.len()) / area;
        if !density.is_finite() || !size.is_finite() {
            return Err(Error::new(
                "precision_unverified",
                "part measurements outside fixed range",
            )
            .part(&p.id));
        }
        let deviation = (size - rule.size_mm).abs().max_element();
        let mut row = json!({"size_mm":size,"deviation_mm":deviation,"limit_mm":rule.tolerance_mm,"area_m2":area,"vertices_per_m2":density,"max_dihedral_deg":max_angle,"material":m.id,"roughness":m.roughness,"metallic":m.metallic});
        let geometry = if deviation > rule.tolerance_mm {
            Some((
                "size_mm",
                json!(size),
                json!(rule.size_mm),
                deviation,
                rule.tolerance_mm,
                json!({"bounds_m":p.bounds}),
            ))
        } else if let Some(limit) = rule.max_dihedral_deg
            && max_angle > limit
        {
            Some((
                "max_dihedral_deg",
                json!(max_angle),
                json!({"max":limit}),
                max_angle - limit,
                ZERO,
                json!({"edge":surface.sharpest_edge}),
            ))
        } else if let Some(limit) = rule.min_vertices_per_m2
            && density < limit
        {
            Some((
                "vertices_per_m2",
                json!(density),
                json!({"min":limit}),
                limit - density,
                ZERO,
                json!({"area_m2":area}),
            ))
        } else {
            None
        };
        if let Some((id, actual, expected, error, tolerance, location)) = geometry {
            row["measurement"] = json!({"rule_id":id,"affected_objects":[p.id],"severity":"error",
                "actual":actual,"expected":expected,"error":error,"tolerance":tolerance,
                "location":location,"suggestions":["Adjust the shape or subdivision to the declared requirements."],
                "auto_repairable":false});
            return Err(Error::new(
                "profile_geometry_mismatch",
                "dimension, feature angle or local density outside declared range",
            )
            .part(&p.id)
            .details(row));
        }
        let channel_error = |actual: Q, [lo, hi]: [Q; 2]| (actual - actual.clamp(lo, hi)).abs();
        let roughness_error = channel_error(m.roughness, rule.roughness);
        let metallic_error = channel_error(m.metallic, rule.metallic);
        if m.id != rule.material || roughness_error > ZERO || metallic_error > ZERO {
            row["measurement"] = json!({"rule_id":"material","affected_objects":[p.id],"severity":"error",
                "actual":{"id":m.id,"roughness":m.roughness,"metallic":m.metallic},
                "expected":{"id":rule.material,"roughness":rule.roughness,"metallic":rule.metallic},
                "error":{"wrong_material":m.id!=rule.material,"roughness":roughness_error,"metallic":metallic_error},
                "location":{"material":m.id},"suggestions":[Id::BrdfCount.suggestion()],"auto_repairable":false});
            return Err(Error::new(
                "profile_material_mismatch",
                "BRDF or assigned material differs from profile",
            )
            .part(&p.id)
            .details(row));
        }
        if let Some(f) = &p.cloth {
            row["strain"] = crate::quality_gate::cloth_strain(p, f)?;
        }
        let trees = PartTrees::default();
        if let Some(pair) = trees.full(p).self_hit(&p.mesh) {
            return Err(Error::new("profile_self_intersection", "crossing faces")
                .part(&p.id)
                .details(json!({"faces":pair,"measurement":{"rule_id":"self_intersection","affected_objects":[p.id],
                    "actual":1,"expected":0,"error":1,"severity":"error","location":{"faces":pair},
                    "suggestions":[Id::SelfIntersection.suggestion()],"auto_repairable":false}})));
        }
        solids.push((trees, surface.solid()));
        results.insert(&p.id, row);
    }
    let mut gaps = vec![];
    let mut declared = BTreeMap::new();
    for g in &policy.gaps {
        let (i, j) = (find(&g.a)?, find(&g.b)?);
        if i == j
            || g.range_mm[0] < ZERO
            || g.range_mm[0] > g.range_mm[1]
            || declared.insert((i.max(j), i.min(j)), g.range_mm).is_some()
        {
            return Err(bad("duplicate or invalid gap interval"));
        }
    }
    for (i, (a, closed)) in solids.iter().enumerate() {
        for (j, (b, other_closed)) in solids[..i].iter().enumerate() {
            let p = &scene.parts[i];
            let q = &scene.parts[j];
            let limit = declared.get(&(i, j));
            if limit.is_none()
                && (p.bounds.max.min(q.bounds.max) - p.bounds.min.max(q.bounds.min)).min_element()
                    < crate::fixed::ZERO
            {
                continue;
            }
            let (distance, witness, penetrating) = contact((a, p, *closed), (b, q, *other_closed));
            let mm = distance * num(1000);
            let witness = witness.map(|x| x * num(1000));
            if !mm.is_finite() || !witness.iter().all(|v| v.is_finite()) {
                return Err(
                    Error::new("precision_unverified", "gap outside fixed range").part(&p.id),
                );
            }
            let mut row = json!({"a":p.id,"b":q.id,"distance_mm":mm,"range_mm":limit,"penetration":penetrating,"witness_mm":witness});
            if penetrating || limit.is_some_and(|r| mm < r[0] || mm > r[1]) {
                let deviation = limit.map(|&[lo, hi]| (mm - mm.clamp(lo, hi)).abs());
                row["measurement"] = json!({"rule_id":"contact","affected_objects":[p.id,q.id],"severity":"error",
                    "actual":{"gap_mm":mm,"penetration":penetrating},"expected":{"gap_mm":limit,"penetration":false},
                    "error":{"gap_mm":deviation,"penetration":penetrating},"location":{"witness_mm":witness},
                    "suggestions":[Id::Contact.suggestion()],"auto_repairable":false});
                return Err(
                    Error::new("profile_contact_mismatch", "penetration or incorrect fit")
                        .part(&p.id)
                        .details(row),
                );
            }
            gaps.push(row);
        }
    }
    let mut axes = vec![];
    for rule in &policy.axes {
        let p = &scene.parts[find(&rule.part)?];
        let n = rule
            .direction
            .try_normalize()
            .ok_or_else(|| bad("zero axis"))?;
        let pts = p.positions().collect::<Vec<_>>();
        if rule.ring.len() < 3
            || rule.radius_mm <= ZERO
            || rule.tolerance_mm < ZERO
            || rule
                .ring
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != rule.ring.len()
        {
            return Err(bad(
                "need a positive radius, nonnegative tolerance and at least three distinct stations",
            ));
        }
        let mut peak = ZERO;
        let mut worst = None;
        for &i in &rule.ring {
            let d = *pts.get(i).ok_or_else(|| bad("unknown axis station"))? * num(1000)
                - rule.origin_mm;
            let error = ((d - n * d.dot(n)).length() - rule.radius_mm).abs();
            if !error.is_finite() {
                return Err(Error::new(
                    "precision_unverified",
                    "radial deviation outside fixed range",
                )
                .part(&p.id));
            }
            if error > peak {
                peak = error;
                worst = Some(i);
            }
        }
        let mut row = json!({"part":p.id,"radial_error_mm":peak,"worst_vertex":worst,"limit_mm":rule.tolerance_mm});
        if peak > rule.tolerance_mm {
            row["measurement"] = json!({"rule_id":"radial_runout_mm","affected_objects":[p.id],"severity":"error",
                "actual":peak,"expected":0,"error":peak,"tolerance":rule.tolerance_mm,"location":{"vertex":worst},
                "suggestions":["Adjust the ring radius or centre relative to the required axis."],"auto_repairable":false});
            return Err(
                Error::new("profile_axis_mismatch", "radial runout exceeds tolerance")
                    .part(&p.id)
                    .details(row),
            );
        }
        axes.push(row);
    }
    Ok(
        json!({"kind":policy.kind,"parts":results,"contacts":gaps,"axes":axes,"scope":"bind geometry and assigned BRDF factors"}),
    )
}
