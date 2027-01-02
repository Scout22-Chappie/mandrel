//! Read the working revision, not the unmodified source accessors.
use super::*;
use crate::contact::Solid;

pub(super) const OPS: &[&str] = &[
    "scene_query",
    "spatial_relation",
    "preview_operation",
    "estimate_effect",
    "compare_revision",
    "validate",
];
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    SceneQuery {
        section: Option<String>,
        object_ref: Option<usize>,
        fields: Option<Vec<String>>,
        limit: Option<usize>,
        cursor: Option<usize>,
        revision: Option<String>,
    },
    SpatialRelation {
        a: Key,
        b: Key,
        space: Option<String>,
        faces: Option<[usize; 2]>,
        tolerance_mm: Option<Q>,
        ground_y_mm: Option<Q>,
    },
    PreviewOperation {
        command: Value,
    },
    EstimateEffect {
        command: Value,
    },
    CompareRevision {
        name: String,
    },
    Validate {
        profile: PathBuf,
        #[serde(default)]
        geometry_only: bool,
    },
}

pub(super) fn describe(name: &str) -> Value {
    let (desc, mut example) = match name {
        "scene_query" => (
            "Page nodes, resources, selections, constraints or history. Geometry is opt-in.",
            json!({"fields":["name","mesh","geometry"],"limit":4}),
        ),
        "spatial_relation" => (
            "Measure two primitive surfaces; lengths in world millimetres",
            json!({"a":{"node":0,"primitive":0},"b":{"node":1,"primitive":0}}),
        ),
        "preview_operation" => (
            "Simulate one eligible edit, including the encoded working diff",
            json!({"command":{"op":"move","motion":{"kind":"translate","delta_mm":[0,1,0]}}}),
        ),
        "estimate_effect" => (
            "Trial an edit and inspect sparse working patch counts without encoding the file",
            json!({"command":{"op":"move","motion":{"kind":"normal","distance_mm":1}}}),
        ),
        "compare_revision" => (
            "Count geometry changes since a checkpoint without returning raw vertex lists",
            json!({"name":"before"}),
        ),
        "validate" => (
            "Run a chosen quality profile on the working native project",
            json!({"profile":"basic"}),
        ),
        _ => unreachable!(),
    };
    example["op"] = json!(name);
    json!({"description":desc,"example":example,"changes_topology":false,"undoable":false})
}

