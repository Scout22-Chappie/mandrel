use crate::fixed::V3;
use crate::fixed::{Affine, Matrix3, ONE, Q, ZERO, q};
use crate::{
    assembly::{self, Anchors, Attach, Entry, Instance, PartSpec},
    error::{Error, Result},
    material::{Bake, Decal, HighMesh, Material, fingerprint},
    mesh::Mesh,
    params::{self, Bindings, Pose, Values},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    studio_yaw_deg: Option<Q>,
    #[serde(default)]
    ops: Vec<crate::edit::Op>,
    archetype: Option<crate::species::Archetype>,
    anatomy: Option<crate::species::Anatomy>,
    #[serde(default)]
    rigging: crate::skinning::Rigging,
    portrait: Option<crate::human::portrait::Portrait>,
    #[serde(default)]
    morphs: Vec<crate::morph::Channel>,
    #[serde(default)]
    grooms: Vec<crate::hair::Groom>,
    #[serde(default)]
    surfaces: BTreeMap<String, crate::panel::Surface>,
    #[serde(default)]
    cloth: Vec<crate::cloth::Garment>,
    grade: Option<crate::quality_gate::Grade>,
    #[serde(default)]
    regions: BTreeMap<String, crate::quality_gate::Region>,
    skeleton: Option<Vec<crate::skinning::Joint>>,
    materials: Vec<Material>,
    bake: Option<Bake>,
    humanoid: Option<crate::human::Pattern>,
    #[serde(default)]
    parts: Vec<Entry>,
    #[serde(default)]
    templates: BTreeMap<String, Vec<Entry>>,
    #[serde(default)]
    instances: Vec<Instance>,
    #[serde(default)]
    checks: Vec<crate::contact::Check>,
    #[serde(default)]
    fits: Vec<crate::cut::Fit>,
    assembly_tolerance: Option<crate::fixed::Q>,
    max_edge_altitude_ratio: Option<crate::fixed::Q>,
}

pub fn check_id(id: &str) -> Result<()> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(Error::new(
            "invalid_id",
            format!("expected [A-Za-z0-9._-]+, got {id:?}"),
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Serialize, Debug)]
pub struct Bounds {
    pub min: V3,
    pub max: V3,
}

impl Bounds {
    pub fn from_points(mut points: impl Iterator<Item = V3>) -> Self {
        let p = points.next().expect("nonempty solid");
        points.fold(Self { min: p, max: p }, |a, b| Self {
            min: a.min.min(b),
            max: a.max.max(b),
        })
    }

    pub fn extent(self) -> V3 {
        self.max - self.min
    }
}

pub struct Part {
    pub cloth: Option<crate::cloth::FabricData>,
    pub owner: usize,
    pub id: String,
    pub material: usize,
    pub atlas: usize,
    pub parent: Option<usize>,
    pub local: Affine,
    pub world: Affine,
    pub normal_matrix: Matrix3,
    pub mesh: Mesh,
    pub bounds: Bounds,
    pub volume: crate::fixed::Q,
    pub aspect: crate::fixed::Q,
    pub worst_face: usize,
    pub decal: Option<Decal>,
    pub graduations: Option<crate::material::Graduations>,
    pub rotary: bool,
    pub high: Option<HighMesh>,
    pub anchors: Anchors,
    pub attach: Option<Attach>,
    pub parity: Q,
    pub machining: crate::cut::Machining,
    pub braid: Option<Vec<[crate::fixed::V2; 3]>>,
}

impl Part {
    pub fn positions(&self) -> impl Iterator<Item = crate::fixed::V3> + '_ {
        self.mesh
            .positions
            .iter()
            .map(|&p| self.world.transform_point3(p))
    }
}

pub struct Scene {
    pub studio_yaw_deg: Option<Q>,
    pub graph: crate::graph::Compiled,
    pub local_maps: bool,
    pub anatomy: Option<crate::species::Anatomy>,
    pub facial_points: BTreeMap<String, usize>,
    pub portrait: Option<crate::human::portrait::Portrait>,
    pub morphs: crate::morph::Shapes,
    pub human: Option<crate::human::Landmarks>,
    pub motion: Option<crate::motion::Rig>,
    pub grade: Option<crate::quality_gate::Grade>,
    pub regions: BTreeMap<String, crate::quality_gate::Region>,
    pub bare: Vec<bool>,
    pub rig: Option<crate::skinning::Rig>,
    pub materials: Vec<Material>,
    pub parts: Vec<Part>,
    pub bounds: Bounds,
    pub uv: crate::uv::Atlas,
    pub bake: Option<Bake>,
    pub fingerprint: u64,
    pub pose: Pose,
    pub assembly: Value,
    pub fits: Vec<Value>,
}

impl Scene {
    pub fn bake_world(&self, p: &Part) -> Affine {
        let mut m = p.world;
        if self.local_maps {
            m.origin = V3::ZERO
        }
        m
    }
    pub fn bake_bounds(&self) -> Bounds {
        if self.local_maps {
            Bounds::from_points(self.parts.iter().flat_map(|p| {
                p.mesh
                    .positions
                    .iter()
                    .map(|&v| p.world.transform_vector3(v))
            }))
        } else {
            self.bounds
        }
    }
    pub fn groomed(&self) -> bool {
        self.parts.iter().any(|p| p.mesh.hair.is_some())
    }
    pub fn fiber_atlas(&self, atlas: usize) -> bool {
        self.parts
            .iter()
            .any(|p| p.atlas == atlas && p.mesh.hair.is_some())
    }
    pub fn sculpted(&self) -> bool {
        self.parts
            .iter()
            .any(|p| p.mesh.sdf.is_some() || !p.mesh.panel_uv.is_empty())
    }
    pub fn coat_atlas(&self, atlas: usize) -> bool {
        self.parts
            .iter()
            .any(|p| p.atlas == atlas && self.materials[p.material].coated())
    }
    pub fn height_atlas(&self, atlas: usize) -> bool {
        self.parts.iter().any(|p| {
            p.atlas == atlas
                && self.materials[p.material]
                    .graph
                    .as_ref()
                    .is_some_and(|g| g.channels().any(|c| c.height_mm.is_some()))
        })
    }
    pub fn alpha_atlas(&self, atlas: usize) -> bool {
        self.parts
            .iter()
            .any(|p| p.atlas == atlas && self.materials[p.material].alpha_map())
    }
    pub fn emissive(&self, atlas: usize) -> bool {
        self.parts
            .iter()
            .any(|p| p.atlas == atlas && self.materials[p.material].emits())
    }
    pub fn maps_path(&self, path: &Path) -> std::path::PathBuf {
        let prefix = if self
            .bake
            .as_ref()
            .and_then(|b| b.precision.as_ref())
            .is_some_and(|p| p.purpose == crate::precision::Purpose::Preview)
        {
            "preview.maps"
        } else {
            "maps"
        };
        if self.pose.variant.is_empty() {
            path.with_extension(prefix)
        } else {
            path.with_extension(format!("{}.{prefix}", self.pose.variant))
        }
    }

