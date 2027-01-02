use super::*;
use crate::{
    cli::Adapter,
    fit::{Lens, Projection},
};
use redline::{Line, paint};
use subpixel::{anchor, directed, segments};
pub(super) const OPS: &[&str] = &[
    "redline_reverse",
    "redline_compare",
    "path_project",
    "path_material",
    "texture_review",
    "path_bind",
    "path_query",
    "path_save",
    "path_load",
    "preflight",
    "reference_open",
    "native_open",
    "native_save",
    "native_edit",
    "native_query",
    "image_evidence",
    "node_edit",
    "version_diff",
    "restore_region",
    "amend",
    "branch",
    "checkout",
    "image_coordinates",
    "pick",
    "mesh_edit",
    "inspect_defects",
    "repair",
    "constrain",
    "register_solid",
    "solve_regions",
    "release_constraint",
    "camera_calibrate",
    "camera_lock",
    "project",
    "unproject",
    "redline_draw",
    "redline_trace",
    "redline_edit",
    "redline_lock",
    "redline_unlock",
    "redline_query",
    "redline_load",
    "blockout",
    "form",
    "bind_silhouette",
    "bind_curve",
    "freeze_contract",
    "compare",
    "silhouette_extract",
    "error_regions",
    "review_overlay",
    "align_step",
    "align_until",
    "adaptive_refine",
    "modify_region",
    "preview",
    "verify_alignment",
    "save_verified",
    "verify_artifact",
    "session_save",
    "session_load",
];
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reference {
    pub id: String,
    pub image: PathBuf,
    pub size: [usize; 2],
    pub fingerprint: String,
    #[serde(skip)]
    pub pixels: Arc<Vec<[u16; 4]>>,
    #[serde(skip)]
    pub rgba: Arc<Vec<u8>>,
}
impl Reference {
    pub fn open(id: String, image: PathBuf) -> Result<Self> {
        redline::id(&id)?;
        let bytes = crate::script::read(&image)?;
        if bytes.windows(6).any(|w| w == b"Exif\0\0") || bytes.windows(4).any(|w| w == b"eXIf") {
            return Err(Error::new(
                "invalid_reference",
                "normalize orientation and strip EXIF before annotation",
            ));
        }
        let (w, h, colors, hash) = crate::sample::encoded(&image)
            .map_err(|e| Error::new("invalid_reference", e.message))?;
        if crate::material::fingerprint(&bytes) != hash {
            return Err(bad("reference changed during decode"));
        }
        let pixels = colors;
        let rgba = pixels
            .iter()
            .flat_map(|p| p.map(|v| ((u32::from(v) + 128) / 257) as u8))
            .collect::<Vec<_>>();
        Ok(Self {
            id,
            image,
            size: [w, h],
            fingerprint: hash.to_string(),
            pixels: Arc::new(pixels),
            rgba: Arc::new(rgba),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub key: Key,
    pub part: String,
    pub vertices: Vec<usize>,
    pub back: Vec<usize>,
    pub thickness_mm: Option<Q>,
    pub center_mm: Q,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    #[serde(default)]
    pub evidence: Option<evidence::Edges>,
    #[serde(default)]
    pub solids: Vec<certificate::Baseline>,
    #[serde(default)]
    pub regions: Vec<Region>,
    pub constraints: BTreeMap<String, constraints::Rule>,
    pub image: Option<Reference>,
    pub camera: Option<Camera>,
    #[serde(with = "redline::stored")]
    pub lines: BTreeMap<String, Line>,
    pub bindings: BTreeMap<String, Binding>,
    pub generated: bool,
    #[serde(skip)]
    pub frozen: Option<Arc<Contract>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contract {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pose: Option<glb::Pose>,
    pub version: String,
    pub view: View,
    pub limit_px: Q,
    pub adapter: Adapter,
    pub scope: String,
    pub keys: Vec<Key>,
    pub policy: Value,
    pub protection: Vec<Protection>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Protection {
    key: Key,
    #[serde(with = "super::numeric::indexed_points")]
    protected_mm: Vec<(usize, V3)>,
    transform: Affine,
    original_count: usize,
    thickness: Vec<Thickness>,
}
impl Contract {
    pub fn protect(&self, rev: &Revision) -> Result<()> {
        let src = rev.src()?;
        if self
            .protection
            .iter()
            .map(|p| p.key)
            .ne(self.keys.iter().copied())
        {
            return Err(bad("incomplete protection scope"));
        }
        for p in &self.protection {
            let g = src.geometry(p.key, &rev.changes)?;
            if src.world(p.key.node)? != p.transform
                || g.points.len() < p.original_count
                || !g.removed.is_empty()
            {
                return Err(Error::new(
                    "constraint_conflict",
                    format!("changed transform or removed stations {:?}", p.key),
                ));
            }
            for &(i, q) in &p.protected_mm {
                if g.points.get(i) != Some(&q) {
                    return Err(Error::new(
                        "constraint_conflict",
                        format!("changed locked vertex {i} in {:?}", p.key),
                    ));
                }
            }
            for t in &p.thickness {
                t.check(&g.points, p.transform)?
            }
        }
        Ok(())
    }
}
impl View {
    pub fn reference(&self) -> Result<&Reference> {
        self.image
            .as_ref()
            .ok_or_else(|| bad("reference_open required"))
    }
    pub fn camera(&self) -> Result<&Camera> {
        self.camera
            .as_ref()
            .ok_or_else(|| bad("camera_lock required"))
    }
    pub fn line(&self, id: &str) -> Result<&Line> {
        self.lines
            .get(id)
            .ok_or_else(|| bad(format!("unknown line {id}")))
    }
    pub fn unlocked(&self, id: &str) -> Result<Line> {
        let l = self.line(id)?;
        if l.locked {
            return Err(bad(format!("locked line {id}")));
        }
        Ok(l.clone())
    }
    fn check(&self, id: &str) -> Result<()> {
        if self.reference()?.id != id {
            return Err(bad("wrong reference"));
        }
        Ok(())
    }
    pub fn contract(&self) -> Result<&Contract> {
        self.frozen
            .as_deref()
            .ok_or_else(|| bad("freeze_contract required before measurement"))
    }
}
impl Revision {
    pub fn src(&self) -> Result<&glb::Source> {
        self.source.as_deref().ok_or_else(|| bad("no active MGB"))
    }
    pub fn make_contract(
        &self,
        scope: String,
        limit_px: Q,
        adapter: Adapter,
        pose: Option<glb::Pose>,
    ) -> Result<Contract> {
        if let Some(ref at) = pose {
            let evaluated = self.at_pose(at)?;
            let mut contract = evaluated.freeze_geometry(scope, limit_px, adapter, true)?;
            contract.policy["pose"] = json!(at);
            contract.policy["fixed_model"] =
                json!(artifact::hash(&self.src()?.encode(&self.changes)?.0));
            contract.pose = pose;
            return Ok(contract);
        }
        self.freeze_geometry(scope, limit_px, adapter, false)
    }
    // Pose overrides exist only on this temporary measurement revision.
    // The original MGB, bind coordinates and animation streams stay intact.
    fn at_pose(&self, at: &glb::Pose) -> Result<Self> {
        if self.native.is_some() {
            return Err(bad("pose certification needs a MGB"));
        }
        let src = self.src()?;
        let blockers = scope::blockers(self, true);
        if !blockers.is_empty() {
            return Err(Error::new("precision_unverified", "unsupported pose scope")
                .details(json!({"blockers":blockers})));
        }
        let mut posed = self.clone();
        for key in blockout::keys(src)? {
            let g = at.evaluate(src, &self.changes, key)?;
            if !g.removed.is_empty() {
                return Err(bad("reopen compacted geometry before pose verification"));
            }
            let inverse = src.world(key.node)?.inverse();
            let patch = posed.changes.entry(key).or_default();
            for (i, p) in g.points.iter().enumerate() {
                let local = inverse.transform_point3(*p);
                if !local.is_finite() {
                    return Err(bad("singular pose frame"));
                }
                patch.positions.insert(i, local);
            }
        }
        Ok(posed)
    }
    pub(super) fn assessment(&self) -> Result<std::borrow::Cow<'_, Self>> {
        let task = self.view.contract()?;
        if let Some(at) = &task.pose {
            if task.policy["fixed_model"] != artifact::hash(&self.src()?.encode(&self.changes)?.0) {
                return Err(Error::new(
                    "post_save_mismatch",
                    "model changed after pose freeze",
                ));
            }
            Ok(std::borrow::Cow::Owned(self.at_pose(at)?))
        } else {
            Ok(std::borrow::Cow::Borrowed(self))
        }
    }
    fn freeze_geometry(
        &self,
        scope: String,
        limit_px: Q,
        adapter: Adapter,
        posed: bool,
    ) -> Result<Contract> {
        let view = &self.view;
        let image = view.reference()?;
        view.camera()?.projection()?;
        if scope != "full_scene"
            || !(limit_px > ZERO && limit_px <= MID)
            || !view.lines.values().any(|l| l.required)
        {
            return Err(bad(
                "need full_scene, a required visible target and 0 < limit_px <= 0.5",
            ));
        }
        // Draft editing does not require opaque visibility. Freezing the
        // projection contract does, so identify affected material slots here.
        let keys = blockout::keys(self.src()?).map_err(|e| {
            if e.code == "visibility_unresolved" {
                Error::new("precision_unverified", e.message).details(scope::preflight(self))
            } else {
                e
            }
        })?;
        let mut features = BTreeMap::new();
        for (id, l) in &view.lines {
            redline::id(id)?;
            l.validate(image.size)?;
            if !l.required {
                continue;
            }
            let b = view
                .bindings
                .get(id)
                .ok_or_else(|| Error::new("binding_invalid", format!("missing binding {id}")))?;
            if !l.locked
                || b.part != l.part
                || !keys.contains(&b.key)
                || !matches!(l.role.as_str(), "outer" | "hole" | "seam" | "boundary")
                || l.closed != matches!(l.role.as_str(), "outer" | "hole")
            {
                return Err(bad(format!("invalid target {id}")));
            }
            blockout::connected(&self.src()?.geometry(b.key, &self.changes)?, b, l.closed)?;
            if self.src()?.doc["nodes"][b.key.node]["name"] != l.part {
                return Err(Error::new(
                    "binding_invalid",
                    format!(
                        "{id} part {} differs from bound node {}",
                        l.part, b.key.node
                    ),
                )
                .part(id));
            }
            if !l.closed {
                for edge in b.vertices.windows(2) {
                    let pair = (b.key, edge[0].min(edge[1]), edge[0].max(edge[1]));
                    if let Some(previous) = features.insert(pair, id) {
                        return Err(Error::new(
                            "binding_invalid",
                            format!("{id} repeats feature edge of {previous}"),
                        )
                        .part(id));
                    }
                }
            }
        }
        let doc = &self.src()?.doc;
        if let Some(p) = &self.native {
            p.require_embedded()?;
        }
        let mut nodes = doc["nodes"].clone();
        for node in nodes.as_array_mut().unwrap() {
            if let Some(obj) = node.as_object_mut() {
                obj.remove("mesh");
            }
        }
        let policy = json!({"pose":"base","nodes":nodes,"roots":doc["scenes"],"units":"world_mm","origin":"top_left","center":[MID,MID],"orientation":"upright","crop":"none","scale":[1,1],"distortion":"none","visibility":"full_intervals","clipping":"reject","depth":"preserve_depth","measures":"continuous_bidirectional","geometry":"closed_solid","image_edge_status":"approved_reference"});
        let mut policy = policy;
        if scope::blockers(self, posed).is_empty() {
            let appearance = self.src()?.appearance(&keys)?;
            if !appearance.is_null() {
                policy["appearance"] = appearance;
            }
        }
        policy["source"] = json!(if self.native.is_some() {
            "native_json"
        } else {
            self.src()?.encoding.extension()
        });
        let mut protection = vec![];
        for &key in &keys {
            let g = self.src()?.geometry(key, &self.changes)?;
            let active = if view.regions.is_empty() {
                self.region.as_ref().filter(|r| r.key == key)
            } else {
                view.regions.iter().find(|r| r.key == key)
            };
            let protected_mm = g
                .points
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| active.is_none_or(|r| !r.free.contains(i)))
                .collect();
            protection.push(Protection {
                key,
                protected_mm,
                transform: self.src()?.world(key.node)?,
                original_count: g.points.len(),
                thickness: active.map_or_else(Vec::new, |r| r.thickness.clone()),
            })
        }
        let mut v = view.clone();
        v.frozen = None;
        Ok(Contract {
            pose: None,
            protection,
            version: env!("CARGO_PKG_VERSION").to_string(),
            view: v,
            limit_px,
            adapter,
            scope,
            keys,
            policy,
        })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    #[serde(default)]
    rigid: Vec<Vec<usize>>,
    plane: Option<[Q; 4]>,
    max_vertices: Option<usize>,
    max_splits: Option<usize>,
    time_budget_ms: Option<u64>,
    soft_weight: Option<Q>,
    #[serde(default)]
    pub(super) parameters: Vec<native::Variable>,
    reference: String,
    mode: String,
    depth_mode: String,
    max_error_px: Q,
    target_rms_px: Option<Q>,
    #[serde(default)]
    optimize_rms: bool,
    max_iterations: usize,
    adaptive_refine: bool,
    preserve_thickness: bool,
    visible_silhouette: bool,
    bidirectional: bool,
    adapter: Adapter,
    max_step_px: Option<Q>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    RedlineReverse(Box<reverse::Reverse>),
    RedlineCompare(Box<reverse::Compare>),
    PathProject(Box<reverse::Project>),
    PathMaterial(Box<reverse::Material>),
    TextureReview(Box<reverse::TextureReview>),
    PathBind {
        id: String,
        sites: Vec<surface_path::Input>,
        transfer_mm: crate::fixed::Q,
    },
    PathQuery {
        id: String,
        pose: Option<glb::Pose>,
    },
    PathSave {
        path: PathBuf,
    },
    PathLoad {
        path: PathBuf,
    },
    Preflight,
    ImageEvidence {
        path: PathBuf,
    },
    RegisterSolid {
        budget: certificate::Budget,
    },
    SolveRegions {
        names: Vec<String>,
    },
    Form {
        part: String,
        line: String,
        shape: blockout::Form,
        encoding: Option<crate::storage::Encoding>,
    },
    BindSilhouette {
        id: String,
        key: Key,
        ring: usize,
    },
    NodeEdit {
        node: usize,
        action: revision::NodeEdit,
    },
    RestoreRegion {
        name: String,
    },
    VersionDiff {
        name: String,
    },
    Amend {
        index: usize,
        enabled: bool,
        replace: Option<Value>,
    },
    Branch {
        name: String,
    },
    Checkout {
        name: String,
    },
    NativeOpen {
        path: PathBuf,
    },
    NativeSave {
        path: PathBuf,
    },
    NativeEdit {
        changes: Vec<native::Change>,
    },
    NativeQuery {
        pointer: Option<String>,
    },
    MeshEdit {
        action: glb::Edit,
    },
    InspectDefects {
        key: Key,
    },
    Repair {
        defect: String,
        action: glb::Edit,
    },
    ImageCoordinates {
        mapping: coordinates::Mapping,
        points_px: Vec<crate::fixed::V2>,
        inverse: bool,
    },
    Pick {
        pixel: crate::fixed::V2,
        #[serde(default)]
        through: bool,
        pose: Option<glb::Pose>,
    },
    Constrain {
        id: String,
        rule: constraints::Rule,
    },
    ReleaseConstraint {
        id: String,
    },
    ReferenceOpen {
        image: PathBuf,
        id: String,
    },
    CameraCalibrate {
        reference: String,
        camera: Camera,
        pairs: Vec<(V3, V2)>,
    },
    CameraLock {
        reference: String,
        camera: Camera,
    },
    Project {
        world_mm: Vec<V3>,
    },
    Unproject {
        points_px: Vec<V2>,
        depth_mm: Option<Q>,
        plane: Option<[Q; 4]>,
    },
    RedlineDraw {
        reference: String,
        id: String,
        part: String,
        role: String,
        closed: bool,
        required: bool,
        points_px: Option<Vec<V2>>,
        svg: Option<PathBuf>,
        curve: Option<redline::Curve>,
        layer: Option<String>,
        #[serde(default)]
        anchors: Vec<usize>,
    },
    RedlineTrace {
        reference: String,
        id: String,
        part: String,
        role: String,
        closed: bool,
        required: bool,
        points_px: Vec<V2>,
        search_px: usize,
    },
    RedlineEdit {
        id: String,
        edit: redline::Edit,
    },
    RedlineLock {
        ids: Vec<String>,
    },
    RedlineUnlock {
        ids: Vec<String>,
    },
    RedlineQuery {
        path: Option<PathBuf>,
        svg: Option<PathBuf>,
        overlay: Option<PathBuf>,
    },
    RedlineLoad {
        path: PathBuf,
    },
    Blockout {
        encoding: Option<crate::storage::Encoding>,
        part: String,
        method: String,
        outer: String,
        #[serde(default)]
        holes: Vec<String>,
        thickness_mm: Q,
        #[serde(default)]
        center_mm: Q,
        bind: bool,
    },
    BindCurve {
        id: String,
        key: Key,
        vertices: Vec<usize>,
        #[serde(default)]
        back: Vec<usize>,
        thickness_mm: Option<Q>,
        #[serde(default)]
        center_mm: Q,
    },
    FreezeContract {
        pose: Option<glb::Pose>,
        reference: String,
        scope: String,
        path: PathBuf,
        limit_px: Option<Q>,
        adapter: Option<Adapter>,
    },
    Compare {
        reference: String,
        overlay: Option<PathBuf>,
        budget: Option<usize>,
    },
    SilhouetteExtract {
        reference: String,
        pose: Option<glb::Pose>,
    },
    ErrorRegions {
        reference: String,
    },
    ReviewOverlay {
        reference: String,
        adapter: Adapter,
        overlay: PathBuf,
        heatmap: PathBuf,
        sheet: PathBuf,
        supersample: Option<usize>,
        tile_px: Option<usize>,
        zoom: Option<PathBuf>,
    },
    AlignStep {
        spec: Spec,
    },
    AlignUntil {
        spec: Spec,
    },
    AdaptiveRefine {
        edge: [usize; 2],
        t: Q,
    },
    ModifyRegion {
        spec: selection::Select,
    },
    Preview {
        command: Value,
    },
    VerifyAlignment {
        reference: String,
        max_error_px: Q,
    },
    SaveVerified {
        contract: PathBuf,
        path: PathBuf,
        report: PathBuf,
    },
    VerifyArtifact {
        contract: PathBuf,
        path: PathBuf,
        report: Option<PathBuf>,
    },
    SessionSave {
        path: PathBuf,
    },
    SessionLoad {
        path: PathBuf,
    },
}
pub(super) enum Parsed {
    Universal(discovery::Universal),
    Task(Box<tasks::Task>),
    Legacy(Box<Command>),
    Studio(Box<Op>),
}
pub(super) fn parse_command(c: &Value) -> Result<Parsed> {
    let name = c["op"].as_str().ok_or_else(|| bad("missing operation"))?;
    if fillet::OPS.contains(&name) {
        fillet::validate_fields(name, c)?;
    }
    if let Some(parsed) = discovery::Universal::parse(name, c) {
        parsed.map(Parsed::Universal)
    } else if tasks::OPS.contains(&name) {
        serde_json::from_value(c.clone())
            .map(Parsed::Task)
            .map_err(bad)
    } else if OPS.contains(&name) {
        serde_json::from_value(c.clone())
            .map(Parsed::Studio)
            .map_err(bad)
    } else {
        serde_json::from_value(c.clone())
            .map(Parsed::Legacy)
            .map_err(bad)
    }
}
fn bytes(v: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(v).map_err(bad)
}
impl Session {
    pub(super) fn replay_identity(&self) -> Result<String> {
        Ok(artifact::hash(&bytes(&self.replay_document()?)?))
    }
    fn replay_document(&self) -> Result<Value> {
        let rev = &self.current;
        let model = rev
            .source
            .as_ref()
            .map(|s| {
                if rev.changes.is_empty() {
                    Ok(format!("{:016x}", s.fingerprint()))
                } else {
                    s.encode(&rev.changes)
                        .map(|(bytes, _)| artifact::hash(&bytes))
                }
            })
            .transpose()?;
        let mut replay = json!({"commands":self.log,"source":rev.source.as_ref().map(|s|format!("{:016x}",s.fingerprint())),"model":model,
            "project":rev.native.as_ref().map(|p|&p.doc),"region":rev.region,"selections":rev.selections,
            "view":rev.view,"task":rev.view.frozen.as_deref(),"marks":self.marks.keys().collect::<Vec<_>>(),"draft":true});
        if !rev.paths.is_empty() {
            replay["paths"] = json!(rev.paths);
        }
        if let Some(graph) = &rev.stack {
            replay["stack"] = graph.document();
        }
        if !rev.selectors.is_empty() {
            replay["selectors"] = json!(rev.selectors);
        }
        if !rev.graphs.is_empty() {
            replay["graphs"] = json!(rev.graphs);
        }
        Ok(replay)
    }
    fn change_view(&mut self) -> &mut View {
        let v = &mut self.revise().view;
        v.frozen = None;
        v
    }
    fn draw(&mut self, id: String, l: Line) -> Result<Value> {
        redline::id(&id)?;
        l.validate(self.current.view.reference()?.size)?;
        if self
            .change_view()
            .lines
            .insert(id.clone(), l.clone())
            .is_some()
        {
            return Err(bad("duplicate line ID"));
        }
        let uncertain = l
            .confidence
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v < (num(2) / num(10))).then_some(i))
            .collect::<Vec<_>>();
        Ok(json!({"id":id,"line":l,"review_segments":uncertain,"image_edge_status":"unverified"}))
    }
    pub(super) fn dispatch(&mut self, c: &Value, replay: bool) -> Result<Value> {
        self.execute(c, parse_command(c)?, replay)
    }
    pub(super) fn execute(&mut self, c: &Value, parsed: Parsed, replay: bool) -> Result<Value> {
        let name = c["op"].as_str().ok_or_else(|| bad("expected op"))?;
        let fillet_edit = fillet::edits(name);
        let record = !discovery::read_only(name)
            && !(fillet_edit && c["preview_only"] == true)
            && !matches!(
                name,
                "help"
                    | "redline_reverse"
                    | "redline_compare"
                    | "path_material"
                    | "texture_review"
                    | "path_query"
                    | "path_save"
                    | "preflight"
                    | "version_diff"
                    | "pick"
                    | "image_coordinates"
                    | "inspect_defects"
                    | "native_query"
                    | "native_save"
                    | "query"
                    | "diff"
                    | "save"
                    | "collision"
                    | "review"
                    | "session_save"
                    | "session_load"
                    | "preview"
                    | "compare"
                    | "verify_alignment"
                    | "save_verified"
                    | "verify_artifact"
                    | "redline_query"
                    | "review_overlay"
                    | "silhouette_extract"
                    | "error_regions"
                    | "project"
                    | "unproject"
                    | "camera_calibrate"
            );
        if replay
            && (!record
                || name == "fit"
                || tasks::OPS.contains(&name)
                || fillet_edit && c.get("visualization").is_some())
        {
            return Err(bad("side effects in replay"));
        }
        let mapping = (!self.current.paths.is_empty()
            && (fillet_edit
                || matches!(
                    name,
                    "mesh_edit"
                        | "heal_mesh"
                        | "solve_constraints"
                        | "repair"
                        | "adaptive_refine"
                        | "modify_region"
                        | "rebuild"
                        | "retopology"
                        | "align_step"
                        | "align_until"
                        | "native_edit"
                        | "node_edit"
                )))
        .then(|| self.current.clone());
        let result = match parsed {
            Parsed::Universal(op) => op.run(self),
            Parsed::Task(task) => return self.task(*task),
            Parsed::Studio(op) => self.single(*op, replay),
            Parsed::Legacy(op) => self.step(*op),
        };
        let mut result = match result {
            Ok(v) => v,
            Err(mut e) => {
                if name == "align_until"
                    && let Some(report) = e.details.as_mut()
                    && let Some(rounds) = report["iterations"].as_array()
                {
                    // The failed batch is rolled back. Return only successful
                    // steps, for replay on the original frozen starting state.
                    let mut step = c.clone();
                    step["op"] = json!("align_step");
                    let recovery = json!({"status":"draft","verified":false,
                    "reference":c["spec"]["reference"],
                    "resume":{"op":"resume_alignment","start":self.replay_identity()?,"step":step,"revisions":rounds.iter().map(|s|&s["revision"]).collect::<Vec<_>>()},
                    "commands":vec![step;rounds.len()],
                    "revisions":rounds.iter().map(|s|&s["revision"]).collect::<Vec<_>>()});
                    report["recovery"] = recovery;
                }
                return Err(e);
            }
        };
        // Candidate-only outcomes must not invalidate paged queries, create
        // undo entries or remap paths. Replays require actual committed edits.
        if fillet_edit && result["committed"] != true {
            if replay {
                return Err(
                    Error::new("fillet_ambiguous", "replayed fillet did not commit")
                        .details(result),
                );
            }
            return Ok(result);
        }
        if let Some(old) = mapping {
            let updated = self.remap_paths(&old)?;
            if !updated.is_empty() {
                result["path_transfers"] = Value::Array(updated);
            }
        }
        if record {
            if !self.current.view.constraints.is_empty() {
                self.current.check_constraints()?;
            }
            let mut logged = c.clone();
            if fillet_edit {
                // Images are delivery artifacts, never replay dependencies.
                logged.as_object_mut().unwrap().remove("visualization");
                if logged.get("key").is_none() {
                    logged["key"] = result["key"].clone();
                }
            }
            self.log.push(Arc::new(logged))
        }
        Ok(result)
    }
    fn single(&mut self, op: Op, replay: bool) -> Result<Value> {
        let rev = &self.current;
        let view = &rev.view;
        match op {
            Op::RedlineReverse(args) => reverse::run(rev, *args),
            Op::RedlineCompare(args) => reverse::compare(self, *args),
            Op::PathProject(args) => reverse::project(self, *args),
            Op::PathMaterial(args) => reverse::material(rev, *args),
            Op::TextureReview(args) => reverse::texture_review(rev, *args),
            Op::PathBind {
                id,
                sites,
                transfer_mm,
            } => self.path_bind(id, sites, transfer_mm),
            Op::PathQuery { id, pose } => rev.path_report(&id, pose.as_ref()),
            Op::PathSave { path } => {
                if rev.native.is_some()
                    || rev.paths.is_empty()
                    || path.extension().is_none_or(|e| e != "json")
                {
                    return Err(bad(
                        "path_save needs paths on a MGB and a .json destination",
                    ));
                }
                let doc = rev.path_document()?;
                self.stage(path.clone(), bytes(&doc)?)?;
                Ok(json!({"path":path,"model":doc["model"]}))
            }
            Op::PathLoad { path } => self.path_load(&path),
            Op::Preflight => Ok(scope::preflight(rev)),
            Op::ImageEvidence { path } => {
                let e = evidence::Edges::open(path, view)?;
                let result =
                    json!({"file":e.file,"fingerprint":e.fingerprint,"source":"declared_analytic"});
                self.change_view().evidence = Some(e);
                Ok(result)
            }
            Op::RegisterSolid { budget } => {
                if view.solids.iter().any(|s| s.budget.key == budget.key) {
                    return Err(bad("solid already registered"));
                }
                let base = budget.capture(rev)?;
                let result = base.check(rev)?;
                self.change_view().solids.push(base);
                Ok(result)
            }
            Op::SolveRegions { names } => {
                let regions = names
                    .iter()
                    .map(|s| {
                        rev.selections
                            .get(s)
                            .cloned()
                            .ok_or_else(|| bad(format!("unknown selection {s}")))
                    })
                    .collect::<Result<Vec<_>>>()?;
                if regions.iter().map(|r| r.key).collect::<BTreeSet<_>>().len() != regions.len() {
                    return Err(bad("select at most one named region per primitive"));
                }
                let result = json!({"regions":regions});
                self.change_view().regions = regions;
                Ok(result)
            }
            Op::Form {
                part,
                line,
                shape,
                encoding,
            } => blockout::form(self.revise(), part, line, shape, encoding),
            Op::BindSilhouette { id, key, ring } => {
                let l = view.line(&id)?;
                if !l.locked || !l.closed {
                    return Err(bad("bind_silhouette needs locked closed line"));
                }
                let g = rev.src()?.geometry(key, &rev.changes)?;
                let c = view.camera()?.projection()?;
                let w = rev.src()?.world(key.node)?;
                let points = g
                    .points
                    .iter()
                    .map(|&p| Ok(c.project(w.transform_point3(p))?.0))
                    .collect::<Result<Vec<_>>>()?;
                let mut ids = blockout::rims(&g, &points)?
                    .into_iter()
                    .nth(ring)
                    .ok_or_else(|| bad("unknown projected ring"))?;
                let start = ids
                    .iter()
                    .enumerate()
                    .min_by(|a, b| {
                        points[*a.1]
                            .distance(l.points_px[0])
                            .cmp(&points[*b.1].distance(l.points_px[0]))
                    })
                    .unwrap()
                    .0;
                ids.rotate_left(start);
                if redline::area(&ids.iter().map(|&i| points[i]).collect::<Vec<_>>())
                    * redline::area(&l.points_px)
                    < ZERO
                {
                    ids[1..].reverse();
                }
                let binding = Binding {
                    part: l.part.clone(),
                    key,
                    vertices: ids,
                    back: vec![],
                    center_mm: ZERO,
                    thickness_mm: None,
                };
                self.change_view().bindings.insert(id, binding.clone());
                Ok(json!(binding))
            }
            Op::NodeEdit { node, action } => self.node_edit(node, action),
            Op::RestoreRegion { name } => self.restore_region(&name),
            Op::VersionDiff { name } => self.revision_diff(&name),
            Op::Amend {
                index,
                enabled,
                replace,
            } => self.amend(index, enabled, replace),
            Op::Branch { name } => {
                redline::id(&name)?;
                if self.marks.contains_key(&name) {
                    return Err(bad("version name already exists"));
                }
                self.step(Command::Checkpoint { name })
            }
            Op::Checkout { name } => self.step(Command::Undo { name: Some(name) }),
            Op::NativeOpen { path } => self.native_open(path),
            Op::NativeEdit { changes } => self.native_edit(changes),
            Op::NativeSave { path } => self.native_save(path),
            Op::NativeQuery { pointer } => {
                if let Some(path) = pointer {
                    let extract = |doc: &Value| {
                        doc.pointer(&path)
                            .map(|value| json!({"pointer":path,"value":value}))
                            .ok_or_else(|| bad(format!("unknown native pointer {path}")))
                    };
                    if rev.changes.is_empty() {
                        return extract(
                            &rev.native
                                .as_ref()
                                .ok_or_else(|| bad("native_open required"))?
                                .doc,
                        );
                    }
                    extract(&rev.project()?.doc)
                } else {
                    Ok(rev.project()?.doc)
                }
            }
            Op::MeshEdit { action } => self.mesh_edit(action),
            Op::InspectDefects { key } => rev.inspect_defects(key),
            Op::Repair { defect, action } => self.repair(&defect, action),
            Op::ImageCoordinates {
                mapping,
                points_px,
                inverse,
            } => mapping.map(view.reference()?.size, points_px, inverse),
            Op::Pick {
                pixel,
                through,
                pose,
            } => coordinates::pick(rev, pixel, through, pose),
            Op::Constrain { id, rule } => {
                redline::id(&id)?;
                if self
                    .change_view()
                    .constraints
                    .insert(id.clone(), rule)
                    .is_some()
                {
                    return Err(bad("duplicate constraint"));
                }
                self.current.check_constraints()
            }
            Op::ReleaseConstraint { id } => {
                self.change_view()
                    .constraints
                    .remove(&id)
                    .ok_or_else(|| bad("unknown constraint"))?;
                Ok(json!({"released":id}))
            }
            Op::ReferenceOpen { image, id } => {
                let r = Reference::open(id, image)?;
                let result = json!({"reference":r,"pixel_center":[MID,MID],"origin":"top_left","crop":"none","orientation":"upright","distortion":"none","scale":[1,1],"scale_source":"unknown","lens_source":"unknown","color_space":"assumed_srgb","alpha":"straight"});
                let generated = view.generated;
                let constraints = view.constraints.clone();
                *self.change_view() = View {
                    image: Some(r),
                    generated,
                    constraints,
                    ..Default::default()
                };
                Ok(result)
            }
            Op::CameraCalibrate {
                reference,
                mut camera,
                pairs,
            } => {
                view.check(&reference)?;
                let mut p = camera.projection()?;
                let fit = contour::calibrate(&mut p, &pairs)?;
                camera.principal_px = p.principal;
                match &mut camera.lens {
                    Lens::Ortho { px_per_mm } => *px_per_mm = p.focal,
                    Lens::Perspective { focal_px, .. } => *focal_px = p.focal,
                }
                camera.calibrated = true;
                Ok(json!({"camera":camera,"fit":fit,"locked":false}))
            }
            Op::CameraLock { reference, camera } => {
                view.check(&reference)?;
                camera.projection()?;
                let r = json!({"locked":true,"camera":camera,"relative_scale":!camera.calibrated});
                let v = self.change_view();
                v.camera = Some(camera);
                v.bindings.clear();
                Ok(r)
            }
            Op::Project { world_mm } => {
                let c = view.camera()?.projection()?;
                let p = world_mm
                    .into_iter()
                    .map(|q| Ok(json!({"px":c.project(q)?.0,"depth_mm":c.back.dot(c.origin-q)})))
                    .collect::<Result<Vec<_>>>()?;
                Ok(json!(p))
            }
            Op::Unproject {
                points_px,
                depth_mm,
                plane,
            } => {
                let c = view.camera()?.projection()?;
                let p = points_px
                    .into_iter()
                    .map(|q| match (depth_mm, plane) {
                        (Some(d), None) => c.unproject(q, d),
                        (None, Some(n)) => c.plane(q, n.map(Into::into)),
                        _ => Err(bad("specify depth_mm or plane")),
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(json!(p))
            }
            Op::RedlineDraw {
                reference,
                id,
                part,
                role,
                closed,
                required,
                points_px,
                svg,
                curve,
                layer,
                anchors,
            } => {
                view.check(&reference)?;
                let (points_px, approximation_px) = match (points_px, curve.clone(), svg) {
                    (Some(p), None, None) => (p, ZERO),
                    (None, Some(curve), None) => (curve.flatten(closed)?, (num(1) / num(100))),
                    (None, None, Some(path)) => {
                        let text =
                            std::fs::read_to_string(&path).map_err(|e| Error::file(&path, e))?;
                        (redline::svg(&text, &id, closed)?, ZERO)
                    }
                    _ => return Err(bad("specify exactly one of points_px, svg or curve")),
                };
                self.draw(
                    id,
                    Line {
                        curve,
                        part,
                        role,
                        closed,
                        required,
                        points_px,
                        layer: layer.unwrap_or_else(|| "default".into()),
                        locked: false,
                        revision: 1,
                        anchors,
                        approximation_px,
                        confidence: vec![],
                        review_samples: vec![],
                    },
                )
            }
            Op::RedlineTrace {
                reference,
                id,
                part,
                role,
                closed,
                required,
                points_px,
                search_px,
            } => {
                view.check(&reference)?;
                let redline::Trace {
                    result: points_px,
                    confidence,
                    review_samples,
                } = redline::trace(view.reference()?, &points_px, closed, search_px)?;
                self.draw(
                    id,
                    Line {
                        curve: None,
                        part,
                        role,
                        closed,
                        required,
                        points_px,
                        layer: "trace".into(),
                        locked: false,
                        revision: 1,
                        anchors: vec![],
                        approximation_px: ZERO,
                        confidence,
                        review_samples,
                    },
                )
            }
            Op::RedlineEdit { id, edit } => {
                redline::edit(self.change_view(), id.clone(), edit)?;
                Ok(json!({"id":id,"line":self.current.view.line(&id)?}))
            }
            Op::RedlineLock { ref ids } | Op::RedlineUnlock { ref ids } => {
                let locked = matches!(op, Op::RedlineLock { .. });
                if ids.is_empty() {
                    return Err(bad("need line IDs"));
                }
                let v = self.change_view();
                for id in ids {
                    let l = v
                        .lines
                        .get_mut(id)
                        .ok_or_else(|| bad(format!("unknown line {id}")))?;
                    if l.locked == locked {
                        return Err(bad(format!("unchanged lock {id}")));
                    }
                    l.locked = locked;
                    l.revision += 1;
                    v.bindings.remove(id);
                }
                Ok(json!({"locked":locked,"ids":ids}))
            }
            Op::RedlineQuery { path, svg, overlay } => {
                let img = view.reference()?;
                let r = json!({"image":img,"lines":view.lines});
                let mut xml = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">");
                let mut buf = img.rgba.as_ref().clone();
                for (id, l) in &view.lines {
                    xml.push_str(&format!(
                        "<path id=\"{id}\" stroke=\"red\" fill=\"none\" d=\""
                    ));
                    for (i, p) in l.points_px.iter().enumerate() {
                        xml.push_str(&format!(
                            "{}{} {} ",
                            if i == 0 { "M" } else { "L" },
                            p.x,
                            p.y
                        ))
                    }
                    if l.closed {
                        xml.push('Z')
                    }
                    xml.push_str("\"/>");
                    paint(&mut buf, img.size, &l.points_px, l.closed, [255, 0, 0, 255]);
                }
                xml.push_str("</svg>");
                if let Some(p) = overlay {
                    clay::png(&p, img.size, &buf)?
                }
                if let Some(p) = path {
                    #[derive(Serialize)]
                    struct Stored<'a> {
                        image: &'a Reference,
                        #[serde(with = "redline::stored")]
                        lines: &'a BTreeMap<String, Line>,
                    }
                    self.stage(
                        p,
                        bytes(&Stored {
                            image: img,
                            lines: &view.lines,
                        })?,
                    )?
                }
                if let Some(p) = svg {
                    self.stage(p, xml.into_bytes())?
                }
                Ok(r)
            }
            Op::RedlineLoad { path } => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct File {
                    image: Reference,
                    #[serde(with = "redline::stored")]
                    lines: BTreeMap<String, Line>,
                }
                let data = match self.staged.get(&path) {
                    Some(data) => data.clone(),
                    None => crate::script::read(&path)?,
                };
                let f: File = serde_json::from_value(strict_json(&data)?).map_err(bad)?;
                if !view.lines.is_empty()
                    || view.reference()?.fingerprint != f.image.fingerprint
                    || view.reference()?.size != f.image.size
                {
                    return Err(bad("load into empty matching reference"));
                }
                for (id, l) in &f.lines {
                    redline::id(id)?;
                    l.validate(f.image.size)?
                }
                self.change_view().lines = f.lines;
                Ok(json!({"lines":self.current.view.lines}))
            }
            Op::Blockout {
                encoding,
                part,
                method,
                outer,
                holes,
                thickness_mm,
                center_mm,
                bind,
            } => {
                if method != "extrude" {
                    return Err(bad("expected extrude and thickness_mm"));
                }
                let r = self.revise();
                r.view.frozen = None;
                blockout::extrude(
                    r,
                    part,
                    outer,
                    holes,
                    [thickness_mm, center_mm],
                    bind,
                    encoding,
                )
            }
            Op::BindCurve {
                id,
                key,
                vertices,
                back,
                thickness_mm,
                center_mm,
            } => {
                let l = view.line(&id)?;
                if !l.locked || thickness_mm.is_some_and(|t| t <= ZERO) {
                    return Err(bad("need locked line and positive thickness"));
                }
                let b = Binding {
                    key,
                    vertices,
                    back,
                    part: l.part.clone(),
                    thickness_mm,
                    center_mm,
                };
                blockout::connected(&rev.src()?.geometry(key, &rev.changes)?, &b, l.closed)?;
                self.change_view().bindings.insert(id, b.clone());
                Ok(json!(b))
            }
            Op::FreezeContract {
                pose,
                reference,
                scope,
                path,
                limit_px,
                adapter,
            } => {
                view.check(&reference)?;
                let c = rev.make_contract(
                    scope,
                    limit_px.unwrap_or(MID),
                    adapter.unwrap_or(Adapter::Hardware),
                    pose,
                )?;
                let data = bytes(&c)?;
                let r = json!({"task":artifact::hash(&data),"path":path,"limit_px":c.limit_px});
                if replay {
                    if crate::script::read(&path)? != data {
                        return Err(bad("contract changed"));
                    }
                } else {
                    self.stage(path, data)?
                }
                self.revise().view.frozen = Some(Arc::new(c));
                Ok(r)
            }
            Op::Compare {
                reference,
                overlay,
                budget,
            } => {
                view.check(&reference)?;
                measure(
                    rev.assessment()?.as_ref(),
                    budget.unwrap_or(4096),
                    overlay.as_deref(),
                    None,
                )
            }
            Op::SilhouetteExtract { reference, pose } => {
                view.check(&reference)?;
                Ok(
                    json!({"pose":pose,"diagnostic":true,"verified":false,"visibility":silhouette::extract(rev,pose.as_ref())?}),
                )
            }
            Op::ErrorRegions { reference } => {
                view.check(&reference)?;
                measure(rev.assessment()?.as_ref(), 4096, None, None)
            }
            Op::ReviewOverlay {
                reference,
                adapter,
                overlay,
                heatmap,
                sheet,
                supersample,
                tile_px,
                zoom,
            } => {
                view.check(&reference)?;
                let scale = supersample.unwrap_or(1);
                let plan = clay::plan(view.reference()?.size, scale, tile_px)?;
                let assessed = rev.assessment()?;
                let rev = assessed.as_ref();
                let mut r = measure(rev, 4096, Some(&overlay), Some(&heatmap))?;
                r["render"] = clay::tiles(rev, adapter, Some(&sheet), plan, scale)?;
                if let Some(path) = zoom {
                    r["zoom"] = clay::zoom(&r, &overlay, &path)?;
                }
                Ok(r)
            }
            Op::AlignStep { spec } => self.align(spec, true),
            Op::AlignUntil { spec } => self.align(spec, false),
            Op::AdaptiveRefine { edge, t } => self.split(edge, t),
            Op::ModifyRegion { spec } => self.select_region(spec),
            Op::Preview { command } => {
                if !command["op"].as_str().is_some_and(discovery::previewable) {
                    return Err(bad("expected editable command for preview"));
                }
                let mut trial = self.trial();
                let result = trial.preview_effect(&command).map_err(|mut e| {
                    if e.part_id.is_none() {
                        e.part_id = command["id"]
                            .as_str()
                            .or(command["part"].as_str())
                            .map(str::to_owned)
                    }
                    e
                })?;
                let diff = trial
                    .current
                    .source
                    .as_ref()
                    .map(|s| s.encode(&trial.current.changes))
                    .transpose()?
                    .map(|v| v.1);
                Ok(json!({"preview":result,"diff":diff,"committed":false}))
            }
            Op::VerifyAlignment {
                reference,
                max_error_px,
            } => {
                view.check(&reference)?;
                if max_error_px != view.contract()?.limit_px {
                    return Err(bad("threshold differs from contract"));
                }
                artifact::candidate(rev)
            }
            Op::SaveVerified {
                contract,
                path,
                report,
            } => self.publish(contract, path, report),
            Op::VerifyArtifact {
                contract,
                path,
                report,
            } => artifact::child(&contract, &path, report.as_deref()),
            Op::SessionSave { path } => {
                let doc = self.replay_document()?;
                self.stage(path, bytes(&doc)?)?;
                Ok(json!({"commands":self.log.len(),"verified":false}))
            }
            Op::SessionLoad { path } => {
                if !self.staged.is_empty() {
                    return Err(bad("commit pending outputs before loading a session"));
                }
                let doc = strict_json(&crate::script::read(&path)?)?;
                let mut session = Self::default();
                for op in doc["commands"]
                    .as_array()
                    .ok_or_else(|| bad("missing replay log"))?
                {
                    session.dispatch(op, true)?;
                }
                if doc != session.replay_document()? {
                    return Err(bad("replay source or annotation mismatch"));
                }
                *self = session;
                Ok(json!({"commands":self.log.len(),"verified":false}))
            }
        }
    }
}
pub(super) fn render(
    rev: &Revision,
    adapter: Adapter,
    sheet: Option<PathBuf>,
    scale: usize,
) -> Result<Value> {
    let plan = clay::plan(rev.view.reference()?.size, scale, None)?;
    clay::tiles(rev, adapter, sheet.as_deref(), plan, scale)
}

pub(super) fn measure(
    rev: &Revision,
    budget: usize,
    overlay: Option<&Path>,
    heat: Option<&Path>,
) -> Result<Value> {
    let view = &rev.view;
    let task = view.contract()?;
    let constraints = rev.check_constraints()?;
    task.protect(rev)?;
    for solid in &task.view.solids {
        solid.check(rev)?;
    }
    let limit = task.limit_px;
    let img = view.reference()?;
    let src = rev.src()?;
    let c = view.camera()?.projection()?;
    let keys = blockout::keys(src)?;
    if task.keys != keys || json!(task.view.lines) != json!(view.lines) {
        return Err(Error::new(
            "binding_invalid",
            "changed scene scope or targets",
        ));
    }
    if budget > 65536 {
        return Err(bad("budget exceeds 65536"));
    }
    let mut lower = num(0);
    let mut upper = num(0);
    let mut stats = vec![];
    let mut reports = vec![];
    let mut violations = vec![];
    let mut missing = vec![];
    let mut extra = vec![];
    let mut solids = vec![];
    let mut buf = overlay.map(|_| img.rgba.as_ref().clone());
    let mut colors = heat.map(|_| vec![0; img.size[0] * img.size[1] * 4]);
    let mut outer: Vec<Vec<V2>> = vec![];
    let mut unresolved = vec![];
    let mut worst = String::new();
    for key in keys {
        let mut g = src.geometry(key, &rev.changes)?;
        let world = src.world(key.node)?;
        let mut p = vec![];
        let mut eps = num(0);
        for (i, q) in g.points.iter_mut().enumerate() {
            if g.removed.contains(&i) {
                p.push(V2::ZERO);
                continue;
            }
            let local = *q;
            *q = world.transform_point3(local);
            let pixel = c.project(*q)?.0;
            if pixel.min_element() < ZERO
                || pixel.x > num(img.size[0])
                || pixel.y > num(img.size[1])
            {
                violations.push(json!({"key":key,"clipped":i,"px":pixel}));
            }
            eps = eps.max(subpixel::projection_error(&c, world, local, pixel)?);
            p.push(pixel)
        }
        let volume = blockout::solid(&g)?;
        solids.push(json!({"key":key,"triangles":g.faces.len(),"volume_mm3":volume}));
        let mut rims = blockout::rims(&g, &p)?;
        for ids in &rims {
            let poly = ids.iter().map(|&i| p[i]).collect::<Vec<_>>();
            if redline::area(&poly) < ZERO {
                if outer.iter().any(|prev| blockout::overlap(prev, &poly)) {
                    unresolved.push(json!({"key":key,"reason":"overlapping projected sheets"}))
                }
                outer.push(poly)
            }
        }
        for (id, l) in view.lines.iter().filter(|(_, l)| l.required) {
            let b = view
                .bindings
                .get(id)
                .ok_or_else(|| Error::new("binding_invalid", id))?;
            if b.key != key {
                continue;
            }
            blockout::connected(&g, b, l.closed)?;
            let ids = if l.closed {
                let matching = rims
                    .iter()
                    .enumerate()
                    .filter(|(_, ids)| {
                        let ring = ids.iter().map(|&i| p[i]).collect::<Vec<_>>();
                        (redline::area(&ring) < ZERO) == (l.role == "outer")
                            && ids
                                .iter()
                                .any(|i| b.vertices.contains(i) || b.back.contains(i))
                    })
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                if matching.len() != 1 {
                    missing.push(id);
                    if let Some(buf) = &mut buf {
                        paint(buf, img.size, &l.points_px, true, [190, 50, 240, 255]);
                    }
                    continue;
                }
                rims.remove(matching[0])
            } else {
                // A connected chain on the nearest supporting plane is visible
                // over its entire length if no other projected sheet overlaps.
                let front = g
                    .points
                    .iter()
                    .map(|q| c.back.dot(c.origin - *q))
                    .fold(Q::MAX, Q::min);
                if b.vertices
                    .iter()
                    .any(|&i| c.back.dot(c.origin - g.points[i]) != front)
                {
                    unresolved.push(json!({"id":id,"reason":"feature not on front support plane"}));
                }
                b.vertices.clone()
            };
            let actual: Vec<_> = ids.iter().map(|&i| p[i]).collect();
            let target = &l.points_px;
            let forward = directed(target, &actual, l.closed, limit, budget)?;
            let reverse = directed(&actual, target, l.closed, limit, budget)?;
            let error = (l.approximation_px + eps).next_up();
            let mut lo = (forward.lower_px.max(reverse.lower_px) - error)
                .next_down()
                .max(ZERO);
            let mut hi = (forward.upper_px.max(reverse.upper_px) + error).next_up();
            if !l.closed {
                // The endpoint pairing is compulsory. A continuous monotone
                // traversal also handles equivalent subdivisions of the chain.
                for i in [0, 1] {
                    let [a, z] = anchor(
                        actual[i * (actual.len() - 1)],
                        target[i * (target.len() - 1)],
                    );
                    lo = lo.max((a - error).next_down());
                    hi = hi.max((z + error).next_up());
                }
                let order = certificate::ordered(target, &actual)?;
                if (order + error).next_up() > limit {
                    unresolved.push(json!({"id":id,"ordered_upper_px":order,"reason":"ordered feature correspondence not certified"}))
                }
            }
            let mut anchors = vec![];
            for &i in &l.anchors {
                if b.vertices.len() != target.len() {
                    return Err(Error::new(
                        "binding_invalid",
                        format!("{id}: anchor remap required"),
                    ));
                }
                let v = b.vertices[i];
                let [a, z] = anchor(p[v], target[i]);
                lo = lo.max((a - eps).next_down());
                hi = hi.max((z + eps).next_up());
                if !ids.contains(&v) {
                    violations.push(json!({"hidden_anchor":v,"id":id}))
                }
                anchors.push(json!({"vertex":v,"target":target[i],"actual":p[v],"bounds_px":[a,z]}))
            }
            for (a, b) in [(target, &actual), (&actual, target)] {
                for &q in a {
                    stats.push(
                        segments(b, l.closed)
                            .map(|(x, y)| subpixel::nearest(q, x, y).0.distance(q))
                            .fold(Q::MAX, Q::min),
                    );
                }
            }
            if hi >= upper {
                worst = id.clone()
            }
            lower = lower.max(lo);
            upper = upper.max(hi);
            let outside = if l.closed {
                !redline::inside(reverse.worst_px, target)
            } else {
                (target[reverse.target_segment + 1] - target[reverse.target_segment])
                    .perp_dot(-reverse.correction_px)
                    > ZERO
            };
            let sign = if outside { ONE } else { -ONE };
            reports.push(json!({"id":id,"role":l.role,"part":l.part,"key":key,"revision":l.revision,"interval":[0,1],"model_vertices":ids,"actual_px":actual,"redline_to_model":forward,"model_to_redline":reverse,"anchors":anchors,"lower_px":lo,"upper_px":hi,"signed_model_px":sign*reverse.lower_px,"budget_px":{"chord":l.approximation_px,"projection":eps,"distance":"outward interval, convex endpoint maxima"},"confidence":l.confidence}));
            if let Some(buf) = &mut buf {
                paint(buf, img.size, target, l.closed, [255, 36, 32, 255]);
                paint(buf, img.size, &actual, l.closed, [20, 120, 255, 255]);
            }
            let Some(colors) = &mut colors else { continue };
            for (a, b) in segments(&actual, l.closed) {
                let d = directed(
                    &[a, b],
                    &target
                        .iter()
                        .copied()
                        .chain(l.closed.then_some(target[0]))
                        .collect::<Vec<_>>(),
                    false,
                    limit,
                    64,
                )?;
                paint(
                    colors,
                    img.size,
                    &[a, b],
                    false,
                    if d.upper_px + error <= limit {
                        [0, 220, 120, 255]
                    } else {
                        [255, 135, 0, 255]
                    },
                );
            }
        }
        for ids in rims {
            extra.push(json!({"key":key,"vertices":ids}))
        }
    }
    let total = view.lines.values().filter(|l| l.required).count();
    let intervals = silhouette::extract(rev, None)?;
    for cut in &intervals.hidden {
        if cut["key"] != cut["occluder"]["key"] || !cut["feature"].is_null() {
            violations.push(json!({"occluded_required_interval":cut}))
        }
    }
    if !intervals.ambiguous.is_empty() {
        unresolved.push(json!({"ambiguous_visibility":intervals.ambiguous}))
    }
    let status =
        if lower > limit || !missing.is_empty() || !extra.is_empty() || !violations.is_empty() {
            "fail"
        } else if upper > limit || !unresolved.is_empty() {
            "inconclusive"
        } else {
            "pass"
        };
    if let (Some(path), Some(buf)) = (overlay, buf) {
        clay::png(path, img.size, &buf)?
    }
    if let (Some(path), Some(colors)) = (heat, colors) {
        clay::png(path, img.size, &colors)?
    }
    stats.sort_by(Q::cmp);
    let n = stats.len();
    let rms = (n > 0).then(|| (stats.iter().map(|&x| x * x).sum::<Q>() / num(n)).sqrt());
    let mean = (n > 0).then(|| stats.iter().copied().sum::<Q>() / num(n));
    let p95 = (n > 0).then(|| stats[(n * 95).div_ceil(100) - 1]);
    let mut report = json!({"scope":"model_to_redline","redline_to_image":"unverified","quality_status":"not_checked","reload_status":"not_checked","status":status,"visibility":intervals,"alignment_status":"draft","image_edge_status":"approved_reference","model_to_image":"unverified","verified":false,"limit_px":limit,"max_lower_px":lower,"max_upper_px":upper,"worst_id":worst,"rms_px":rms,"mean_px":mean,"p95_px":p95,"statistics":"bidirectional vertices only, diagnostic","coverage":num(reports.len())/num(total),"curves":reports,"missing":missing,"extra":extra,"violations":violations,"unresolved":unresolved,"solids":solids,"units":"original_px"});
    if let Some(at) = &task.pose {
        report["pose"] = json!(at);
        report["scope"] = json!("model_to_redline_at_declared_pose");
    }
    report["constraints"] = constraints;
    if let Some(e) = &view.evidence {
        e.compare(view, &mut report)?;
    }
    Ok(report)
}
pub(super) fn preserves_passes(before: &Value, after: &Value) -> bool {
    let limit = before["limit_px"].fixed_value().unwrap();
    before["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["upper_px"].fixed_value().unwrap() <= limit)
        .all(|old| {
            after["curves"].as_array().unwrap().iter().any(|new| {
                new["id"] == old["id"]
                    && new["key"] == old["key"]
                    && new["upper_px"].fixed_value().unwrap() <= limit
            })
        })
}
// The optional step limit is unbounded when absent. Never turn that
// sentinel into an undefined coefficient before normalizing a correction.
fn step_limit(cap: Q) -> Result<crate::fixed::Q> {
    if cap == Q::MAX {
        return Ok(crate::fixed::Q::MAX);
    }
    let value = cap;
    if !value.is_finite() || value <= crate::fixed::ZERO {
        return Err(bad("unrepresentable step cap"));
    }
    Ok(value)
}
fn update(c: &Projection, w: V3, to: V2, cap: Q) -> Result<V3> {
    let image = c.project(w)?.0;
    let offset = to - image;
    let d = c.back.dot(c.origin - w);
    let cap = step_limit(cap)?;
    let delta = if offset.length() > cap {
        offset.normalize() * cap
    } else {
        offset
    };
    c.unproject(image + delta, d)
}
impl Session {
    fn stored_step(&self, prior: &Revision, requested: &BTreeMap<usize, V3>) -> Result<(Value, Q)> {
        let r = prior.region.as_ref().unwrap();
        let src = prior.src()?;
        let before = src.geometry(r.key, &prior.changes)?;
        let after = src.geometry(r.key, &self.current.changes)?;
        let world = src.world(r.key.node)?;
        let c = prior.view.camera()?.projection()?;
        let mut maximum = num(0);
        let mut diff = BTreeMap::new();
        for &i in requested.keys() {
            let a = world.transform_point3(before.points[i]);
            let b = world.transform_point3(after.points[i]);
            if a == b {
                continue;
            }
            let from = c.project(a)?.0;
            let to = c.project(b)?.0;
            let error = subpixel::projection_error(&c, world, before.points[i], from)?
                + subpixel::projection_error(&c, world, after.points[i], to)?;
            maximum = maximum.max((anchor(from, to)[1] + error.next_up()).next_up());
            diff.insert(i,json!({"from_mm":a,"to_mm":b,"from_px":from,"to_px":to,"depth_delta_mm":c.back.dot(a-b)}));
        }
        Ok((json!(diff), maximum))
    }
    fn corrections(&self, cap: Q, refined: bool, spec: &Spec) -> Result<BTreeMap<usize, V3>> {
        let rev = &self.current;
        let v = &rev.view;
        let r = rev
            .region
            .as_ref()
            .ok_or_else(|| bad("select editable region"))?;
        let s = rev.src()?;
        let g = s.geometry(r.key, &rev.changes)?;
        let world = s.world(r.key.node)?;
        let c = v.camera()?.projection()?;
        let mut out = BTreeMap::new();
        for (id, b) in &v.bindings {
            let line = v.line(id)?;
            if !line.required || r.key != b.key {
                continue;
            }
            let target = &line.points_px;
            let mut corners = Vec::new();
            if b.vertices.len() < target.len() {
                for (j, &p) in target.iter().enumerate() {
                    if j == 0
                        || !line.closed && j + 1 == target.len()
                        || subpixel::nearest(p, target[j - 1], target[(j + 1) % target.len()])
                            .0
                            .distance(p)
                            > (num(1) / num(10000000000u128))
                    {
                        corners.push(p);
                    }
                }
                if !refined && corners.len() > b.vertices.len() && self.split_witness(id)?.is_some()
                {
                    return Err(Error::new(
                        "insufficient_topology",
                        format!("{id}: interior witness exceeds curve budget"),
                    ));
                }
            }
            for (j, &i) in b.vertices.iter().enumerate() {
                let w = world.transform_point3(g.points[i]);
                let px = c.project(w)?.0;
                let to = if b.vertices.len() == target.len() {
                    target[j]
                } else if b.vertices.len() == corners.len() {
                    corners[j]
                } else {
                    segments(target, line.closed)
                        .map(|(a, b)| subpixel::nearest(px, a, b).0)
                        .min_by(|a, b| a.distance(px).cmp(&b.distance(px)))
                        .unwrap()
                };
                let mut moved = update(&c, w, to, cap)?;
                if let Some(plane) = spec.plane {
                    moved = c.plane(c.project(moved)?.0, plane.map(Into::into))?;
                }
                if let Some(weight) = spec.soft_weight {
                    moved = w.lerp(moved, ONE / (ONE + weight))
                }
                if r.free.contains(&i) {
                    out.insert(i, moved);
                }
                if !b.back.is_empty() {
                    let k = b.back[j];
                    let back = world.transform_point3(g.points[k]);
                    if r.free.contains(&k) {
                        let q = if b.thickness_mm.is_some() {
                            moved - c.back * c.back.dot(w - back)
                        } else {
                            update(&c, back, to, cap)?
                        };
                        out.insert(k, q);
                    }
                }
            }
        }
        let mut grouped = BTreeSet::new();
        for group in &spec.rigid {
            if group.len() < 2
                || group
                    .iter()
                    .any(|i| !r.free.contains(i) || !grouped.insert(*i))
            {
                return Err(Error::new(
                    "constraint_conflict",
                    "overlapping rigid groups or locked station",
                ));
            }
            let original = |i: usize| world.transform_point3(g.points[i]);
            let plane = |q: V3| V2::new(q.dot(c.right), q.dot(c.down));
            let pairs = group
                .iter()
                .filter_map(|&i| out.get(&i).map(|&p| (original(i), p)))
                .collect::<Vec<_>>();
            if pairs.is_empty() {
                return Err(bad("rigid group has no observations"));
            }
            let a = pairs.iter().map(|p| p.0).sum::<V3>() / num(pairs.len());
            let b = pairs.iter().map(|p| p.1).sum::<V3>() / num(pairs.len());
            let mut rot = V2::ZERO;
            for (x, y) in pairs {
                let u = plane(x - a);
                let v = plane(y - b);
                rot += V2::new(u.dot(v), u.perp_dot(v))
            }
            let angle = rot.y.atan2(rot.x);
            for &i in group {
                let d = original(i) - a;
                let q = V2::from_angle(angle).rotate(plane(d));
                out.insert(
                    i,
                    a + (b - a).reject_from_normalized(c.back)
                        + c.right * q.x
                        + c.down * q.y
                        + c.back * c.back.dot(d),
                );
            }
        }
        if out.is_empty() {
            return Err(Error::new(
                "constraint_conflict",
                "no editable bound vertices",
            ));
        }
        Ok(out)
    }
    fn align(&mut self, spec: Spec, step: bool) -> Result<Value> {
        let v = &self.current.view;
        v.check(&spec.reference)?;
        let task = v.contract()?;
        if task.pose.is_some() {
            return Err(bad(
                "pose contracts are read-only; fit the base and freeze the requested time again",
            ));
        }
        let cap = spec.max_step_px.unwrap_or(Q::MAX);
        if spec.mode != "single_view"
            || !matches!(
                (spec.depth_mode.as_str(), spec.plane),
                ("preserve_depth", None) | ("fixed_plane", Some(_))
            )
            || spec.soft_weight.is_some_and(|w| w < ZERO)
            || spec.plane.is_some() && (!spec.rigid.is_empty() || spec.soft_weight.is_some())
            || (!v.regions.is_empty() || !spec.parameters.is_empty()) && !spec.rigid.is_empty()
            || !spec.parameters.is_empty()
                && (spec.plane.is_some() || spec.soft_weight.is_some() || spec.max_splits.is_some())
            || spec.max_error_px != task.limit_px
            || !spec.bidirectional
            || !spec.visible_silhouette
            || !spec.preserve_thickness
            || spec.adapter != task.adapter
            || spec.max_iterations > 1000
            || cap <= ZERO
            || spec.optimize_rms && spec.target_rms_px.is_none()
            || spec.target_rms_px.is_some_and(|x| x < ZERO)
        {
            return Err(bad(
                "invalid single_view constraints, budget, adapter or threshold",
            ));
        }
        let timer = std::time::Instant::now();
        spec.check_budget(&self.current, timer, 0, &[])?;
        if !spec.parameters.is_empty() {
            return self.align_parameters(
                &spec,
                if step { 1 } else { spec.max_iterations },
                step,
                step_limit(cap)?,
                spec.adapter,
            );
        }
        if !v.regions.is_empty() {
            return self.align_regions(&spec, step, cap);
        }
        let mut score = measure(&self.current, 4096, None, None)?;
        let initial = score.clone();
        let mut iterations = vec![];
        let mut best = self.clone();
        let rounds = if step { 1 } else { spec.max_iterations };
        let mut stalled = vec![];
        for round in 0..rounds {
            if spec.done(&score) {
                break;
            }
            let mut success = false;
            let mut reasons = vec![];
            let mut trial = best.clone();
            let mut refined = vec![];
            let mut local_cap = cap;
            for attempt in 0..10 {
                spec.check_budget(&trial.current, timer, refined.len(), &iterations)?;
                let proposed =
                    match trial.corrections(local_cap, !refined.is_empty(), &spec) {
                        Ok(map) => map,
                        Err(e)
                            if e.code == "insufficient_topology"
                                && spec.adaptive_refine
                                && score["status"] != "pass" =>
                        {
                            refined.push(trial.refine_worst()?);
                            continue;
                        }
                        Err(e)
                            if score["status"] == "pass"
                                && matches!(
                                    e.code,
                                    "constraint_conflict"
                                        | "insufficient_topology"
                                        | "alignment_stalled"
                                ) =>
                        {
                            reasons.push(json!(e));
                            break;
                        }
                        Err(e) => return Err(e.details(
                            json!({"best_draft":score,"iterations":iterations,"verified":false}),
                        )),
                    };
                let mut candidate = trial.clone();
                let before = score["max_upper_px"].fixed_value().unwrap();
                let result = candidate
                    .step(Command::SetPositions {
                        world_mm: proposed.clone(),
                    })
                    .and_then(|_| measure(&candidate.current, 4096, None, None));
                match result {
                    Ok(mut next)
                        if spec.improves(&score, &next)
                            && preserves_passes(&score, &next)
                            && next["missing"].as_array().unwrap().is_empty()
                            && next["extra"].as_array().unwrap().is_empty()
                            && next["violations"].as_array().unwrap().is_empty() =>
                    {
                        let (stored, actual_step) =
                            candidate.stored_step(&trial.current, &proposed)?;
                        if actual_step > cap {
                            reasons.push(json!({"reason":"stored_step_exceeds_budget","measured_upper_px":actual_step,"limit_px":cap}));
                            local_cap *= (num(999) / num(1000)) * cap / actual_step;
                            continue;
                        }
                        if stored.as_object().unwrap().is_empty() && refined.is_empty() {
                            if score["status"] == "pass" {
                                reasons.push(json!("no representable change"));
                                break;
                            }
                            return Err(Error::new(
                                "alignment_stalled",
                                "no representable vertex change",
                            )
                            .details(json!({"best_draft":score,"iterations":iterations,"verified":false})));
                        }
                        next["render"] = render(&candidate.current, spec.adapter, None, 1)?;
                        let rev = artifact::hash(
                            &candidate
                                .current
                                .src()?
                                .encode(&candidate.current.changes)?
                                .0,
                        );
                        iterations.push(json!({"round":round+1,"attempt":attempt+1,"before_px":before,"after_px":next["max_upper_px"],"world_mm":proposed,"stored":stored,"step_upper_px":actual_step,"revision":rev,"topology":refined,"rejected":reasons,"render":next["render"],"constraints":next["constraints"]}));
                        score = next;
                        best = candidate;
                        success = true;
                        break;
                    }
                    Ok(other) => reasons
                        .push(json!({"status":other["status"],"upper":other["max_upper_px"]})),
                    Err(e) => reasons.push(json!(e)),
                }
                local_cap = local_cap.min(before) * MID;
            }
            if !success {
                if score["status"] == "pass" {
                    stalled = reasons;
                    break;
                }
                return Err(
                    Error::new("alignment_stalled", "no valid improving step").details(
                        json!({"best_draft":score,"iterations":iterations,"rejected":reasons}),
                    ),
                );
            }
        }
        let passed = score["status"] == "pass";
        let result = spec.summary(initial, &score, &iterations, rounds, stalled);
        if !passed && !step && rounds > 0 {
            return Err(Error::new(
                "alignment_budget_exhausted",
                "restore draft with recorded world_mm steps",
            )
            .details(result));
        }
        if !iterations.is_empty() {
            self.revise();
            self.current = best.current
        }
        Ok(result)
    }
}

impl Session {
    // Evaluate every coupled region against the same baseline and check the
    // entire assembly after the simultaneous update, never after just one part.
    fn align_regions(&mut self, spec: &Spec, step: bool, cap: Q) -> Result<Value> {
        let mut best = self.clone();
        let original_region = self.current.region.clone();
        let regions = self.current.view.regions.clone();
        let timer = std::time::Instant::now();
        let mut score = measure(&best.current, 4096, None, None)?;
        let initial = score.clone();
        let mut iterations = vec![];
        let rounds = if step { 1 } else { spec.max_iterations };
        let mut stalled = vec![];
        for round in 0..rounds {
            if spec.done(&score) {
                break;
            }
            let mut rejected = vec![];
            let mut accepted = false;
            let before = score["max_upper_px"].fixed_value().unwrap();
            let mut radius = cap.min(before);
            for attempt in 1..=14 {
                spec.check_budget(&best.current, timer, 0, &iterations)?;
                let mut trial = best.clone();
                let mut updates = vec![];
                let mut maximum = num(0);
                let try_step = || -> Result<Value> {
                    for region in &regions {
                        Arc::make_mut(&mut trial.current).region = Some(region.clone());
                        let prior = trial.current.clone();
                        let changes = trial.corrections(radius, false, spec)?;
                        trial.step(Command::SetPositions {
                            world_mm: changes.clone(),
                        })?;
                        let (actual, amount) = trial.stored_step(&prior, &changes)?;
                        maximum = maximum.max(amount);
                        if amount > ZERO {
                            updates
                                .push(json!({"key":region.key,"world_mm":changes,"stored":actual}))
                        }
                    }
                    if updates.is_empty() || maximum > cap {
                        return Err(Error::new(
                            "constraint_conflict",
                            "no admissible stored step",
                        ));
                    }
                    Arc::make_mut(&mut trial.current).region = original_region.clone();
                    measure(&trial.current, 4096, None, None)
                };
                let mut evaluate = try_step;
                match evaluate() {
                    Ok(next)
                        if spec.improves(&score, &next)
                            && next["violations"].as_array().unwrap().is_empty()
                            && next["extra"].as_array().unwrap().is_empty()
                            && preserves_passes(&score, &next)
                            && next["missing"].as_array().unwrap().is_empty() =>
                    {
                        let frame = render(&trial.current, spec.adapter, None, 1)?;
                        let revision =
                            artifact::hash(&trial.current.src()?.encode(&trial.current.changes)?.0);
                        iterations.push(json!({"round":round+1,"attempt":attempt,"before_px":before,"after_px":next["max_upper_px"],"updates":updates,"step_upper_px":maximum,"render":frame,"rejected":rejected,"revision":revision,"constraints":next["constraints"]}));
                        best = trial;
                        score = next;
                        accepted = true;
                        break;
                    }
                    Ok(next) => {
                        rejected.push(json!({"status":next["status"],"upper":next["max_upper_px"]}))
                    }
                    Err(e) if e.code == "constraint_conflict" || e.code == "invalid_studio" => {
                        rejected.push(json!(e))
                    }
                    Err(e) => return Err(e),
                }
                radius *= MID
            }
            if !accepted {
                if score["status"] == "pass" {
                    stalled = rejected;
                    break;
                }
                return Err(
                    Error::new("alignment_stalled", "no joint step satisfies all regions").details(
                        json!({"iterations":iterations,"rejected":rejected,"best_draft":score}),
                    ),
                );
            }
        }
        let result = spec.summary(initial, &score, &iterations, rounds, stalled);
        if !step && rounds > 0 && score["status"] != "pass" {
            return Err(
                Error::new("alignment_budget_exhausted", "coupled solve exhausted").details(result),
            );
        }
        if !iterations.is_empty() {
            self.revise();
            self.current = best.current
        }
        Ok(result)
    }
}

impl Spec {
    pub(super) fn done(&self, score: &Value) -> bool {
        score["status"] == "pass" && (!self.optimize_rms || self.met(score))
    }
    fn met(&self, score: &Value) -> bool {
        self.target_rms_px
            .is_some_and(|limit| score["rms_px"].fixed_value().is_some_and(|v| v <= limit))
    }
    pub(super) fn improves(&self, score: &Value, next: &Value) -> bool {
        if score["status"] == "pass" {
            return next["status"] == "pass"
                && next["rms_px"]
                    .fixed_value()
                    .zip(score["rms_px"].fixed_value())
                    .is_some_and(|(a, b)| a < b)
                && next["max_upper_px"].fixed_value() <= score["max_upper_px"].fixed_value();
        }
        next["status"] == "pass"
            || next["max_upper_px"].fixed_value() < score["max_upper_px"].fixed_value()
    }
    pub(super) fn summary(
        &self,
        initial: Value,
        score: &Value,
        iterations: &[Value],
        rounds: usize,
        rejected: Vec<Value>,
    ) -> Value {
        let status = match self.target_rms_px {
            None => "not_requested",
            Some(_) if self.met(score) => "met",
            Some(_) if score["rms_px"].is_null() => "inconclusive",
            Some(_) => "unmet",
        };
        let stop = if self.done(score) {
            if self.optimize_rms {
                "target_met"
            } else {
                "geometry_pass"
            }
        } else if iterations.len() == rounds {
            "budget"
        } else {
            "stalled"
        };
        json!({"before":initial,"after":score,"iterations":iterations,"verified":false,"stop":stop,
            "target_rms_px":self.target_rms_px,"rms_status":status,"optimize_rms":self.optimize_rms,"rejected":rejected})
    }
    pub(super) fn check_budget(
        &self,
        rev: &Revision,
        timer: std::time::Instant,
        splits: usize,
        iterations: &[Value],
    ) -> Result<()> {
        let elapsed = timer.elapsed().as_millis();
        let count = if self.max_vertices.is_some() {
            let src = rev.src()?;
            let mut n = 0;
            for &key in &rev.view.contract()?.keys {
                let g = src.geometry(key, &rev.changes)?;
                n += g.points.len() - g.removed.len()
            }
            Some(n)
        } else {
            None
        };
        let used = iterations
            .iter()
            .filter_map(|v| v["topology"].as_array())
            .map(Vec::len)
            .sum::<usize>()
            + splits;
        if self.time_budget_ms.is_some_and(|ms| elapsed >= ms as u128)
            || self.max_splits.is_some_and(|m| used > m)
            || self.max_vertices.zip(count).is_some_and(|(m, n)| n > m)
        {
            return Err(Error::new("alignment_budget_exhausted","elapsed time, vertex or adaptive split limit reached").details(json!({"iterations":iterations,"verified":false,"elapsed_ms":elapsed,"splits":used,"vertices":count,"status":"draft"})));
        }
        Ok(())
    }
}