impl Session {
    pub(super) fn preview_effect(&mut self, command: &Value) -> Result<Value> {
        let name = command["op"].as_str().unwrap();
        if fillet::OPS.contains(&name) && command.get("visualization").is_some() {
            return Err(bad(
                "nested previews cannot publish images; use visualization directly on an inspection or preview_only edit",
            ));
        }
        let mut effect = self.dispatch(command, false)?;
        if fillet::edits(name) && command["preview_only"] != true {
            effect["would_commit"] = effect["committed"].take();
            effect["committed"] = json!(false);
        }
        Ok(effect)
    }
    // Trial edits may depend on checkpoints and prior commands, never pending file bytes.
    pub(super) fn trial(&self) -> Self {
        Self {
            fillet_window: self.fillet_window.clone(),
            current: self.current.clone(),
            history: self.history.clone(),
            future: self.future.clone(),
            marks: self.marks.clone(),
            log: self.log.clone(),
            staged: BTreeMap::new(),
        }
    }
}
impl Op {
    pub(super) fn run(self, s: &mut Session) -> Result<Value> {
        match self {
            Self::SceneQuery {
                section,
                object_ref,
                fields,
                limit,
                cursor,
                revision,
            } => {
                let src = s.current.src()?;
                let hash = crate::material::extend_fingerprint(
                    src.fingerprint(),
                    &serde_json::to_vec(&s.log).map_err(bad)?,
                );
                let id = format!("{hash:016x}");
                if revision.as_ref().is_some_and(|r| r != &id) {
                    return Err(Error::new(
                        "revision_mismatch",
                        "refresh scene_query before paging",
                    )
                    .details(json!({"expected":id,"actual":revision,"parameter":"revision"})));
                }
                let section = section.as_deref().unwrap_or("nodes");
                let start = cursor.unwrap_or(0);
                let limit = limit.unwrap_or(32);
                if !(1..=256).contains(&limit) {
                    return Err(bad("limit must be 1..256"));
                }
                let rev = &s.current;
                if section != "nodes" && (fields.is_some() || object_ref.is_some()) {
                    return Err(bad("fields and object_ref apply to nodes"));
                }
                let mut rows = Vec::new();
                let total = match section {
                    "nodes" => {
                        let nodes = src.doc["nodes"]
                            .as_array()
                            .ok_or_else(|| bad("missing nodes"))?;
                        let fields = fields.unwrap_or_else(|| {
                            vec![
                                "name".into(),
                                "children".into(),
                                "mesh".into(),
                                "skin".into(),
                            ]
                        });
                        if object_ref.is_some_and(|i| i >= nodes.len()) {
                            return Err(bad("unknown object_ref"));
                        }
                        let count = if object_ref.is_some() { 1 } else { nodes.len() };
                        let parents = if fields.iter().any(|f| f == "parent") {
                            let mut parents = vec![None; nodes.len()];
                            for (parent, node) in nodes.iter().enumerate() {
                                if let Some(value) = node.get("children") {
                                    for child in
                                        value.as_array().ok_or_else(|| bad("invalid children"))?
                                    {
                                        let id =
                                            child.as_u64().ok_or_else(|| bad("invalid child"))?
                                                as usize;
                                        let slot = parents
                                            .get_mut(id)
                                            .ok_or_else(|| bad("unknown child"))?;
                                        if slot.replace(parent).is_some() {
                                            return Err(bad(format!(
                                                "multiple parents for node {id}"
                                            )));
                                        }
                                    }
                                }
                            }
                            parents
                        } else {
                            Vec::new()
                        };
                        for index in (start..count).take(limit) {
                            let i = object_ref.unwrap_or(index);
                            let node = &nodes[i];
                            let mut row = json!({"object_ref":i});
                            for field in &fields {
                                match field.as_str() {
                                    "name" | "children" | "mesh" | "skin" | "camera" | "extras"
                                    | "weights" => row[field] = node[field].clone(),
                                    "local" => {
                                        row[field] = json!({"translation_m":node["translation"],"rotation":node["rotation"],"scale":node["scale"],"matrix":node["matrix"]})
                                    }
                                    "world" => row[field] = json!(src.world(i)?.to_cols_array()),
                                    "parent" => row[field] = json!(parents[i]),
                                    "geometry" | "attributes" => {
                                        let mut primitives = vec![];
                                        if let Some(mesh) = node["mesh"].as_u64() {
                                            let list =
                                                src.doc["meshes"][mesh as usize]["primitives"]
                                                    .as_array()
                                                    .ok_or_else(|| {
                                                        bad("invalid node mesh reference")
                                                    })?;
                                            for (primitive, p) in list.iter().enumerate() {
                                                let key = Key { node: i, primitive };
                                                if field == "geometry" {
                                                    let g = world_geometry(rev, key)?;
                                                    primitives.push(metrics(&g, key)?);
                                                } else {
                                                    let material = rev
                                                        .changes
                                                        .get(&key)
                                                        .and_then(|c| c.material)
                                                        .map_or_else(
                                                            || p["material"].clone(),
                                                            |v| json!(v),
                                                        );
                                                    primitives.push(json!({"key":key,"material":material,"source_attributes":p["attributes"],"targets":p["targets"],"patched":rev.changes.contains_key(&key)}));
                                                }
                                            }
                                        }
                                        row[field] = Value::Array(primitives);
                                    }
                                    _ => return Err(bad(format!("unknown node field {field}"))),
                                }
                            }
                            rows.push(row);
                        }
                        count
                    }
                    "history" => {
                        rows.extend(s.log.iter().enumerate().skip(start).take(limit).map(
                            |(index, c)| {
                                let mut row =
                                    json!({"index":index,"op":c["op"],"id":c["id"],"key":c["key"]});
                                if let Some(id) = c.get("fillet_id") {
                                    row["fillet_id"] = id.clone();
                                }
                                row
                            },
                        ));
                        s.log.len()
                    }
                    "selections" | "constraints" => {
                        let ids = if section == "selections" {
                            rev.selections
                                .keys()
                                .chain(rev.selectors.keys())
                                .collect::<BTreeSet<_>>()
                        } else {
                            rev.view
                                .constraints
                                .keys()
                                .chain(rev.graphs.keys())
                                .collect()
                        };
                        rows.extend(ids.iter().skip(start).take(limit).map(|name| json!(name)));
                        ids.len()
                    }
                    "materials" | "textures" | "images" | "animations" | "skins" | "scenes"
                    | "meshes" | "cameras" => {
                        let doc = if section == "materials" {
                            rev.native.as_ref().map_or(&src.doc, |p| &p.doc)
                        } else {
                            &src.doc
                        };
                        let list = doc[section].as_array().map_or(&[][..], Vec::as_slice);
                        rows.extend(
                            list.iter()
                                .enumerate()
                                .skip(start)
                                .take(limit)
                                .map(|(index, v)| json!({"index":index,"source":v})),
                        );
                        list.len()
                    }
                    _ => return Err(bad("unknown scene section")),
                };
                if start > total {
                    return Err(bad("cursor past end"));
                }
                let end = start + rows.len();
                Ok(
                    json!({"section":section,"revision":id,"items":rows,"total":total,"cursor":(end<total).then_some(end)}),
                )
            }
            Self::SpatialRelation {
                a,
                b,
                space,
                faces,
                tolerance_mm,
                ground_y_mm,
            } => {
                let rev = &s.current;
                let tolerance = tolerance_mm.unwrap_or(ZERO);
                if tolerance < ZERO {
                    return Err(bad("negative tolerance"));
                }
                let space = space.as_deref().unwrap_or("world");
                let frame = match space {
                    "world" => Affine::IDENTITY,
                    "local" => rev.src()?.world(b.node)?.inverse(),
                    "camera" => {
                        let c = rev.view.camera()?.projection()?;
                        Affine {
                            basis: Matrix3([c.right, c.down, -c.back]),
                            origin: c.origin,
                        }
                        .inverse()
                    }
                    _ => return Err(bad("space must be world, local (B), or camera")),
                };
                let (x, y) = (world_geometry(rev, a)?, world_geometry(rev, b)?);
                let (lo, hi) = bounds(&x)?;
                let (other_lo, other_hi) = bounds(&y)?;
                let delta = (lo + hi - other_lo - other_hi) * MID;
                let angle = faces
                    .map(|[i, j]| {
                        let n = |g: &Geometry, k| {
                            g.faces
                                .get(k)
                                .map(|&f| normal(&g.points, f))
                                .ok_or_else(|| bad("unknown face"))
                        };
                        Ok::<_, Error>(n(&x, i)?.angle_between(n(&y, j)?).to_degrees())
                    })
                    .transpose()?;
                let left = tree(&x)?;
                let right = tree(&y)?;
                let gap = left.separation(&right, Q::MAX);
                let mut inside = 0;
                let mut boundary = 0;
                let containment = if oriented_shell(&y) {
                    let mut total = 0;
                    for p in active(&x) {
                        total += 1;
                        let d = right.signed_distance(p).0;
                        if d.abs() <= tolerance {
                            boundary += 1;
                        } else if d < ZERO {
                            inside += 1;
                        }
                    }
                    json!({"status":"vertex_sample","inside":inside,"boundary":boundary,"samples":total,"fraction":num(inside)/num(total),"condition":"closed oriented edges; self-intersection not excluded; not a volume fraction"})
                } else {
                    json!({"status":"unverified","reason":"open, nonmanifold or inconsistent winding"})
                };
                Ok(
                    json!({"a":a,"b":b,"space":space,"a_minus_b_mm":frame.transform_vector3(delta),"world_aligned_axes":delta.to_array().map(|v|v.abs()<=tolerance),"surface_distance_mm":gap,"within_tolerance":gap<=tolerance,"ground_gap_mm":lo.y-ground_y_mm.unwrap_or(ZERO),"normal_angle_deg":angle,"containment":containment,"tolerance_mm":tolerance}),
                )
            }
            Self::PreviewOperation { command } => {
                s.dispatch(&json!({"op":"preview","command":command}), false)
            }
            Self::EstimateEffect { command } => {
                if !command["op"].as_str().is_some_and(discovery::previewable) {
                    return Err(bad("not previewable"));
                }
                let mut trial = s.trial();
                let patch = |r: &Revision| {
                    r.changes.iter().map(|(key,p)|json!({"key":key,"positions":p.positions.len(),"replacement_faces":p.faces.len(),"added":p.topology.added.len(),"removed":p.topology.removed.len(),"attribute_streams":p.rows.len(),"material":p.material})).collect::<Vec<_>>()
                };
                let effect = trial.preview_effect(&command)?;
                Ok(
                    json!({"committed":false,"before":patch(&s.current),"after":patch(&trial.current),"effect":effect}),
                )
            }
            Self::CompareRevision { name } => s.revision_delta(&name),
            Self::Validate {
                profile,
                geometry_only,
            } => {
                let p = s.current.project()?;
                let cmd = crate::cli::Command::Check {
                    geometry_only,
                    adapter: None,
                    profile: Some(Box::new(crate::quality_profile::Profile::load(&profile)?)),
                };
                if crate::legacy_check(&cmd) {
                    crate::quality_gate::raw_cages(
                        p.doc.as_object().ok_or_else(|| bad("expected project"))?,
                    )?;
                }
                let source = crate::script::expand(&p.path, p.bytes()?)?;
                let scene = crate::scene::Scene::from_source(source, &p.path, &Default::default())?;
                let mut report = crate::execute(scene, p.path, cmd, false)?;
                Ok(report["quality_gate"].take())
            }
        }
    }
}