    pub fn load(path: &Path, overrides: &Values) -> Result<Self> {
        let source = crate::script::source(path)?;
        let mut scene = Self::from_source(source, path, overrides)?;
        let absolute = path.canonicalize().map_err(|e| Error::file(path, e))?;
        scene.require_grade(&absolute);
        Ok(scene)
    }
    pub fn from_source(
        source: crate::script::Source,
        path: &Path,
        overrides: &Values,
    ) -> Result<Self> {
        Self::evaluate(source, path, overrides, false)
    }
    pub fn incremental(source: crate::script::Source, path: &Path) -> Result<Self> {
        Self::evaluate(source, path, &Values::new(), true)
    }
    fn evaluate(
        source: crate::script::Source,
        path: &Path,
        overrides: &Values,
        reuse: bool,
    ) -> Result<Self> {
        let mut scene =
            Self::build(source.root, source.fingerprint, overrides, reuse).map_err(|mut e| {
                if let Some(loc) = e.part_id.as_ref().and_then(|id| source.lines.get(id)) {
                    e.message = format!("{loc}: {}", e.message);
                }
                e.message = format!("{}: {}", path.display(), e.message);
                e
            })?;
        scene.fingerprint ^= source.deps;
        scene.require_grade(path);
        Ok(scene)
    }
    fn require_grade(&mut self, absolute: &Path) {
        // Repository assets are always formal, even a one-part scene
        // loaded from within its own directory.
        if absolute
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("models"))
        {
            self.grade
                .get_or_insert(crate::quality_gate::Grade::Production);
        }
    }

    #[cfg(test)]
    pub fn parse(source: &[u8]) -> Result<Self> {
        Self::parse_with(source, &Values::new())
    }

    #[cfg(test)]
    pub fn parse_with(source: &[u8], overrides: &Values) -> Result<Self> {
        let invalid = |e: serde_json::Error| Error::new("invalid_spec", e.to_string());
        Self::build(
            serde_json::from_slice(source).map_err(invalid)?,
            fingerprint(source),
            overrides,
            false,
        )
    }
    fn build(mut raw: Value, source_hash: u64, overrides: &Values, reuse: bool) -> Result<Self> {
        let _time = crate::perf::span("scene_build_ns");
        let invalid = |e: serde_json::Error| Error::new("invalid_spec", e.to_string());
        let root = raw
            .as_object_mut()
            .ok_or_else(|| Error::new("invalid_spec", "expected scene object"))?;
        let declared = match root.remove("params") {
            Some(v) => serde_json::from_value(v).map_err(invalid)?,
            None => BTreeMap::new(),
        };
        let motion: Option<crate::motion::Motion> = root
            .remove("motion")
            .map(serde_json::from_value)
            .transpose()
            .map_err(invalid)?;
        let mut inputs = overrides.clone();
        let mut drive = None;
        if let Some(m) = &motion {
            if root.contains_key("skeleton") {
                return Err(Error::new(
                    "invalid_rig",
                    "a scene-wide skin cannot also drive rigid assembly roots",
                ));
            }
            if declared.contains_key(&m.param) {
                return Err(Error::new(
                    "invalid_motion",
                    "motion.param cannot also drive geometry expressions",
                ));
            }
            drive = Some(inputs.remove(&m.param).unwrap_or(m.range[0]));
        }
        let pose = Pose::resolve(declared, &inputs)?;
        let bind = |v: &mut Value| {
            Bindings::compile(v)?.apply(v, &pose.values, &|name| {
                Err(Error::new(
                    "invalid_expression",
                    format!("{name} needs a part field"),
                ))
            })
        };
        for (field, v) in root {
            match field.as_str() {
                "parts" | "templates" => {}
                "instances" => {
                    if let Some(list) = v.as_array_mut() {
                        for inst in list {
                            if let Some(array) = inst.get_mut("array") {
                                bind(array)?;
                            }
                        }
                    }
                }
                _ => bind(v)?,
            }
        }
        if raw.pointer("/bake/bit_depth").is_some() && raw.pointer("/bake/precision").is_some() {
            return Err(crate::precision::bad(
                "choose bake.precision or legacy bake.bit_depth",
            ));
        }
        if let Some(d) = raw.pointer("/bake/bit_depth")
            && !matches!(d.as_u64(), Some(8 | 16))
        {
            return Err(Error::new("invalid_bake", "bit_depth must be 8 or 16"));
        }
        let mut spec: Spec = serde_json::from_value(raw).map_err(invalid)?;
        assembly::expand(&mut spec.parts, spec.templates, spec.instances)?;
        crate::species::archetype(
            spec.archetype,
            spec.anatomy.as_ref(),
            spec.grade,
            spec.skeleton.is_some(),
            spec.portrait.is_some(),
            spec.humanoid.is_some(),
        )?;
        let mut organic = BTreeMap::new();
        let wearer = spec.portrait.as_ref().and_then(|p| p.wearer.as_ref());
        let mut human = None;
        let mut facial_points = BTreeMap::new();
        if let Some(ref bust) = spec.portrait {
            if spec.grade != Some(crate::quality_gate::Grade::Character)
                || spec.skeleton.is_some()
                || spec.humanoid.is_some()
                || motion.is_some()
                || (wearer.is_none() && !spec.parts.is_empty())
                || !spec.regions.is_empty()
            {
                return Err(Error::new(
                    "invalid_portrait",
                    "portrait defines its anatomy, regions and rig; requires grade character",
                ));
            }
            let generated = bust.build()?;
            facial_points = generated.landmarks.vertices;
            spec.skeleton = Some(generated.joints);
            spec.regions = generated.regions;
            for (entry, part) in generated.pieces {
                organic.insert(spec.parts.len(), part);
                spec.parts.push(entry);
            }
        }
        if let Some(pattern) = spec.humanoid {
            if motion.is_some()
                || spec.skeleton.is_some()
                || !spec.regions.is_empty()
                || spec.grade != Some(crate::quality_gate::Grade::Character)
            {
                return Err(Error::new(
                    "invalid_character",
                    "humanoid defines its skeleton and regions and requires grade character",
                ));
            }
            let generated = pattern.build()?;
            human = Some(generated.landmarks);
            spec.skeleton = Some(generated.joints);
            spec.regions = generated.regions;
            for (entry, part) in generated.pieces {
                organic.insert(spec.parts.len(), part);
                spec.parts.push(entry);
            }
        }
        if !spec.cloth.is_empty()
            && pose
                .values
                .get("pose")
                .is_some_and(|&v| v != crate::fixed::ZERO && v != crate::fixed::ONE)
        {
            return Err(Error::new(
                "invalid_pose",
                "garment pose must be relaxed_stand or t_pose",
            ));
        }
        if spec.parts.is_empty() && spec.cloth.is_empty() {
            return Err(Error::new("empty_scene", "parts must not be empty"));
        }
        if let Some(b) = &spec.bake {
            b.validate()?;
        }
        if spec.max_edge_altitude_ratio.is_some_and(|r| {
            !(crate::fixed::q(8)..=crate::fixed::q(crate::condition::MACHINED_LIMIT)).contains(&r)
        }) {
            return Err(Error::new(
                "invalid_aspect",
                format!(
                    "max_edge_altitude_ratio must be in 8..={}",
                    crate::condition::MACHINED_LIMIT
                ),
            ));
        }
        let mut slots = BTreeMap::new();
        for (i, m) in spec.materials.iter().enumerate() {
            m.validate(spec.bake.is_some())?;
            if slots.insert(&m.id, i).is_some() {
                return Err(Error::new(
                    "duplicate_material",
                    format!("duplicate material '{}'", m.id),
                ));
            }
        }

        let mut ids = BTreeMap::new();
        for (i, p) in spec.parts.iter().enumerate() {
            check_id(&p.part_id).map_err(|e| e.part(&p.part_id))?;
            if ids.insert(p.part_id.clone(), i).is_some() {
                return Err(Error::new("duplicate_part", "duplicate part_id").part(&p.part_id));
            }
        }
        for op in &spec.ops {
            if !ids.contains_key(&op.part_id) {
                return Err(Error::new("missing_part", "operation target").part(&op.part_id));
            }
        }
        let count = spec.parts.len();
        let mut parents = Vec::with_capacity(count);
        let mut pending = vec![0usize; count];
        let mut children = vec![Vec::new(); count];
        let mut bindings = Vec::with_capacity(count);
        let mut visit = Vec::new();
        for (i, p) in spec.parts.iter().enumerate() {
            let mut deps = std::collections::BTreeSet::new();
            let parent = if let Some(name) = &p.parent {
                let &j = ids.get(name).ok_or_else(|| {
                    Error::new("missing_parent", format!("unknown parent '{name}'"))
                        .part(&p.part_id)
                })?;
                deps.insert(j);
                Some(j)
            } else {
                None
            };
            if p.fields["shape"]["type"] == "fitted" {
                let name = p.fields["shape"]["base"].as_str().ok_or_else(|| {
                    Error::new("invalid_panel", "missing support").part(&p.part_id)
                })?;
                deps.insert(
                    *ids.get(name)
                        .ok_or_else(|| Error::new("missing_part", name).part(&p.part_id))?,
                );
            }
            parents.push(parent);
            let program = Bindings::compile(&p.fields).map_err(|e| e.part(&p.part_id))?;
            for name in &program.dependencies {
                deps.insert(*ids.get(name).ok_or_else(|| {
                    Error::new("missing_part", format!("unknown anchor owner '{name}'"))
                        .part(&p.part_id)
                })?);
            }
            bindings.push(Some(program));
            pending[i] = deps.len();
            for j in deps {
                children[j].push(i);
            }
            if pending[i] == 0 {
                visit.push(i);
            }
        }

        // Resolve parent frames, expression references and route ends on
        // one DAG. Retain source order for topology, atlas and part IDs.
        struct Built {
            spec: PartSpec,
            mesh: Mesh,
            anchors: Anchors,
            plan: crate::cut::Plan,
            tools: Vec<Mesh>,
        }
        let mut versions = vec![None; count];
        let mut built: Vec<Option<Built>> = (0..count).map(|_| None).collect();
        let mut world = vec![crate::fixed::Affine::IDENTITY; count];
        let mut local = vec![crate::fixed::Affine::IDENTITY; count];
        while let Some(i) = visit.pop() {
            let entry = &mut spec.parts[i];
            let id = &entry.part_id;
            let lookup = |name: &str| {
                let (part, a) = params::reference(name)?;
                let j = ids[part];
                let other = built[j].as_ref().unwrap();
                let f = other
                    .anchors
                    .get(a)
                    .ok_or_else(|| Error::new("missing_anchor", format!("unknown @{name}")))?;
                Ok(f.world(world[j], world[j].basis.inverse().transpose()))
            };
            bindings[i]
                .take()
                .unwrap()
                .apply(&mut entry.fields, &pose.values, &lookup)
                .map_err(|e| e.part(id))?;
            let fields = entry.fields.as_object_mut().unwrap();
            for key in ["mount", "domain"] {
                if let Some(value) = fields.remove(key) {
                    let binding = serde_json::from_value(json!({(key):value}))
                        .map_err(|e| invalid(e).part(id))?;
                    if spec.rigging.bindings.insert(id.clone(), binding).is_some() {
                        return Err(Error::new("invalid_rig", "conflicting bindings").part(id));
                    }
                }
            }
            if fields
                .get("shape")
                .is_some_and(|s| s["type"] == "anatomical_loft")
            {
                let form = crate::human::anatomical(entry.fields.take()).map_err(|e| e.part(id))?;
                organic.insert(i, form);
            }
            let input = (reuse && !organic.contains_key(&i))
                .then(|| serde_json::to_vec(&entry.fields["shape"]).unwrap());
            let p: PartSpec = match organic.remove(&i) {
                Some(generated) => generated,
                None => {
                    serde_json::from_value(entry.fields.take()).map_err(|e| invalid(e).part(id))?
                }
            };
            let machining = spec.max_edge_altitude_ratio.is_some()
                || !p.cuts.is_empty()
                || !p.subtract.is_empty();
            if matches!(
                p.shape,
                crate::mesh::Shape::Sdf { .. }
                    | crate::mesh::Shape::Panel { .. }
                    | crate::mesh::Shape::Fitted { .. }
                    | crate::mesh::Shape::Membrane { .. }
            ) && (!p.cuts.is_empty() || !p.subtract.is_empty())
            {
                return Err(Error::new(
                    "invalid_cut",
                    "use a field difference or a panel punch before surface extraction",
                )
                .part(id));
            }
            let (mesh, generation) =
                crate::incremental::stock(input, &p.shape, machining, || match &p.shape {
                    crate::mesh::Shape::Fitted { pattern } => {
                        let j = ids[&pattern.base];
                        if world[j] != crate::fixed::Affine::IDENTITY {
                            return Err(
                                Error::new("invalid_panel", "use a model-space base").part(id)
                            );
                        }
                        pattern.build(&built[j].as_ref().unwrap().mesh)
                    }
                    crate::mesh::Shape::Panel { pattern } => pattern.build(&spec.surfaces),
                    _ => p.stock(machining, entry.placement, &lookup),
                })
                .map_err(|e| e.part(id))?;
            if !machining && !spec.ops.iter().any(|op| &op.part_id == id) {
                versions[i] = generation;
            }
            let mut anchors = p.anchors(&mesh).map_err(|e| e.part(id))?;
            let plan =
                crate::cut::Plan::new(&mesh, &mut anchors, &p.cuts).map_err(|e| e.part(id))?;
            let tools = crate::solid::prepare(&mut anchors, &p.subtract).map_err(|e| e.part(id))?;
            let parent = parents[i].map_or(crate::fixed::Affine::IDENTITY, |j| world[j]);
            local[i] = entry.placement
                * p.local(
                    &anchors,
                    parents[i].map(|j| &built[j].as_ref().unwrap().anchors),
                    parent,
                    &lookup,
                )
                .map_err(|e| e.part(id))?;
            world[i] = parent * local[i];
            built[i] = Some(Built {
                spec: p,
                mesh,
                anchors,
                plan,
                tools,
            });
            for &child in &children[i] {
                pending[child] -= 1;
                if pending[child] == 0 {
                    visit.push(child);
                }
            }
        }
        if let Some(i) = pending.iter().position(|&n| n != 0) {
            let blocked: Vec<_> = bindings
                .iter()
                .enumerate()
                .filter_map(|(i, v)| v.as_ref().map(|_| &spec.parts[i].part_id))
                .collect();
            let code = if bindings
                .iter()
                .flatten()
                .any(|b| !b.dependencies.is_empty())
            {
                "dependency_cycle"
            } else {
                "parent_cycle"
            };
            return Err(Error::new(code, "cyclic assembly or anchor reference")
                .part(&spec.parts[i].part_id)
                .details(json!({"blocked":blocked})));
        }

        let mut parts: Vec<Part> = Vec::with_capacity(count);
        let mut shared = BTreeMap::new();
        let mut domains = Vec::new();
        let mut shapes = Vec::new();
        let mut bare = Vec::new();
        for (i, (entry, body)) in spec.parts.into_iter().zip(built).enumerate() {
            let Built {
                spec: p,
                mut mesh,
                anchors,
                plan,
                tools: differences,
            } = body.unwrap();
            let mut machining = plan
                .subtract(&mut mesh, &p.shape, world[i])
                .map_err(|e| e.part(&entry.part_id))?;
            let &material = slots.get(&entry.material).ok_or_else(|| {
                Error::new(
                    "missing_material",
                    format!("unknown material '{}'", entry.material),
                )
                .part(&entry.part_id)
            })?;
            if spec.materials[material].fiber() {
                return Err(
                    Error::new("invalid_material", "fiber requires a groom").part(&entry.part_id)
                );
            }
            if spec.materials[material].finish.as_ref().is_some_and(|f| {
                matches!(
                    f.pattern,
                    crate::material::Pattern::Jersey | crate::material::Pattern::CottonTwill
                )
            }) {
                return Err(Error::new(
                    "invalid_material",
                    "jersey and cotton_twill require pattern coordinates from cloth",
                )
                .part(&entry.part_id));
            }
            if p.decal.is_some()
                && spec.materials[material]
                    .finish
                    .as_ref()
                    .is_some_and(|f| f.pigment.is_some())
            {
                return Err(Error::new(
                    "invalid_material",
                    "decal and volume pigment share a projection slot",
                )
                .part(&entry.part_id));
            }
            let rotary = matches!(
                p.shape,
                crate::mesh::Shape::Cylinder { .. } | crate::mesh::Shape::Lathe { .. }
            );
            let limit = spec.max_edge_altitude_ratio.or_else(|| {
                (!p.cuts.is_empty()
                    || !p.subtract.is_empty()
                    || matches!(
                        p.shape,
                        crate::mesh::Shape::Sweep { .. } | crate::mesh::Shape::Loft { .. }
                    ))
                .then_some(crate::fixed::q(crate::condition::MACHINED_LIMIT))
            });
            if let Some(limit) = limit {
                if differences.is_empty() {
                    crate::condition::finish(&mut mesh, &p.shape, world[i], limit)
                        .map_err(|e| e.part(&entry.part_id))?;
                }
                // Condition each solid difference while both exact source
                // planes and the ownership of its openings are available.
                for (operation, tool) in p.subtract.iter().zip(differences) {
                    operation
                        .apply(&mut mesh, &p.shape, tool, world[i], &mut machining, limit)
                        .map_err(|e| e.part(&entry.part_id))?;
                }
            }
            if spec.ops.iter().any(|op| op.part_id == entry.part_id) {
                mesh.project_charts(&p.shape);
            }
            crate::edit::apply(&mut mesh, world[i], &entry.part_id, &spec.ops)
                .map_err(|e| e.part(&entry.part_id))?;
            if !mesh.panel_uv.is_empty() && mesh.panel_uv.len() != mesh.triangles.len() {
                return Err(
                    Error::new("invalid_panel", "remeshing changed seam coordinates")
                        .part(&entry.part_id),
                );
            }
            // Carry physical thread coordinates across UV strip boundaries.
            // Quantize pairs of strands, never the wire or the hose diameter.
            let braid = if let Some(finish) = &spec.materials[material].finish
                && matches!(finish.pattern, crate::material::Pattern::Braid)
            {
                if mesh.strips.is_empty() || !p.cuts.is_empty() || !p.subtract.is_empty() {
                    return Err(Error::new("invalid_material", "braid needs an uncut sweep")
                        .part(&entry.part_id));
                }
                let period = finish.period_mm / crate::fixed::q(1000);
                let mut spans = Vec::new();
                for &(start, perimeter) in &mesh.strips {
                    let repeats =
                        (perimeter / (crate::fixed::TWO * period)).round() * crate::fixed::TWO;
                    if repeats == crate::fixed::ZERO {
                        return Err(Error::new(
                            "invalid_material",
                            "braid period too large for the section",
                        )
                        .part(&entry.part_id));
                    }
                    spans.push((start, repeats * period / perimeter));
                }
                Some(
                    mesh.charts
                        .iter()
                        .map(|(key, uv)| {
                            if *key < 2 {
                                [crate::fixed::V2::ZERO; 3]
                            } else {
                                let (start, scale) = spans[*key as usize - 2];
                                uv.map(|v| crate::fixed::V2::new(v.x * scale, start + v.y))
                            }
                        })
                        .collect(),
                )
            } else if spec.materials[material]
                .finish
                .as_ref()
                .is_some_and(|f| (19..=22).contains(&(f.pattern as u32)))
                && mesh.panel_uv.is_empty()
            {
                mesh.project_charts(&p.shape);
                Some(mesh.charts.iter().map(|(_, uv)| *uv).collect())
            } else {
                None
            };
            if braid.is_some() {
                versions[i] = None;
            }
            bare.push(
                crate::quality_gate::primitive(&p.shape)
                    && p.cuts.is_empty()
                    && p.subtract.is_empty(),
            );
            shapes.push(p.shape);
            let normal_matrix = world[i].basis.inverse().transpose();
            let (bounds, volume, aspect, worst_face) =
                crate::incremental::inspect(versions[i], world[i], || {
                    mesh.inspect(world[i], normal_matrix)
                })
                .map_err(|e| e.part(&entry.part_id))?;
            if limit.is_some_and(|max| aspect > max) {
                return Err(Error::new(
                    "sliver",
                    format!("face {worst_face}: longest edge/altitude {aspect}"),
                )
                .part(&entry.part_id));
            }
            if spec.bake.is_none()
                && (p.decal.is_some() || p.high.is_some() || p.graduations.is_some())
            {
                return Err(Error::new(
                    "missing_bake",
                    "decals and high meshes require bake settings",
                )
                .part(&entry.part_id));
            }
            if let Some(decal) = &p.decal {
                decal.validate().map_err(|e| e.part(&entry.part_id))?;
                if !rotary && decal.projection != crate::material::Projection::Planar {
                    return Err(Error::new(
                        "invalid_decal",
                        "curved tracks require a cylinder or lathe",
                    )
                    .part(&entry.part_id));
                }
            }
            if let Some(g) = &p.graduations {
                g.validate().map_err(|e| e.part(&entry.part_id))?;
                if !rotary || p.decal.as_ref().is_some_and(|d| d.id == g.id) {
                    return Err(Error::new(
                        "invalid_graduations",
                        "graduations require a cylinder or lathe and a unique layer ID",
                    )
                    .part(&entry.part_id));
                }
            }
            let high = if let Some(high) = p.high {
                if !high.cage.is_finite() || high.cage <= ZERO {
                    return Err(Error::new(
                        "invalid_cage",
                        "cage distance must be finite and positive",
                    )
                    .part(&entry.part_id));
                }
                let id = format!("{}/high", entry.part_id);
                let mesh = high.shape.build().map_err(|e| e.part(&id))?;
                mesh.inspect(world[i], normal_matrix)
                    .map_err(|e| e.part(&id))?;
                Some(HighMesh {
                    cage: high.cage,
                    mesh,
                })
            } else {
                None
            };
            let domain = p.atlas.or_else(|| spec.materials[material].atlas.clone());
            if let Some(id) = &domain {
                check_id(id).map_err(|e| e.part(&entry.part_id))?;
                if spec.bake.is_none() {
                    return Err(
                        Error::new("missing_bake", "named atlases need bake settings")
                            .part(&entry.part_id),
                    );
                }
            }
            let name = domain.unwrap_or_else(|| "main".into());
            let atlas = domains.iter().position(|n| n == &name).unwrap_or_else(|| {
                domains.push(name);
                domains.len() - 1
            });
            let mut owner = i;
            if let Some(key) = entry.shared {
                if !spec.materials[material].self_ao_only
                    || high.is_some()
                    || world[i].basis.determinant() <= ZERO
                    || world[i]
                        .basis
                        .0
                        .iter()
                        .any(|v| (v.length() - ONE).abs() > ONE / q(100_000))
                {
                    return Err(Error::new("invalid_instance","share_mesh requires a proper rigid transform, self_ao_only and no high projection").part(&entry.part_id));
                }
                owner = *shared.entry((key, atlas, material)).or_insert(i);
                if owner != i {
                    if spec.materials[material].graph.as_ref().is_some_and(|g| {
                        g.nodes.values().any(|n| {
                            matches!(
                                n,
                                crate::graph::Node::WorldMm | crate::graph::Node::PhotoBlend { .. }
                            )
                        })
                    }) {
                        return Err(Error::new(
                            "invalid_instance",
                            "world-space graph needs independent UVs, remove share_mesh",
                        )
                        .part(&entry.part_id));
                    }
                    let a = &parts[owner];
                    if a.mesh.positions != mesh.positions
                        || a.mesh.triangles != mesh.triangles
                        || a.mesh.charts != mesh.charts
                        || a.mesh.stitches != mesh.stitches
                        || a.mesh.panel_uv != mesh.panel_uv
                        || json!(a.decal) != json!(p.decal)
                        || json!(a.graduations) != json!(p.graduations)
                    {
                        return Err(Error::new(
                            "invalid_instance",
                            format!("geometry or finish differs from {}", a.id),
                        )
                        .part(&entry.part_id));
                    }
                }
            }
            parts.push(Part {
                cloth: None,
                owner,
                braid,
                atlas,
                machining,
                rotary,
                graduations: p.graduations,
                anchors,
                attach: p.attach,
                parity: world[i].basis.determinant().signum(),
                decal: p.decal,
                high,
                id: entry.part_id,
                material,
                parent: parents[i],
                local: local[i],
                world: world[i],
                normal_matrix,
                mesh,
                bounds,
                volume,
                aspect,
                worst_face,
            });
        }
        if spec.skeleton.is_none()
            && (!spec.rigging.bindings.is_empty()
                || !spec.rigging.domains.is_empty()
                || spec.rigging.cycle.is_some())
        {
            return Err(Error::new(
                "invalid_rig",
                "binding or cycle without skeleton",
            ));
        }
        if spec.skeleton.is_some() && wearer.is_none() {
            crate::skinning::model_space(&mut parts)?;
        }
        if let Some(w) = wearer {
            w.prepare(&mut parts);
        }
        for garment in spec.cloth {
            if wearer.is_some() {
                eprintln!("XPBD {}", garment.part_id);
            }
            let id = &garment.part_id;
            check_id(id)?;
            if ids.insert(id.clone(), parts.len()).is_some() {
                return Err(Error::new("duplicate_part", "duplicate cloth").part(id));
            }
            if motion.is_some()
                || (spec.skeleton.is_some()
                    && wearer.is_none()
                    && !spec.rigging.bindings.contains_key(id))
            {
                return Err(Error::new(
                    "invalid_pattern",
                    "cloth requires fixed collider frames, supply target pose via parameters",
                )
                .part(id));
            }
            let &material = slots
                .get(&garment.material)
                .ok_or_else(|| Error::new("missing_material", &garment.material).part(id))?;
            let name = spec.materials[material]
                .atlas
                .clone()
                .unwrap_or_else(|| "main".into());
            let atlas = domains.iter().position(|n| n == &name).unwrap_or_else(|| {
                domains.push(name);
                domains.len() - 1
            });
            parts.push(
                garment
                    .build(&parts, material, atlas)
                    .map_err(|e| e.part(id))?,
            );
            bare.push(false);
        }
        if let Some(w) = wearer {
            w.flatten(&mut parts)?;
        }
        if !spec.grooms.is_empty() {
            if pose
                .values
                .get("style")
                .is_some_and(|&v| v != crate::fixed::ZERO && v != crate::fixed::ONE)
            {
                return Err(Error::new("invalid_style", "expected crop or parted"));
            }
            if motion.is_some()
                || (spec.skeleton.is_some()
                    && spec.portrait.is_none()
                    && spec
                        .grooms
                        .iter()
                        .any(|g| !spec.rigging.bindings.contains_key(&g.part_id)))
            {
                return Err(Error::new(
                    "invalid_groom",
                    "provide colliders in the target pose",
                ));
            }
            for mut g in spec.grooms {
                if wearer.is_some() && ids.contains_key("arm_L") && g.part_id == "scalp" {
                    g.exclude.extend(["arm_L".into(), "arm_R".into()]);
                }
                let id = &g.part_id;
                check_id(id)?;
                if ids.insert(id.clone(), parts.len()).is_some() {
                    return Err(Error::new("duplicate_part", "duplicate groom").part(id));
                }
                let &material = slots
                    .get(&g.material)
                    .ok_or_else(|| Error::new("missing_material", &g.material).part(id))?;
                let m = &spec.materials[material];
                let name = m.atlas.as_ref().ok_or_else(|| {
                    Error::new("invalid_groom", "use a dedicated fiber atlas").part(id)
                })?;
                let index = domains.iter().position(|k| k == name).unwrap_or_else(|| {
                    domains.push(name.clone());
                    domains.len() - 1
                });
                if !m.fiber()
                    || m.opacity != ONE
                    || m.clearcoat.is_some()
                    || parts
                        .iter()
                        .any(|p| p.atlas == index && p.mesh.hair.is_none())
                {
                    return Err(Error::new(
                        "invalid_groom",
                        "expected fiber on a separate atlas, no opacity blend or coat",
                    )
                    .part(id));
                }
                parts.push(g.build(&parts, material, index).map_err(|e| e.part(id))?);
                bare.push(false);
            }
        }
        let bounds = Bounds::from_points(parts.iter().flat_map(|p| [p.bounds.min, p.bounds.max]));
        if motion.is_some()
            && spec.bake.is_some()
            && let Some(p) = parts
                .iter()
                .find(|p| !spec.materials[p.material].self_ao_only)
        {
            return Err(
                Error::new("invalid_motion", "animated atlases require self_ao_only").part(&p.id),
            );
        }
        let motion = motion.map(|m| m.compile(&parts)).transpose()?;
        if wearer.is_some() {
            eprintln!("Unwrapping assembled meshes");
        }
        let graph = crate::graph::Compiled::new(
            &spec.materials,
            spec.bake.as_ref().is_some_and(|b| b.precision.is_some()),
            &parts,
        )?;
        if let Some(b) = &spec.bake {
            for (id, edges) in &b.material_boundaries {
                let p = parts.iter().find(|p| p.id == *id).ok_or_else(|| {
                    Error::new("invalid_bake", format!("unknown boundary part {id}"))
                })?;
                for &[a, b] in edges {
                    if a == b
                        || !p
                            .mesh
                            .triangles
                            .iter()
                            .any(|f| f.indices.contains(&a) && f.indices.contains(&b))
                    {
                        return Err(Error::new(
                            "invalid_bake",
                            format!("unknown boundary edge {a},{b}"),
                        )
                        .part(id));
                    }
                }
            }
        }
        let local_maps = !graph.code.is_empty()
            && graph.world_materials.is_empty()
            && spec.skeleton.is_none()
            && motion.is_none()
            && parts.iter().all(|p| {
                let m = &spec.materials[p.material];
                m.graph.is_some()
                    && m.self_ao_only
                    && p.high.is_none()
                    && p.decal.is_none()
                    && p.graduations.is_none()
                    && p.cloth.is_none()
                    && p.mesh.hair.is_none()
                    && p.braid.is_none()
            });
        if spec.skeleton.is_some() || wearer.is_some() || motion.is_some() {
            versions.clear();
        }
        let uv = crate::incremental::atlas(
            &mut parts,
            &shapes,
            domains,
            spec.bake.as_ref(),
            local_maps,
            &versions,
        )?;
        if wearer.is_some() {
            let i = ids["head"];
            let mut head = std::collections::BTreeSet::new();
            let mut trunk = std::collections::BTreeSet::new();
            for (tri, face) in parts[i].mesh.triangles.iter().zip(&uv.parts[i]) {
                if tri.indices.iter().any(|v| {
                    parts[i].mesh.positions[*v as usize].y
                        > -crate::fixed::q(15) / crate::fixed::q(100)
                }) {
                    head.insert(face.island);
                } else {
                    trunk.insert(face.island);
                }
            }
            spec.regions.get_mut("torso").unwrap().charts =
                trunk.difference(&head).copied().collect();
            spec.regions.get_mut("head").unwrap().charts = head.into_iter().collect();
        }
        let mut rig = spec
            .skeleton
            .map(|j| {
                crate::skinning::Rig::bind(
                    j,
                    &parts,
                    human.as_ref(),
                    spec.portrait.is_some(),
                    spec.rigging,
                )
            })
            .transpose()?;
        let mut generated = BTreeMap::new();
        if let Some(ref bust) = spec.portrait {
            generated = bust.targets(&parts, rig.as_mut().unwrap())?;
        }
        if let Some(w) = wearer {
            w.bind(&parts, rig.as_mut().unwrap());
        }
        if let Some(r) = &mut rig {
            r.apply_mounts();
        }
        let morphs = crate::morph::compile(&parts, &spec.materials, spec.morphs, generated)?;
        if let Some(cycle) = rig.as_ref().and_then(|r| r.cycle.as_ref()) {
            for shape in morphs.values().flatten() {
                if shape.keys.last() != Some(&[cycle.seconds, shape.keys[0][1]]) {
                    return Err(Error::new(
                        "invalid_morph",
                        format!("{} does not loop at {}s", shape.name, cycle.seconds),
                    ));
                }
            }
        }
        if spec.studio_yaw_deg.is_some_and(|v| !v.is_finite()) {
            return Err(Error::new("invalid_lighting", "non-finite studio rotation"));
        }
        let mut scene = Self {
            studio_yaw_deg: spec
                .studio_yaw_deg
                .or_else(|| (!graph.code.is_empty()).then_some(ZERO)),
            graph,
            local_maps,
            anatomy: spec.anatomy,
            portrait: spec.portrait,
            morphs,
            facial_points,
            human,
            motion,
            assembly: Value::Null,
            fits: Vec::new(),
            grade: if rig.is_some() {
                Some(crate::quality_gate::Grade::Character)
            } else {
                spec.grade
            },
            rig,
            regions: spec.regions,
            bare,
            fingerprint: if pose.variant.is_empty() {
                source_hash
            } else {
                source_hash.rotate_left(1) ^ fingerprint(pose.variant.as_bytes())
            },
            pose,
            bake: spec.bake,
            parts,
            materials: spec.materials,
            bounds,
            uv,
        };
        for (k, set) in scene.uv.sets.iter().enumerate() {
            if scene.alpha_atlas(k)
                && scene.parts.iter().any(|p| {
                    p.atlas == k && (!scene.materials[p.material].alpha_map() || p.decal.is_some())
                })
            {
                return Err(Error::new(
                    "invalid_graph",
                    "opacity needs a dedicated atlas without legacy decals",
                )
                .part(&set.id));
            }
        }
        if let Some(t) = drive {
            scene.set_motion(t)?;
        }
        scene.fits = crate::cut::fits(&scene.parts, &spec.fits)?;
        scene.assembly = crate::contact::audit(
            &scene.parts,
            &spec.checks,
            &spec.fits,
            spec.assembly_tolerance,
        )?;
        Ok(scene)
    }

    pub fn report(&self) -> Value {
        // Only certified meshes reach this point. A broken face, normal or
        // link fails the command in Mesh::inspect at its first offending ID.
        let metrics =
            |vertices: usize, triangles: usize, bounds: Bounds, volume: crate::fixed::Q| {
                let edges = triangles * 3 / 2;
                json!({
                    "vertices":vertices, "triangles":triangles, "edges":edges, "aabb":bounds,
                    "euler_characteristic":vertices as i64 - edges as i64 + triangles as i64,
                    "signed_volume":volume, "degenerate_triangles":0, "invalid_normals":0,
                    "non_watertight_edges":0, "inconsistent_edges":0,
                    "manifold":true, "watertight":true, "outward":true
                })
            };
        let open = |x: &mut Value, b: usize| {
            let t = x["triangles"].as_u64().unwrap();
            let v = x["vertices"].as_u64().unwrap();
            let e = (3 * t + b as u64) / 2;
            x["edges"] = json!(e);
            x["euler_characteristic"] = json!(v as i64 + t as i64 - e as i64);
            x["non_watertight_edges"] = json!(b);
            x["watertight"] = json!(false);
            x["outward"] = Value::Null;
        };
        let mut perimeter = 0;
        let mut vertices = 0;
        let mut triangles = 0;
        let mut volume = crate::fixed::ZERO;
        let mut parts = Vec::new();
        for (i, p) in self.parts.iter().enumerate() {
            let v = p.mesh.positions.len();
            let t = p.mesh.triangles.len();
            let mut report = metrics(v, t, p.bounds, p.volume);
            report["max_edge_altitude_ratio"] = json!(p.aspect);
            report["worst_face"] = json!(p.worst_face);
            report["part_id"] = json!(p.id);
            if let Some(h) = &p.mesh.hair {
                perimeter += h.boundary;
                open(&mut report, h.boundary);
                report["hair"] = h.report.clone();
            }
            if let Some(ref sdf) = p.mesh.sdf {
                report["sdf"] = json!(sdf);
            }
            if let Some(c) = &p.cloth {
                report["cloth"] = c.report.clone();
            }
            if !p.mesh.route.is_null() {
                report["route"] = p.mesh.route.clone();
            }
            if !p.mesh.edit_metrics.is_empty() {
                report["edit_metrics"] = json!(p.mesh.edit_metrics);
            }
            if !p.machining.report.is_null() {
                report["machining"] = p.machining.report.clone();
            }
            report["uv"] = self.uv.metrics[i].clone();
            if p.owner != i {
                report["shared_with"] = json!(self.parts[p.owner].id);
            }
            report["material"] = json!(self.materials[p.material].id);
            report["parent"] = json!(p.parent.map(|i| &self.parts[i].id));
            if let Some(h) = &p.high {
                report["high"] = json!({"vertices":h.mesh.positions.len(),"triangles":h.mesh.triangles.len(),"cage":h.cage});
            }
            if let Some(d) = &p.decal {
                report["decal"] = json!(d);
            }
            if let Some(g) = &p.graduations {
                report["graduations"] = json!(g);
            }
            report["world_matrix"] = json!(p.world.columns());
            report["anchors"] = json!(
                p.anchors
                    .iter()
                    .map(|(name, a)| (name, a.world(p.world, p.normal_matrix)))
                    .collect::<BTreeMap<_, _>>()
            );
            if let Some(a) = &p.attach {
                report["attach"] = json!(a);
            }
            parts.push(report);
            vertices += v;
            triangles += t;
            volume += p.volume;
        }
        let mut result = json!({
            "quality_status":"not_checked","assembly":self.assembly,
            "uv": self.uv.total, "bake":self.bake,
            "parts":parts, "materials":self.materials,
            "total":metrics(vertices,triangles,self.bounds,volume),
            "warnings":self.warnings()
        });
        if !self.graph.code.is_empty() {
            result["graphs"] = json!(self.graph.reports);
            result["sampling"] = crate::graph_audit::sampling(self);
        }
        if perimeter > 0 {
            open(&mut result["total"], perimeter);
        }
        if !self.pose.values.is_empty() {
            result["params"] = json!(self.pose.values);
        }
        result["total"]["max_edge_altitude_ratio"] = json!(
            self.parts
                .iter()
                .map(|p| p.aspect)
                .fold(crate::fixed::ZERO, crate::fixed::Q::max)
        );
        let walls = self.parts.iter().flat_map(|p| &p.machining.walls);
        if let Some(min) = walls.clone().map(|&(_, d)| d).min() {
            result["machining"] =
                json!({"minimum_wall":min,"feature_count":walls.count(),"fits":self.fits});
        }
        result
    }

    // Broad phase only. Connected components touching the lowest plane are
    // supported. Intersections are measured relative to the smaller AABB.
    fn warnings(&self) -> Vec<Value> {
        let eps = self.bounds.extent().max_element() / q(100000);
        let mut touching = vec![Vec::new(); self.parts.len()];
        let spatial =
            crate::contact::BroadPhase::new(self.parts.iter().map(|p| p.bounds).collect());
        let mut nearby = Vec::new();
        let mut warnings = Vec::new();
        let mut stack = Vec::new();
        for (i, a) in self.parts.iter().enumerate() {
            if a.bounds.min.y - self.bounds.min.y <= eps {
                stack.push(i);
            }
            nearby.clear();
            spatial.following(i, eps, ZERO, &mut nearby);
            nearby.sort_unstable();
            for &j in &nearby {
                let b = &self.parts[j];
                let d = a.bounds.max.min(b.bounds.max) - a.bounds.min.max(b.bounds.min);
                if d.min_element() < -eps {
                    continue;
                }
                touching[i].push(j);
                touching[j].push(i);
                if d.min_element() > ZERO {
                    let volume = |v: V3| v.element_product();
                    let fraction =
                        volume(d) / volume(a.bounds.extent()).min(volume(b.bounds.extent()));
                    if fraction >= crate::fixed::q(85) / crate::fixed::q(100) {
                        let mut warning = json!({"kind":"aabb_overlap","parts":[a.id,b.id],"fraction_of_smaller":fraction});
                        if self.assembly["full_assembly"] == true {
                            let contact = self.assembly["contacts"]
                                .as_array()
                                .expect("assembly audit")
                                .iter()
                                .any(|c| c["parts"] == warning["parts"]);
                            warning["mesh_relation"] = if contact {
                                json!("contact")
                            } else {
                                json!("separated")
                            };
                        }
                        warnings.push(warning);
                    }
                }
            }
        }
        let mut supported = vec![false; self.parts.len()];
        while let Some(i) = stack.pop() {
            if !supported[i] {
                supported[i] = true;
                stack.extend(&touching[i]);
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            if !supported[i] {
                warnings.push(json!({"kind":"aabb_floating", "part_id":p.id,
                    "above_ground":p.bounds.min.y - self.bounds.min.y}));
            }
        }
        warnings
    }
}
