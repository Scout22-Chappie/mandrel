//! Opt-in, instance-local repairs. Proposals and edits use the same measured trial.
use super::*;

pub(super) const OPS: &[&str] = &["diagnose_mesh", "propose_repair", "heal_mesh"];
const UV_PAIR_LIMIT: usize = 1_000_000;
const NORMAL: &str = "/attributes/NORMAL";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    DiagnoseMesh {
        key: Key,
        #[serde(default)]
        thresholds: Thresholds,
        limit: Option<usize>,
    },
    ProposeRepair(Repair),
    HealMesh(Repair),
}
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Thresholds {
    #[serde(skip_serializing_if = "Option::is_none")]
    max_edge_mm: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_wall_mm: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_aspect: Option<Q>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Repair {
    key: Key,
    revision: Option<String>,
    #[serde(default)]
    thresholds: Thresholds,
    strategy: Strategy,
    budget: Budget,
    #[serde(default)]
    allow: Permissions,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Budget {
    #[serde(default)]
    max_added_vertices: usize,
    #[serde(default)]
    max_removed_vertices: usize,
    #[serde(default)]
    max_added_faces: usize,
    #[serde(default)]
    max_removed_faces: usize,
    #[serde(default)]
    max_displacement_mm: Q,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_area_change_mm2: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_volume_change_mm3: Option<Q>,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Permissions {
    #[serde(default)]
    openings: bool,
    #[serde(default)]
    uv: bool,
    #[serde(default)]
    normals: bool,
    #[serde(default)]
    weights: bool,
    #[serde(default)]
    material: bool,
    #[serde(default)]
    deforming_topology: bool,
    #[serde(default)]
    drop_attributes: bool,
}
#[derive(Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum Cleanup {
    IsolatedVertices,
    DuplicateFaces,
    Degenerate,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Contact {
    SelfHit,
    Penetration,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Strategy {
    Cleanup {
        remove: Vec<Cleanup>,
    },
    Weld {
        keep: usize,
        remove: usize,
    },
    Orient {},
    FlipInward {},
    Fill {
        ring: Vec<usize>,
    },
    FillSingle {
        max_perimeter_mm: Q,
    },
    Relax {},
    SeparateFan {
        vertex: usize,
        faces: Vec<usize>,
    },
    SeparateEdge {
        edge: [usize; 2],
        faces: Vec<usize>,
    },
    Separate {
        defect: Contact,
        direction: V3,
        clearance_mm: Q,
    },
    SplitLong {
        edge: [usize; 2],
    },
    FlipDiagonal {
        edge: [usize; 2],
    },
    RebuildNormals {
        vertices: Vec<usize>,
        #[serde(default)]
        smooth_coincident: bool,
    },
    NormalizeWeights {},
    ExtendUv {
        set: usize,
    },
    RepairUv {
        set: usize,
        values: Vec<(usize, V2)>,
    },
    Material {
        material: usize,
    },
}

// A damaged accessor cannot be admitted to the editable geometry. Preserve the
// validation error, adding the first offending source triangle when available.
fn index_error(src: &glb::Source, key: Key, err: Error) -> Error {
    let locate = || -> Option<Value> {
        let (_, p) = src.binding(key).ok()?;
        let n = src
            .stream(p["attributes"]["POSITION"].as_u64()? as usize)
            .ok()?
            .count;
        let ids = src.stream(p["indices"].as_u64()? as usize).ok()?;
        if !matches!(ids.size, 1 | 2 | 4)
            || ids.components != 1
            || !matches!(ids.kind, 5121 | 5123 | 5125)
        {
            return None;
        }
        for i in 0..ids.count {
            let mut bytes = [0; 4];
            bytes[..ids.size].copy_from_slice(ids.row(i));
            let v = u32::from_le_bytes(bytes) as usize;
            if v >= n || i / 3 >= ids.count / 3 {
                return Some(
                    json!({"key":key,"face":i/3,"corner":i%3,"index":v,"vertex_count":n,"index_count":ids.count,"suggestion":"Restore complete in-range triangles in the source; deletion cannot infer the missing corners."}),
                );
            }
        }
        None
    };
    match locate() {
        Some(details) => err.details(details),
        None => err,
    }
}
fn check(x: Q) -> Result<Q> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(bad("repair measurement outside Q127.128 range"))
    }
}
fn canonical([a, b, c]: [usize; 3]) -> [usize; 3] {
    [a, b, c].min([b, c, a]).min([c, a, b])
}
fn edge(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}
fn material(rev: &Revision, key: Key) -> Result<Option<Value>> {
    if let Some(m) = rev.changes.get(&key).and_then(|p| p.material) {
        return Ok(Some(json!(m)));
    }
    Ok(rev.src()?.binding(key)?.1.get("material").cloned())
}
pub(super) fn count(d: &Value, field: &str) -> usize {
    match field {
        "self_hit" => usize::from(!d[field].is_null()),
        "uv_overlap" => d["uv_overlap_total"].as_u64().unwrap_or(0) as usize,
        "inward" => usize::from(d[field] == true),
        _ => d[field].as_array().map_or(0, Vec::len),
    }
}
fn overlaps(
    g: &Geometry,
    uv: &[V2],
    path: &str,
    pairs: &mut usize,
    total: &mut usize,
    out: &mut Vec<Value>,
) -> Result<()> {
    let mut bounds = Vec::with_capacity(g.faces.len());
    for (i, &f) in g.faces.iter().enumerate() {
        let [a, b, c] = f.map(|j| uv[j]);
        if determinant(a, b, c) != bnum::types::I1024::default() {
            bounds.push((a.min(b).min(c), a.max(b).max(c), i));
        }
    }
    bounds.sort_unstable_by_key(|&(lo, _, i)| (lo.x, i));
    for (j, &(lo, hi, i)) in bounds.iter().enumerate() {
        for &(low, high, k) in &bounds[j + 1..] {
            if low.x >= hi.x {
                break;
            }
            *pairs += 1;
            if *pairs > UV_PAIR_LIMIT {
                return Err(Error::new("repair_budget_exceeded", "UV sweep pair limit")
                    .details(json!({"limit":UV_PAIR_LIMIT,"stream":path,"faces":[i,k]})));
            }
            if low.y < hi.y
                && high.y > lo.y
                && crate::uv::overlap(g.faces[i].map(|v| uv[v]), g.faces[k].map(|v| uv[v]))
            {
                *total += 1;
                if out.len() < 4096 {
                    out.push(json!({"stream":path,"faces":[i,k]}));
                }
            }
        }
    }
    Ok(())
}

pub(super) struct Audit {
    pub(super) g: Geometry,
    pub(super) findings: Value,
    area: Q,
    volume: Option<Q>,
}
impl Audit {
    pub(super) fn measure(rev: &Revision, key: Key, t: &Thresholds) -> Result<Self> {
        Self::measure_using(rev, key, t, || rev.inspect_defects(key))
    }
    pub(super) fn measure_using(
        rev: &Revision,
        key: Key,
        t: &Thresholds,
        inspect: impl FnOnce() -> Result<Value>,
    ) -> Result<Self> {
        if [t.max_edge_mm, t.max_aspect, t.min_wall_mm]
            .into_iter()
            .flatten()
            .any(|x| x <= ZERO)
        {
            return Err(bad(
                "positive max_edge_mm, max_aspect and min_wall_mm required",
            ));
        }
        let src = rev.src()?;
        let g = src
            .geometry(key, &rev.changes)
            .map_err(|e| index_error(src, key, e))?;
        let world = src.world(key.node)?;
        let mut d = inspect()?;
        // Existing weight diagnostics use packed IDs. Undo the encoder's tail
        // compaction so every reported location is a current Studio vertex.
        let n = g.points.len() - g.removed.len();
        if !g.removed.is_empty() && count(&d, "invalid_weights") != 0 {
            let remap: BTreeMap<_, _> = g
                .removed
                .range(..n)
                .copied()
                .zip((n..g.points.len()).filter(|v| !g.removed.contains(v)))
                .collect();
            for row in d["invalid_weights"].as_array_mut().unwrap() {
                if let Some(v) = remap.get(&(row["vertex"].as_u64().unwrap() as usize)) {
                    row["vertex"] = json!(v);
                }
            }
        }
        let mut area = ZERO;
        let mut signed = ZERO;
        let mut incident = vec![false; g.points.len()];
        let mut seen = BTreeMap::new();
        let mut duplicates = Vec::new();
        let mut opposed = Vec::new();
        let mut long = BTreeMap::new();
        let mut skinny = Vec::new();
        let mut repeated = Vec::new();
        let origin = g.points[g.faces.first().ok_or_else(|| bad("empty repair surface"))?[0]];
        for (i, &f) in g.faces.iter().enumerate() {
            for v in f {
                incident[v] = true;
            }
            let [a, b, c] = f;
            if a == b || b == c || c == a {
                repeated.push(i);
            }
            if let Some(&first) = seen.get(&canonical(f)) {
                duplicates.push([first, i]);
            } else {
                if let Some(&first) = seen.get(&canonical([a, c, b])) {
                    opposed.push([first, i]);
                }
                seen.insert(canonical(f), i);
            }
            let [x, y, z] = f.map(|v| world.transform_vector3(g.points[v] - origin));
            let axis = (y - x).cross(z - x);
            let twice = check(axis.length())?;
            area += twice;
            signed += axis.dot(x);
            if let Some(max) = t.max_aspect
                && twice > ZERO
            {
                let aspect = check(aspect_ratio([x, y, z]))?;
                if aspect > max {
                    skinny.push(json!({"face":i,"aspect":aspect}));
                }
            }
            if let Some(max) = t.max_edge_mm {
                for (u, v) in edges(f) {
                    let length =
                        check(world.transform_vector3(g.points[u] - g.points[v]).length())?;
                    if length > max {
                        long.insert(edge(u, v), length);
                    }
                }
            }
        }
        let isolated: Vec<_> = incident
            .iter()
            .enumerate()
            .filter_map(|(i, &used)| (!used && !g.removed.contains(&i)).then_some(i))
            .collect();
        let signed = check(signed / num(6))?;
        let solid = [
            "boundary",
            "flipped",
            "nonmanifold",
            "self_hit",
            "degenerate",
        ]
        .iter()
        .all(|k| count(&d, k) == 0)
            && duplicates.is_empty()
            && opposed.is_empty()
            && signed != ZERO;
        let volume = solid.then(|| signed.abs());
        d["inward"] = json!(
            solid && d["components"] == 1 && (signed < ZERO) != (world.basis.determinant() < ZERO)
        );
        if let Some(minimum) = t.min_wall_mm {
            // Identify split UV/hard-normal corners only for closure. Never
            // weld or renumber the actual surface or its attribute streams.
            let mut ids: Vec<_> = (0..g.points.len()).collect();
            for pair in d["coincident_pairs"].as_array().unwrap() {
                ids[pair[1].as_u64().unwrap() as usize] = ids[pair[0].as_u64().unwrap() as usize];
            }
            let directed: BTreeSet<_> = g
                .faces
                .iter()
                .flat_map(|f| edges(f.map(|i| ids[i])))
                .collect();
            let parity = world.basis.determinant().signum();
            if count(&d, "degenerate") != 0
                || count(&d, "self_hit") != 0
                || signed * parity <= ZERO
                || directed.len() != 3 * g.faces.len()
                || !directed.iter().all(|&(a, b)| directed.contains(&(b, a)))
            {
                return Err(Error::new(
                    "precision_unverified",
                    "min_wall_mm needs a closed outward primitive without self-intersection",
                )
                .details(json!({"key":key})));
            }
            let points: Vec<_> = g
                .points
                .iter()
                .map(|&p| world.transform_vector3(p - origin))
                .collect();
            let tree = crate::contact::Solid::indexed(
                &points,
                g.faces.iter().copied().enumerate(),
                parity,
            );
            let mut thin = vec![];
            let mut shortest = Q::MAX;
            for face in 0..g.faces.len() {
                let distance = tree.wall_chord(face, parity, |i| g.faces[i].map(|v| points[v]))?;
                shortest = shortest.min(distance);
                if distance < minimum {
                    thin.push(json!({"face":face,"distance_mm":distance}));
                }
            }
            d["thin_walls"] = Value::Array(thin);
            d["wall_measurement"] = json!({"method":"inward_face_centroid_chords","minimum_mm":shortest,"samples":g.faces.len(),"continuous_minimum_certified":false});
        }
        d["isolated_vertices"] = json!(isolated);
        d["duplicate_faces"] = json!(duplicates);
        d["opposite_faces"] = json!(opposed);
        d["repeated_indices"] = json!(repeated);
        d["long_edges"] = Value::Array(
            long.into_iter()
                .map(|(edge, length)| json!({"edge":edge,"length_mm":length}))
                .collect(),
        );
        d["skinny_faces"] = Value::Array(skinny);
        let slot = material(rev, key)?;
        d["material"] = json!(slot);
        let materials = src.doc["materials"].as_array().map_or(0, Vec::len);
        d["invalid_material"] = if slot.is_some_and(|v| {
            v.as_u64()
                .is_none_or(|i| !src.doc["materials"][i as usize].is_object())
        }) {
            json!([{"key":key,"actual":d["material"],"available":materials}])
        } else {
            json!([])
        };
        let patch = rev.changes.get(&key);
        let extra = patch.map_or(&[][..], |p| p.topology.added.as_slice());
        let streams = src.attributes(key, g.points.len() - extra.len())?;
        let mut seams = vec![];
        let mut breaks = vec![];
        let mut conflicts = vec![];
        let mut uv_overlap = vec![];
        let mut uv_overlap_total = 0;
        let mut pairs = 0;
        for (path, s) in &streams {
            if path == "/attributes/POSITION" {
                continue;
            }
            let row = |i| s.edited(i, path, extra, patch);
            for pair in d["coincident_pairs"].as_array().unwrap() {
                let [a, b] = [0usize, 1].map(|j| pair[j].as_u64().unwrap() as usize);
                if row(a) != row(b) {
                    let list = if path == NORMAL {
                        &mut breaks
                    } else if path.starts_with("/attributes/TEXCOORD_") {
                        &mut seams
                    } else {
                        &mut conflicts
                    };
                    list.push(json!({"vertices":pair,"stream":path}));
                }
            }
            if path.starts_with("/attributes/TEXCOORD_") {
                let uv = (0..g.points.len())
                    .map(|i| Ok(V2::from_slice(&s.values(row(i))?)))
                    .collect::<Result<Vec<_>>>()?;
                overlaps(
                    &g,
                    &uv,
                    path,
                    &mut pairs,
                    &mut uv_overlap_total,
                    &mut uv_overlap,
                )?;
            }
        }
        let mut reversed = Vec::new();
        if let Some(s) = streams.get(NORMAL) {
            s.continuous(3)?;
            let mut sums = vec![V3::ZERO; g.points.len()];
            for &f in &g.faces {
                let axis = normal(&g.points, f);
                for v in f {
                    sums[v] += axis;
                }
            }
            for (i, v) in sums.into_iter().enumerate() {
                if !incident[i] {
                    continue;
                }
                let value = V3::from_slice(&s.values(s.edited(i, NORMAL, extra, patch))?);
                if value == V3::ZERO || check(value.dot(v))? < ZERO {
                    reversed.push(i);
                }
            }
        }
        d["uv_seams"] = Value::Array(seams);
        d["normal_discontinuities"] = Value::Array(breaks);
        d["attribute_seams"] = Value::Array(conflicts);
        d["reversed_normals"] = json!(reversed);
        d["uv_overlap"] = Value::Array(uv_overlap);
        d["uv_overlap_total"] = json!(uv_overlap_total);
        d["area_mm2"] = json!(check(area * MID)?);
        d["volume_mm3"] = json!(volume);
        d["volume_status"] = json!(if solid {
            "absolute_signed_sum"
        } else {
            "unverified"
        });
        d["contact_status"] = json!(if count(&d, "degenerate") == 0 {
            "first_self_hit_and_primitive_penetrations"
        } else {
            "unverified_degenerate"
        });
        d["indexed"] = json!(g.indexed);
        Ok(Self {
            g,
            findings: d,
            area: area * MID,
            volume,
        })
    }
    fn report(mut self, limit: usize) -> Value {
        let mut counts = json!({});
        for (key, value) in self.findings.as_object_mut().unwrap() {
            if key == "self_hit" {
                continue;
            }
            if let Some(rows) = value.as_array_mut() {
                counts[key] = json!(rows.len());
                rows.truncate(limit);
            }
        }
        counts["self_hit"] = json!(count(&self.findings, "self_hit"));
        counts["uv_overlap"] = self.findings["uv_overlap_total"].take();
        self.findings
            .as_object_mut()
            .unwrap()
            .remove("uv_overlap_total");
        self.findings["counts"] = counts;
        self.findings["limit_per_finding"] = json!(limit);
        self.findings
    }
}

fn conflict(message: impl Into<String>) -> Error {
    Error::new("constraint_conflict", message)
}
fn editable(region: &Region, id: usize) -> Result<()> {
    if !region.free.contains(&id) {
        return Err(conflict(format!("locked or unselected vertex {id}")));
    }
    Ok(())
}
fn isolated(session: &mut Session, before: &Audit, ids: &[usize]) -> Result<()> {
    let r = session.current.region.as_ref().unwrap();
    let key = r.key;
    for &v in ids {
        editable(r, v)?;
        if r.thickness.iter().any(|t| t.pair.contains(&v))
            || session
                .current
                .view
                .bindings
                .values()
                .any(|b| b.key == key && (b.vertices.contains(&v) || b.back.contains(&v)))
        {
            return Err(conflict(format!("cannot remove bound vertex {v}")));
        }
    }
    let rev = session.revise();
    let patch = rev.changes.entry(key).or_default();
    if patch.topology.faces.is_none() {
        patch.topology.faces = Some(Arc::new(before.g.faces.clone()));
    }
    for &v in ids {
        patch.topology.removed.insert(v);
        patch.positions.remove(&v);
        for rows in patch.rows.values_mut() {
            rows.remove(&v);
        }
    }
    for named in rev
        .selections
        .values_mut()
        .chain(rev.region.iter_mut())
        .filter(|r| r.key == key)
    {
        named
            .selected
            .retain(|i| !patch.topology.removed.contains(i));
        named.free.retain(|i| !patch.topology.removed.contains(i));
    }
    Ok(())
}
fn rebuild_normals(
    session: &mut Session,
    g: &Geometry,
    vertices: &[usize],
    smooth: bool,
) -> Result<()> {
    let rev = &session.current;
    let r = rev.region.as_ref().unwrap();
    let key = r.key;
    let mut unique = BTreeSet::new();
    for &v in vertices {
        editable(r, v)?;
        if !unique.insert(v) {
            return Err(bad("repeated normal vertex"));
        }
    }
    if unique.is_empty() {
        return Err(bad("select normal vertices"));
    }
    let n = rev.changes.get(&key).map_or(0, |p| p.topology.added.len());
    let streams = rev.src()?.attributes(key, g.points.len() - n)?;
    let s = streams
        .get(NORMAL)
        .ok_or_else(|| bad("missing NORMAL stream"))?;
    s.continuous(3)?;
    if streams
        .keys()
        .any(|k| k.ends_with("/TANGENT") || k.starts_with("/targets/") && k.ends_with("/NORMAL"))
    {
        return Err(conflict(
            "rebuild tangent frames and morph normals together; base NORMAL-only edit unsafe",
        ));
    }
    let edits = if smooth {
        let mut sums = BTreeMap::new();
        for &id in vertices {
            sums.insert(g.points[id].to_array(), V3::ZERO);
        }
        for &f in &g.faces {
            let axis = normal(&g.points, f);
            for v in f {
                if let Some(sum) = sums.get_mut(&g.points[v].to_array()) {
                    *sum += axis;
                }
            }
        }
        let mut edits = Vec::with_capacity(vertices.len());
        for &id in vertices {
            let value = sums[&g.points[id].to_array()]
                .try_normalize()
                .ok_or_else(|| bad(format!("undefined normal at {id}")))?;
            edits.push(asset::Edit::Attribute {
                vertex: id,
                name: "NORMAL".into(),
                values: value.to_array().to_vec(),
            });
        }
        edits
    } else {
        vec![asset::Edit::RecalculateNormals {
            vertices: vertices.to_vec(),
        }]
    };
    asset::Op::AssetEdit {
        key,
        edits,
        strict: true,
    }
    .run(session)?;
    Ok(())
}
fn policy(session: &mut Session, defect: &str, policy: autorepair::Policy) -> Result<Value> {
    let (action, _) = session.current.repair_action(defect, policy)?;
    session.mesh_edit(serde_json::from_value(action.clone()).map_err(bad)?)?;
    Ok(action)
}

impl Repair {
    fn apply(&self, session: &mut Session, before: &Audit) -> Result<(Vec<&'static str>, Value)> {
        use glb::Edit;
        let r = session.current.region.as_ref().unwrap();
        let key = self.key;
        let d = &before.findings;
        let mut action = Value::Null;
        let targets = match &self.strategy {
            Strategy::Cleanup { remove } => {
                if remove.is_empty() || remove.iter().collect::<BTreeSet<_>>().len() != remove.len()
                {
                    return Err(bad("choose distinct cleanup defects"));
                }
                let mut faces = BTreeSet::new();
                let mut targets = Vec::new();
                let mut vertices = vec![];
                for defect in remove {
                    match defect {
                        Cleanup::DuplicateFaces => {
                            targets.push("duplicate_faces");
                            for pair in d["duplicate_faces"].as_array().unwrap() {
                                let id = pair[1].as_u64().unwrap() as usize;
                                if before.g.faces[id].iter().all(|v| r.free.contains(v)) {
                                    faces.insert(id);
                                }
                            }
                        }
                        Cleanup::Degenerate => {
                            targets.push("degenerate");
                            for id in d["degenerate"].as_array().unwrap() {
                                let i = id.as_u64().unwrap() as usize;
                                if before.g.faces[i].iter().all(|v| r.free.contains(v)) {
                                    faces.insert(i);
                                }
                            }
                        }
                        Cleanup::IsolatedVertices => {
                            targets.push("isolated_vertices");
                            for id in d["isolated_vertices"].as_array().unwrap() {
                                let i = id.as_u64().unwrap() as usize;
                                if r.free.contains(&i) {
                                    vertices.push(i);
                                }
                            }
                        }
                    }
                }
                if !vertices.is_empty() {
                    isolated(session, before, &vertices)?;
                }
                if !faces.is_empty() {
                    session.mesh_edit(Edit::DeleteFaces {
                        faces: faces.into_iter().collect(),
                    })?;
                }
                targets
            }
            Strategy::Weld { keep, remove } => {
                session.mesh_edit(Edit::Weld {
                    keep: *keep,
                    remove: *remove,
                    tolerance_mm: ZERO,
                })?;
                vec!["coincident_pairs"]
            }
            Strategy::Orient {} => {
                action = policy(session, "flipped", autorepair::Policy::Orient)?;
                vec!["flipped"]
            }
            Strategy::FlipInward {} => {
                if d["inward"] != true {
                    return Err(bad("need one inward oriented closed component"));
                }
                session.mesh_edit(Edit::FlipFaces {
                    faces: (0..before.g.faces.len()).collect(),
                })?;
                vec!["inward"]
            }
            Strategy::Fill { ring } => {
                if !self.allow.openings {
                    return Err(conflict("allow.openings required for intentional closure"));
                }
                session.mesh_edit(Edit::Fill { ring: ring.clone() })?;
                vec!["boundary"]
            }
            Strategy::FillSingle { max_perimeter_mm } => {
                if !self.allow.openings {
                    return Err(conflict("allow.openings required for intentional closure"));
                }
                action = policy(
                    session,
                    "boundary",
                    autorepair::Policy::Fill {
                        max_perimeter_mm: *max_perimeter_mm,
                    },
                )?;
                vec!["boundary"]
            }
            Strategy::Relax {} => {
                if before
                    .g
                    .faces
                    .iter()
                    .any(|&[i, j, k]| i == j && i == k && r.free.contains(&i))
                {
                    return Err(Error::new(
                        "ambiguous_repair",
                        "a single repeated index has no triangle span; use explicit cleanup",
                    ));
                }
                action = policy(
                    session,
                    "degenerate",
                    autorepair::Policy::Relax {
                        max_displacement_mm: self.budget.max_displacement_mm,
                    },
                )?;
                vec!["degenerate"]
            }
            Strategy::SeparateFan { vertex, faces } => {
                if !self.allow.openings {
                    return Err(conflict("allow.openings required to split a fan"));
                }
                if !d["nonmanifold"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["disconnected_fan"] == *vertex)
                {
                    return Err(bad("expected disconnected fan at vertex"));
                }
                session.mesh_edit(Edit::SeparateFan {
                    vertex: *vertex,
                    faces: faces.clone(),
                })?;
                vec!["nonmanifold"]
            }
            Strategy::SeparateEdge { edge, faces } => {
                if !self.allow.openings {
                    return Err(conflict("allow.openings required to split an edge fan"));
                }
                session.mesh_edit(Edit::SeparateEdge {
                    edge: *edge,
                    faces: faces.clone(),
                })?;
                vec!["nonmanifold"]
            }
            Strategy::Separate {
                defect,
                direction,
                clearance_mm,
            } => {
                let name = match defect {
                    Contact::SelfHit => "self_hit",
                    Contact::Penetration => "penetration",
                };
                action = policy(
                    session,
                    name,
                    autorepair::Policy::Separate {
                        direction: *direction,
                        clearance_mm: *clearance_mm,
                        max_displacement_mm: self.budget.max_displacement_mm,
                    },
                )?;
                vec![name]
            }
            Strategy::SplitLong { edge: [a, b] } => {
                if !d["long_edges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["edge"] == json!(edge(*a, *b)))
                {
                    return Err(bad("choose an edge longer than thresholds.max_edge_mm"));
                }
                editable(r, *a)?;
                editable(r, *b)?;
                session.mesh_edit(Edit::SplitEdge {
                    edge: [*a, *b],
                    t: MID,
                    seams: true,
                })?;
                vec!["long_edges"]
            }
            Strategy::FlipDiagonal { edge } => {
                if !d["skinny_faces"].as_array().unwrap().iter().any(|row| {
                    let f = before.g.faces[row["face"].as_u64().unwrap() as usize];
                    edge.iter().all(|v| f.contains(v))
                }) {
                    return Err(bad(
                        "choose an interior edge of a face exceeding thresholds.max_aspect",
                    ));
                }
                session.mesh_edit(Edit::DissolveEdge { edge: *edge })?;
                vec!["skinny_faces"]
            }
            Strategy::RebuildNormals {
                vertices,
                smooth_coincident,
            } => {
                if !self.allow.normals {
                    return Err(conflict(
                        "allow.normals required; hard edges may be intentional",
                    ));
                }
                rebuild_normals(session, &before.g, vertices, *smooth_coincident)?;
                vec!["reversed_normals", "normal_discontinuities"]
            }
            Strategy::NormalizeWeights {} => {
                if !self.allow.weights {
                    return Err(conflict("allow.weights required"));
                }
                let vertices = d["invalid_weights"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["vertex"].as_u64().unwrap() as usize)
                    .collect();
                session.mesh_edit(Edit::RepairWeights { vertices })?;
                vec!["invalid_weights"]
            }
            Strategy::ExtendUv { set } => {
                if !self.allow.uv {
                    return Err(conflict("allow.uv required"));
                }
                action = policy(
                    session,
                    "degenerate_uv",
                    autorepair::Policy::ExtendUv { set: *set },
                )?;
                vec!["degenerate_uv"]
            }
            Strategy::RepairUv { set, values } => {
                if !self.allow.uv {
                    return Err(conflict(
                        "allow.uv required; seams and overlaps may be intentional",
                    ));
                }
                if values.is_empty()
                    || values.iter().map(|(i, _)| i).collect::<BTreeSet<_>>().len() != values.len()
                {
                    return Err(bad("distinct UV stations required"));
                }
                session.mesh_edit(Edit::RepairUv {
                    set: *set,
                    values: values.clone(),
                })?;
                vec!["uv_overlap", "uv_seams", "degenerate_uv"]
            }
            Strategy::Material { material } => {
                if !self.allow.material
                    || r.free.len() != before.g.points.len() - before.g.removed.len()
                {
                    return Err(conflict(
                        "material reassignment requires allow.material and the whole primitive unlocked",
                    ));
                }
                asset::Op::AssetEdit {
                    key,
                    edits: vec![asset::Edit::Material {
                        material: *material,
                    }],
                    strict: true,
                }
                .run(session)?;
                vec!["invalid_material"]
            }
        };
        Ok((targets, action))
    }
}

fn face_delta(old: &[[usize; 3]], new: &[[usize; 3]]) -> (Vec<usize>, Vec<usize>) {
    // Compare oriented multisets, not array offsets. A deletion may shift the
    // entire tail without changing any of its triangles.
    let mut faces = BTreeMap::<_, Vec<usize>>::new();
    for (i, &f) in old.iter().enumerate().rev() {
        faces.entry(canonical(f)).or_default().push(i);
    }
    let mut inserted = vec![];
    for (i, &f) in new.iter().enumerate() {
        if faces.get_mut(&canonical(f)).and_then(Vec::pop).is_none() {
            inserted.push(i);
        }
    }
    let mut removed: Vec<_> = faces.into_values().flatten().collect();
    removed.sort_unstable();
    (removed, inserted)
}

pub(super) struct DeltaPolicy<'a> {
    key: Key,
    budget: &'a Budget,
    allow: Permissions,
    tangent: bool,
}
impl<'a> DeltaPolicy<'a> {
    pub(super) fn fillet(
        key: Key,
        budget: &'a Budget,
        deforming_topology: bool,
        drop_attributes: bool,
    ) -> Self {
        Self {
            key,
            budget,
            tangent: true,
            allow: Permissions {
                normals: true,
                deforming_topology,
                drop_attributes,
                ..Default::default()
            },
        }
    }

    pub(super) fn diff(
        &self,
        prior: &Revision,
        next: &Revision,
        a: &Audit,
        b: &Audit,
    ) -> Result<Value> {
        let key = self.key;
        let src = prior.src()?;
        let dst = next.src()?;
        let world = src.world(key.node)?;
        let region = prior.region.as_ref().unwrap();
        let mut max_move = ZERO;
        let mut moved = vec![];
        for (i, &p) in a.g.points.iter().enumerate() {
            if !b.g.removed.contains(&i) && p != b.g.points[i] {
                editable(region, i)?;
                moved.push(i);
                max_move =
                    max_move.max(check(world.transform_vector3(p - b.g.points[i]).length())?);
            }
        }
        let deleted: Vec<_> = b.g.removed.difference(&a.g.removed).copied().collect();
        for r in prior
            .selections
            .values()
            .chain(&prior.view.regions)
            .filter(|r| r.key == key)
        {
            if r.thickness
                .iter()
                .flat_map(|t| t.pair)
                .any(|v| deleted.binary_search(&v).is_ok())
            {
                return Err(conflict("repair would delete a saved thickness endpoint"));
            }
        }
        if prior
            .view
            .regions
            .iter()
            .filter(|r| r.key == key)
            .any(|r| deleted.iter().any(|i| r.selected.contains(i)))
        {
            return Err(conflict("repair would delete a registered solver station"));
        }
        let inserted = b.g.points.len() - a.g.points.len();
        let (removed_faces, added_faces) = face_delta(&a.g.faces, &b.g.faces);
        for &i in &removed_faces {
            for v in a.g.faces[i] {
                editable(region, v)?;
            }
        }
        let topology = !deleted.is_empty()
            || inserted != 0
            || !removed_faces.is_empty()
            || !added_faces.is_empty();
        let area = check(b.area - a.area)?;
        let volume = a
            .volume
            .zip(b.volume)
            .map(|(x, y)| check(y - x))
            .transpose()?;
        let mut delta = json!({
            "added_vertices":inserted,"removed_vertices":deleted.len(),
            "added_faces":added_faces.len(),"removed_faces":removed_faces.len(),
            "topology_changed":topology,"max_displacement_mm":max_move,
            "area_change_mm2":area,"volume_change_mm3":volume,
            "scope":{"key":key,"removed_vertices":deleted,"added_vertex_start":a.g.points.len(),
                "moved_vertices":moved,"removed_faces":removed_faces,"added_faces":added_faces}
        });
        let limit = self.budget;
        if inserted > limit.max_added_vertices
            || deleted.len() > limit.max_removed_vertices
            || removed_faces.len() > limit.max_removed_faces
            || added_faces.len() > limit.max_added_faces
            || max_move > limit.max_displacement_mm
            || limit
                .max_area_change_mm2
                .is_some_and(|max| area.abs() > max)
            || limit
                .max_volume_change_mm3
                .is_some_and(|max| volume.is_none_or(|v| v.abs() > max))
        {
            return Err(Error::new(
                "repair_budget_exceeded",
                "measured change exceeds budget or bounded volume is unavailable",
            )
            .details(json!({"actual":delta,"expected":limit})));
        }
        let old_patch = prior.changes.get(&key);
        let new_patch = next.changes.get(&key);
        let old_extra = old_patch.map_or(&[][..], |p| p.topology.added.as_slice());
        let new_extra = new_patch.map_or(&[][..], |p| p.topology.added.as_slice());
        let old = src.attributes(key, a.g.points.len() - old_extra.len())?;
        let new = dst.attributes(key, b.g.points.len() - new_extra.len())?;
        if old.keys().ne(new.keys())
            || src.doc["animations"] != dst.doc["animations"]
            || src.doc["skins"] != dst.doc["skins"]
        {
            return Err(conflict(
                "repair changed animation, skin binding or attribute layout",
            ));
        }
        let deforming = old
            .keys()
            .any(|p| p.starts_with("/targets/") || p.starts_with("/attributes/WEIGHTS_"));
        if topology && deforming && !self.allow.deforming_topology {
            return Err(conflict(
                "allow.deforming_topology required for a weighted or morphed mesh; poses not certified",
            ));
        }
        if old.len() > 1 && !deleted.is_empty() && !self.allow.drop_attributes {
            return Err(conflict(
                "allow.drop_attributes required to discard vertex rows",
            ));
        }
        let mut streams = json!({});
        let mut uv = 0;
        let mut skin = 0;
        for (path, from) in &old {
            if path == "/attributes/POSITION" {
                continue;
            }
            let to = &new[path];
            let mut rows = Vec::new();
            for i in 0..a.g.points.len() {
                if !b.g.removed.contains(&i)
                    && from.edited(i, path, old_extra, old_patch)
                        != to.edited(i, path, new_extra, new_patch)
                {
                    editable(region, i)?;
                    rows.push(i);
                }
            }
            let permitted = if path.starts_with("/attributes/TEXCOORD_") {
                uv += rows.len();
                self.allow.uv
            } else if path.starts_with("/attributes/WEIGHTS_") {
                skin += rows.len();
                self.allow.weights
            } else {
                (path == NORMAL && self.allow.normals)
                    || (path == "/attributes/TANGENT" && self.tangent)
            };
            if !rows.is_empty() && !permitted {
                return Err(conflict(format!("unauthorized change to {path}"))
                    .details(json!({"vertices":rows})));
            }
            streams[path] =
                json!({"changed_vertices":rows,"added":inserted,"removed":deleted.len()});
        }
        if uv > 0 && old.contains_key("/attributes/TANGENT") {
            return Err(conflict(
                "UV edits require a tangent-frame rebuild; refusing stale tangents",
            ));
        }
        let material_changed = material(prior, key)? != material(next, key)?;
        if material_changed && !self.allow.material {
            return Err(conflict("material change not permitted"));
        }
        delta["attributes"] = json!({
            "streams":streams,"uv_rows_changed":uv,"weight_rows_changed":skin,
            "material_changed":material_changed,"animation_channels_changed":false,
            "skin_bindings_changed":false,"deforming":deforming,"pose_validation":"not_run"
        });
        Ok(delta)
    }
}

impl Repair {
    fn run(mut self, session: &mut Session, propose: bool) -> Result<Value> {
        let key = self.key;
        let current = &session.current;
        if current.native.is_some() {
            return Err(bad(
                "heal_mesh requires an editable mesh source, not a native project",
            ));
        }
        if current
            .region
            .as_ref()
            .is_none_or(|r| r.key != key || r.free.is_empty())
        {
            return Err(conflict(
                "select and unlock a region on the requested primitive",
            ));
        }
        if self.budget.max_displacement_mm < ZERO
            || self.budget.max_area_change_mm2.is_some_and(|x| x < ZERO)
            || self.budget.max_volume_change_mm3.is_some_and(|x| x < ZERO)
        {
            return Err(bad("repair budgets must be nonnegative"));
        }
        if propose || self.revision.is_some() {
            let revision = session.replay_identity()?;
            if self.revision.as_ref().is_some_and(|v| *v != revision) {
                return Err(Error::new(
                    "stale_revision",
                    "repair target changed; diagnose and propose again",
                )
                .details(json!({"key":key,"actual":revision,"expected":self.revision})));
            }
            self.revision = Some(revision);
        }
        let before = Audit::measure(current, key, &self.thresholds)?;
        if !before.g.indexed {
            return Err(bad("heal_mesh requires indexed TRIANGLES"));
        }
        let mut trial = Session {
            current: current.clone(),
            ..Default::default()
        };
        let (targets, action) = self.apply(&mut trial, &before)?;
        let after = Audit::measure(&trial.current, key, &self.thresholds)?;
        let a = &before.findings;
        let b = &after.findings;
        let improved = |k: &&str| count(b, k) < count(a, k);
        let reduced = if matches!(self.strategy, Strategy::Cleanup { .. }) {
            targets.iter().all(improved)
        } else {
            targets.iter().any(improved)
        };
        if !reduced {
            return Err(Error::new("repair_failed","no measured reduction for the selected defects")
                .details(json!({"key":key,"targets":targets,"before":before.report(8),"after":after.report(8)})));
        }
        for name in [
            "nonmanifold",
            "flipped",
            "self_hit",
            "penetration",
            "degenerate",
            "duplicate_faces",
            "opposite_faces",
            "repeated_indices",
            "invalid_weights",
            "invalid_material",
            "degenerate_uv",
            "uv_overlap",
            "reversed_normals",
            "isolated_vertices",
            "inward",
            "skinny_faces",
            "long_edges",
            "thin_walls",
        ] {
            if count(b, name) > count(a, name) {
                return Err(Error::new("repair_failed",format!("repair introduced {name}"))
                    .details(json!({"key":key,"defect":name,"before":count(a,name),"after":count(b,name),"locations":after.report(8)[name]})));
            }
        }
        let policy = DeltaPolicy {
            key,
            budget: &self.budget,
            tangent: false,
            allow: Permissions {
                drop_attributes: self.allow.drop_attributes
                    || matches!(self.strategy, Strategy::Weld { .. }),
                ..self.allow
            },
        };
        let delta = policy.diff(current, &trial.current, &before, &after)?;
        let mut result = json!({"key":key,"targets":targets,"strategy":self.strategy,
            "before":before.report(16),"after":after.report(16),"delta":delta});
        if !action.is_null() {
            result["resolved_action"] = action;
        }
        if propose {
            let mut command = serde_json::to_value(&self).map_err(bad)?;
            command["op"] = json!("heal_mesh");
            result["command"] = command;
            result["committed"] = json!(false);
        } else {
            // Internal steps, including row cleanup, are one Studio undo unit.
            session.future.clear();
            session
                .history
                .push(std::mem::replace(&mut session.current, trial.current));
        }
        Ok(result)
    }
}

fn guidance(d: &Value) -> Value {
    let mut choices = json!({});
    for (finding, suggestion) in [
        (
            "isolated_vertices",
            "cleanup.remove: isolated_vertices; unlock only unwanted stations",
        ),
        (
            "duplicate_faces",
            "cleanup.remove: duplicate_faces (oriented copies only)",
        ),
        (
            "opposite_faces",
            "Opposite sides may be a two-sided design. Review listed faces and select explicit mesh_edit.delete_faces if unwanted.",
        ),
        (
            "degenerate",
            "cleanup.remove: degenerate, or relax for one free station",
        ),
        (
            "coincident_pairs",
            "weld with keep/remove only across byte-identical attributes; otherwise preserve seam",
        ),
        (
            "nonmanifold",
            "separate_edge or separate_fan with an explicit incident face partition",
        ),
        (
            "boundary",
            "fill an explicit planar ring in reverse boundary direction, or fill_single with max_perimeter_mm; outer rims may be intentional",
        ),
        (
            "flipped",
            "orient; for ambiguous open components choose faces explicitly with repair.flip_faces",
        ),
        (
            "inward",
            "flip_inward for a single closed shell; do not invert cavity walls",
        ),
        (
            "reversed_normals",
            "rebuild_normals on listed vertices without tangent or morph-normal dependencies",
        ),
        (
            "normal_discontinuities",
            "inspect hard edges first; rebuild_normals with smooth_coincident only for unwanted splits",
        ),
        (
            "self_hit",
            "separate with defect self_hit, direction, clearance_mm and one entire disconnected component",
        ),
        (
            "penetration",
            "separate with defect penetration, direction and clearance_mm; check nearby primitives",
        ),
        (
            "thin_walls",
            "Review inward chord samples and adjust the opposing surface before repeating the same threshold.",
        ),
        (
            "long_edges",
            "split_long on a listed edge, selecting every seam copy and incident face",
        ),
        (
            "skinny_faces",
            "flip_diagonal on a shared interior edge of a listed triangle",
        ),
        (
            "invalid_weights",
            "normalize_weights for nonnegative, nonzero rows; otherwise assign joints explicitly",
        ),
        (
            "uv_overlap",
            "repair_uv with explicit set and vertex/value pairs after checking intentional stacked islands",
        ),
        (
            "uv_seams",
            "repair_uv only for an unwanted seam; tangent-dependent charts require rebaking",
        ),
        (
            "degenerate_uv",
            "extend_uv with set and exactly one movable UV station per affected triangle",
        ),
        (
            "invalid_material",
            "material with an existing slot and the entire primitive unlocked",
        ),
    ] {
        if count(d, finding) > 0 {
            choices[finding] = json!(suggestion);
        }
    }
    choices
}

// Suggestions are not permissions. Only propose_repair may promote a strategy
// to an executable command, after trialling it on the user's unlocked region.
fn candidates(d: &Value) -> Vec<Value> {
    let mut choices = Vec::new();
    let cleanup: Vec<_> = ["isolated_vertices", "duplicate_faces", "degenerate"]
        .into_iter()
        .filter(|k| count(d, k) > 0)
        .collect();
    if !cleanup.is_empty() {
        choices.push(json!({"kind":"cleanup","remove":cleanup}));
    }
    if count(d, "flipped") > 0 {
        choices.push(json!({"kind":"orient"}));
    }
    if count(d, "inward") > 0 {
        choices.push(json!({"kind":"flip_inward"}));
    }
    if count(d, "invalid_weights") > 0 {
        choices.push(json!({"kind":"normalize_weights"}));
    }
    if count(d, "long_edges") > 0 {
        choices.push(json!({"kind":"split_long","edge":d["long_edges"][0]["edge"]}));
    }
    if count(d, "reversed_normals") > 0 {
        choices.push(json!({"kind":"rebuild_normals","vertices":[d["reversed_normals"][0]]}));
    }
    if count(d, "coincident_pairs") > 0
        && ["attribute_seams", "normal_discontinuities", "uv_seams"]
            .iter()
            .all(|k| count(d, k) == 0)
    {
        let pair = &d["coincident_pairs"][0];
        choices.push(json!({"kind":"weld","keep":pair[0],"remove":pair[1]}));
    }
    choices
}

impl Op {
    pub(super) fn run(self, session: &mut Session) -> Result<Value> {
        match self {
            Self::DiagnoseMesh {
                key,
                thresholds,
                limit,
            } => {
                let limit = limit.unwrap_or(32);
                if !(1..=4096).contains(&limit) {
                    return Err(bad("limit must be in 1..4096"));
                }
                let audit = Audit::measure(&session.current, key, &thresholds)?;
                let suggestions = guidance(&audit.findings);
                let strategies = candidates(&audit.findings);
                let mut out = audit.report(limit);
                out["candidate_strategies"] = json!(strategies);
                out["thresholds"] = json!(thresholds);
                out["suggestions"] = suggestions;
                out["isolated_edges"] = json!({"status":"unsupported","reason":"TRIANGLES contain no independent edge records"});
                Ok(out)
            }
            Self::ProposeRepair(spec) => spec.run(session, true),
            Self::HealMesh(spec) => spec.run(session, false),
        }
    }
}

pub(super) fn describe(name: &str) -> Value {
    let edit = name == "heal_mesh";
    let diagnose = name == "diagnose_mesh";
    let mut example = json!({"op":name,"key":{"node":0,"primitive":0}});
    if diagnose {
        example["thresholds"] = json!({"max_edge_mm":80,"max_aspect":20});
    } else {
        example["strategy"] = json!({"kind":"cleanup","remove":["duplicate_faces"]});
        example["budget"] = json!({"max_removed_faces":1});
    }
    let description = match name {
        "diagnose_mesh" => {
            "Inspect a primitive in bind pose; report defect IDs, positions in index space, measurements and repair choices. Boundaries, seams and overlaps can be intentional."
        }
        "propose_repair" => {
            "Trial a requested strategy against a matching unlocked region. Returns measured before/after, delta and a revision-bound heal_mesh command; no mutation."
        }
        _ => {
            "Apply one explicit repair strategy to an unlocked region. Budget replacements as both removed and added oriented faces. Use preview.command before committing."
        }
    };
    let output = if diagnose {
        json!({"type":"object","required":["key","counts","area_mm2","volume_status","suggestions"]})
    } else {
        let mut required = vec!["key", "targets", "strategy", "before", "after", "delta"];
        if !edit {
            required.extend(["command", "committed"]);
        }
        json!({"type":"object","required":required})
    };
    json!({"description":description,"outputSchema":output,
        "example":example,"changes_topology":edit,"affects_attributes":edit,"undoable":edit,
        "preconditions":if diagnose {"open triangle primitive"} else {"indexed primitive and matching unlocked region"},
        "error_codes":["invalid_studio","constraint_conflict","repair_budget_exceeded","stale_revision","ambiguous_repair","repair_failed"],
        "units":"world mm, mm2, mm3; local NORMAL; normalized UV","limits":{"uv_sweep_pairs":UV_PAIR_LIMIT,"limit":[1,4096],"default_limit":32,"thresholds":"positive only","budgets":"nonnegative; counts and displacement default to zero"}})
}