pub(super) fn world_geometry(rev: &Revision, key: Key) -> Result<Geometry> {
    let src = rev.src()?;
    let mut g = src.geometry(key, &rev.changes)?;
    let world = src.world(key.node)?;
    if world != Affine::IDENTITY {
        for p in &mut g.points {
            *p = world.transform_point3(*p);
        }
    }
    Ok(g)
}
fn active(g: &Geometry) -> impl Iterator<Item = V3> + '_ {
    g.points
        .iter()
        .enumerate()
        .filter_map(|(i, &p)| (!g.removed.contains(&i)).then_some(p))
}
fn bounds(g: &Geometry) -> Result<(V3, V3)> {
    let mut points = active(g);
    let p = points.next().ok_or_else(|| bad("empty geometry"))?;
    Ok(points.fold((p, p), |(lo, hi), v| (lo.min(v), hi.max(v))))
}
pub(super) fn tree(g: &Geometry) -> Result<Solid> {
    if g.faces.is_empty()
        || g.faces
            .iter()
            .any(|&f| normal(&g.points, f).try_normalize().is_none())
    {
        return Err(bad("surface query requires nondegenerate triangles"));
    }
    Ok(Solid::indexed(
        &g.points,
        g.faces.iter().copied().enumerate(),
        ONE,
    ))
}
// Match coincident seam positions without mutating the source vertex slots.
fn oriented_shell(g: &Geometry) -> bool {
    let mut points = BTreeMap::new();
    let mut arcs = BTreeSet::new();
    for f in &g.faces {
        let ids = f.map(|i| {
            let id = points.len();
            *points.entry(g.points[i]).or_insert(id)
        });
        for (a, b) in edges(ids) {
            if a == b || !arcs.insert((a, b)) {
                return false;
            }
        }
    }
    !arcs.is_empty() && arcs.iter().all(|&(a, b)| arcs.contains(&(b, a)))
}
fn metrics(g: &Geometry, key: Key) -> Result<Value> {
    let (lo, hi) = bounds(g)?;
    let origin = (lo + hi) * MID;
    let mut area = ZERO;
    let mut volume = ZERO;
    let mut moment = V3::ZERO;
    let mut degenerate = 0;
    for &f in &g.faces {
        let [a, b, c] = f.map(|i| g.points[i] - origin);
        let twice = normal(&g.points, f).length();
        degenerate += usize::from(twice == ZERO);
        area += twice;
        let v = a.dot(b.cross(c));
        volume += v;
        moment += (a + b + c) * v;
    }
    if !area.is_finite() || !volume.is_finite() || !moment.is_finite() {
        return Err(bad("measurement overflow"));
    }
    let closed = degenerate == 0 && oriented_shell(g);
    let mass = (closed && volume != ZERO).then(|| origin + moment / volume / num(4));
    Ok(
        json!({"key":key,"vertices":g.points.len()-g.removed.len(),"triangles":g.faces.len(),"degenerate":degenerate,"bounds_mm":[lo,hi],"dimensions_mm":hi-lo,"bounds_center_mm":origin,"area_mm2":area*MID,"closed_oriented_edges":closed,"signed_volume_mm3":closed.then(||volume/num(6)),"mass_center_mm":mass,"mass_condition":"uniform density; self-intersection not excluded"}),
    )
}
