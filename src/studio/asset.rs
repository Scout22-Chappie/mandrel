//! Instance-local asset overrides in stable source-slot space.
use super::*;
use glb::{
    Source,
    stream::{Stream, skin_sets},
};

pub(super) const OPS: &[&str] = &["query_asset_capabilities", "asset_edit", "asset_fidelity"];
fn strict_default() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    QueryAssetCapabilities {
        path: Option<PathBuf>,
    },
    AssetEdit {
        key: Key,
        edits: Vec<Edit>,
        #[serde(default = "strict_default")]
        strict: bool,
    },
    AssetFidelity {
        #[serde(default)]
        strict: bool,
        #[serde(default)]
        poses: Vec<glb::Pose>,
    },
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Edit {
    Attribute {
        vertex: usize,
        name: String,
        values: Vec<Q>,
    },
    Uv {
        vertex: usize,
        set: usize,
        uv: [Q; 2],
    },
    Morph {
        vertex: usize,
        target: usize,
        name: String,
        delta: [Q; 3],
    },
    Skin {
        vertex: usize,
        joints: Vec<usize>,
        weights: Vec<Q>,
    },
    Material {
        material: usize,
    },
    RebindSkin {
        skin: usize,
    },
    RecalculateNormals {
        vertices: Vec<usize>,
    },
}
fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value]> {
    match v.get(key) {
        None => Ok(&[]),
        Some(x) => x
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| bad(format!("expected array {key}"))),
    }
}
pub(super) fn keys(src: &Source) -> Result<Vec<Key>> {
    let mut keys = Vec::new();
    for (node, n) in list(&src.doc, "nodes")?.iter().enumerate() {
        if let Some(mesh) = n.get("mesh") {
            let id = mesh.as_u64().ok_or_else(|| bad("invalid node mesh"))? as usize;
            let primitives = list(&src.doc["meshes"][id], "primitives")?;
            if primitives.is_empty() {
                return Err(bad(format!("missing mesh primitives on node {node}")));
            }
            keys.extend((0..primitives.len()).map(|primitive| Key { node, primitive }));
        }
    }
    Ok(keys)
}
// An instance can have a different patch but shares the validated source streams.
// Validate each accessor once without materializing point and triangle vectors.
#[derive(Default)]
pub(super) struct Checked {
    positions: BTreeSet<usize>,
    indices: BTreeSet<(usize, usize)>,
}

impl Checked {
    pub(super) fn inspect(
        &mut self,
        src: &Source,
        key: Key,
        patch: Option<&Patch>,
    ) -> Result<(usize, usize, usize, bool)> {
        let (points, indices) = src.triangle_streams(key)?;
        if !self.positions.contains(&points.id) {
            for i in 0..points.count {
                points.position_mm(i)?;
            }
            self.positions.insert(points.id);
        }
        if let Some(index) = &indices
            && !self.indices.contains(&(index.id, points.count))
        {
            for i in 0..index.count {
                let mut bytes = [0; 4];
                bytes[..index.size].copy_from_slice(index.row(i));
                if u32::from_le_bytes(bytes) as usize >= points.count {
                    return Err(bad(format!("invalid TRIANGLES index at element {i}")));
                }
            }
            self.indices.insert((index.id, points.count));
        }
        let vertices = points.count + patch.map_or(0, |p| p.topology.added.len())
            - patch.map_or(0, |p| p.topology.removed.len());
        let faces = patch.and_then(|p| p.topology.faces.as_deref()).map_or_else(
            || indices.as_ref().map_or(points.count, |s| s.count) / 3,
            Vec::len,
        );
        Ok((points.count, vertices, faces, indices.is_some()))
    }
}
fn capabilities(src: &Source, changes: &Changes) -> Result<Value> {
    let doc = &src.doc;
    let nodes = list(doc, "nodes")?;
    let mut instances = BTreeMap::<u64, Vec<usize>>::new();
    for (i, n) in nodes.iter().enumerate() {
        if let Some(mesh) = n["mesh"].as_u64() {
            instances.entry(mesh).or_default().push(i);
        }
    }
    let mut primitives = Vec::new();
    let mut risks = Vec::new();
    let mut checked = Checked::default();
    let material_slots = list(doc, "materials")?.len();
    for key in keys(src)? {
        let node = &nodes[key.node];
        let mesh = node["mesh"].as_u64().unwrap();
        let p = &doc["meshes"][mesh as usize]["primitives"][key.primitive];
        let patch = changes.get(&key);
        let mut info = json!({"key":key,"mesh":mesh,"instances":instances[&mesh],"skin":node["skin"],"material":patch.and_then(|p|p.material).map_or_else(||p["material"].clone(),|x|json!(x)),"attributes":p["attributes"],"morph_targets":list(p,"targets")?.len(),"local_edit":false,"material_edit":false,"topology_edit":false});
        let result = (|| -> Result<()> {
            let (original, vertices, faces, indexed) = checked.inspect(src, key, patch)?;
            info["vertices"] = json!(vertices);
            info["faces"] = json!(faces);
            info["material_edit"] = json!(material_slots != 0);
            let streams = src.attributes(key, original)?;
            info["vertex_bytes"] = json!(streams.values().map(|s| s.size).sum::<usize>());
            let sets = skin_sets(&streams)?;
            info["skin_sets"] = json!(sets.len());
            info["local_edit"] = json!(true);
            info["topology_edit"] = json!(indexed);
            if !indexed {
                risks.push(json!({"key":key,"reason":"topology requires indices"}));
            }
            for (path, a) in streams {
                let name = path.rsplit('/').next().unwrap();
                if name.starts_with('_') {
                    risks.push(json!({"key":key,"binding":path,"reason":"opaque: nearest corner on insertion"}));
                } else if !matches!(name, "POSITION" | "NORMAL" | "TANGENT")
                    && !["TEXCOORD_", "COLOR_", "WEIGHTS_", "JOINTS_"]
                        .iter()
                        .any(|x| name.starts_with(*x))
                {
                    info["topology_edit"] = json!(false);
                    risks.push(json!({"key":key,"binding":path,"reason":"unsupported transfer"}));
                }
                if a.normalized {
                    risks.push(json!({"key":key,"binding":path,"reason":"normalized integer quantization"}));
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            risks.push(json!({"key":key,"reason":e.message}));
        }
        primitives.push(info);
    }
    let bones=list(doc,"skins")?.iter().enumerate().map(|(id,s)|json!({"skin":id,"joints":s["joints"],"skeleton":s["skeleton"],"inverse_bind_matrices":s["inverseBindMatrices"]})).collect::<Vec<_>>();
    let clips = list(doc, "animations")?
        .iter()
        .enumerate()
        .map(|(id, a)| json!({"animation":id,"name":a["name"],"channels":a["channels"]}))
        .collect::<Vec<_>>();
    let mut report = json!({"read":true,"save":"mgb","lossless_export":{"mgb":"source streams preserved; changed bindings appended","glb_gltf":"binary32 rounding possible","static":"skin, animation, morph and material losses possible"},"local_edit":primitives.iter().any(|v|v["local_edit"]==true),"topology_edit":primitives.iter().any(|v|v["topology_edit"]==true),"material_edit":primitives.iter().any(|v|v["material_edit"]==true),"material_slots":material_slots,"extensions_required":doc["extensionsRequired"],"instance_policy":"copy_on_write; apply_shared explicitly",
        "has_skin":!bones.is_empty(),"has_animation":!clips.is_empty(),"has_morph":primitives.iter().any(|v|v["morph_targets"]!=0),
        "has_shared_mesh":instances.values().any(|v|v.len()>1),"nodes":nodes.len(),"meshes":instances.len(),"source_bytes":src.bytes.len()});
    report["primitives"] = Value::Array(primitives);
    report["bones"] = Value::Array(bones);
    report["animations"] = Value::Array(clips);
    report["risks"] = Value::Array(risks);
    Ok(report)
}

// A texture may override its coordinate set via KHR_texture_transform.
// Validate the slot in the target primitive, not in its previous owner.
fn check_material(doc: &Value, attrs: &Value, material: usize) -> Result<()> {
    fn visit(doc: &Value, attrs: &Value, object: &Value) -> Result<()> {
        if let Some(map) = object.as_object() {
            for (key, v) in map {
                if key == "extras" {
                    continue;
                }
                if key.ends_with("Texture") {
                    let index = v["index"]
                        .as_u64()
                        .ok_or_else(|| bad(format!("missing texture index for {key}")))?;
                    let set = v
                        .pointer("/extensions/KHR_texture_transform/texCoord")
                        .or_else(|| v.get("texCoord"))
                        .map_or(Some(0), Value::as_u64)
                        .ok_or_else(|| bad(format!("invalid texCoord for {key}")))?;
                    if !doc["textures"][index as usize].is_object()
                        || attrs.get(format!("TEXCOORD_{set}")).is_none()
                    {
                        return Err(bad(format!(
                            "{key} requires texture {index} and TEXCOORD_{set}"
                        )));
                    }
                } else {
                    visit(doc, attrs, v)?;
                }
            }
        }
        Ok(())
    }
    visit(doc, attrs, &doc["materials"][material])
}
struct Rows<'a> {
    streams: BTreeMap<String, Stream<'a>>,
    g: &'a Geometry,
    region: Option<&'a Region>,
    patch: &'a mut Patch,
    touched: BTreeSet<(String, usize)>,
}
impl Rows<'_> {
    fn put(&mut self, path: String, id: usize, data: &[Q], rounded: bool) -> Result<()> {
        if id >= self.g.points.len()
            || self.g.removed.contains(&id)
            || self.region.is_some_and(|r| !r.free.contains(&id))
        {
            return Err(bad(format!("absent or locked vertex {id}")));
        }
        if !self.touched.insert((path.clone(), id)) {
            return Err(bad(format!("duplicate edit of {path} vertex {id}")));
        }
        let a = self
            .streams
            .get(&path)
            .ok_or_else(|| bad(format!("missing {path}")))?;
        if data.len() != a.components || data.iter().any(|x| !x.is_finite()) {
            return Err(bad(format!("invalid components for {path}")));
        }
        if !a.is_continuous() {
            let max = match a.kind {
                5121 => num(255),
                5123 => num(65535),
                _ => return Err(bad("unsupported attribute encoding")),
            };
            if data.iter().any(|&x| {
                x < ZERO
                    || if a.normalized {
                        x > ONE
                    } else {
                        x > max || x.round() != x
                    }
            }) {
                return Err(bad(format!("value outside encoding range for {path}")));
            }
        }
        let bytes = a.pack(data);
        if rounded || a.values(&bytes)? != data {
            self.patch
                .topology
                .rounded
                .entry(path.clone())
                .or_default()
                .insert(id);
        } else if let Some(ids) = self.patch.topology.rounded.get_mut(&path) {
            ids.remove(&id);
        }
        self.patch.rows.entry(path).or_default().insert(id, bytes);
        Ok(())
    }
    fn attr(&mut self, vertex: usize, name: String, data: &[Q]) -> Result<()> {
        let path = format!("/attributes/{name}");
        let s = self
            .streams
            .get(&path)
            .ok_or_else(|| bad(format!("missing {name}")))?;
        let valid = match name.as_str() {
            "NORMAL" | "TANGENT" => {
                s.is_continuous()
                    && data.len() == if name == "NORMAL" { 3 } else { 4 }
                    && data.get(3).is_none_or(|w| w.abs() == ONE)
                    && (V3::from_slice(data).length_squared() - ONE).abs() <= ONE / num(1000000)
            }
            _ if name.starts_with("COLOR_") => {
                matches!(data.len(), 3 | 4)
                    && (s.is_continuous() || s.normalized)
                    && data.iter().all(|x| (ZERO..=ONE).contains(x))
            }
            _ if name.starts_with("TEXCOORD_") => {
                data.len() == 2 && (s.is_continuous() || s.normalized)
            }
            _ => name.starts_with('_'),
        };
        if !valid {
            return Err(bad(format!(
                "invalid {name}; use dedicated position, morph and skin commands"
            )));
        }
        self.put(path, vertex, data, false)
    }
    fn skin(
        &mut self,
        id: usize,
        mut joints: Vec<usize>,
        mut weights: Vec<Q>,
        palette: usize,
    ) -> Result<()> {
        let slots = 4 * skin_sets(&self.streams)?.len();
        if joints.is_empty()
            || joints.len() > slots
            || joints.len() != weights.len()
            || joints.iter().any(|&j| j >= palette)
            || joints.iter().collect::<BTreeSet<_>>().len() != joints.len()
            || weights.iter().any(|&w| w <= ZERO || w > ONE)
            || (weights.iter().copied().sum::<Q>() - ONE).abs() > ONE / num(10000000000u128)
        {
            return Err(bad(
                "expected distinct in-palette joints, positive weights summing to one within skin capacity",
            ));
        }
        joints.resize(slots, 0);
        weights.resize(slots, ZERO);
        let mut cumulative = ZERO;
        let mut previous = ZERO;
        for k in 0..slots / 4 {
            let start = 4 * k;
            let path = format!("/attributes/WEIGHTS_{k}");
            let a = &self.streams[&path];
            let mut w: [Q; 4] = weights[start..start + 4].try_into().unwrap();
            if a.normalized {
                let scale = if a.kind == 5121 { num(255) } else { num(65535) };
                for x in &mut w {
                    cumulative += *x;
                    let next = (cumulative * scale).round();
                    if *x > ZERO && next == previous {
                        return Err(bad("skin influence would round to zero"));
                    }
                    *x = (next - previous) / scale;
                    previous = next;
                }
            }
            self.put(path, id, &w, w != weights[start..start + 4])?;
            self.put(
                format!("/attributes/JOINTS_{k}"),
                id,
                &std::array::from_fn::<_, 4, _>(|j| num(joints[start + j])),
                false,
            )?;
        }
        Ok(())
    }
}
fn edit(session: &mut Session, key: Key, edits: Vec<Edit>, strict: bool) -> Result<Value> {
    if edits.is_empty() {
        return Err(bad("empty asset edits"));
    }
    let rev = &session.current;
    let source = rev.src()?;
    let (mesh, primitive) = source.binding(key)?;
    let mut rebound = None;
    for e in &edits {
        if let Edit::RebindSkin { skin } = e
            && (rebound.replace(*skin).is_some()
                || list(&source.doc["skins"][*skin], "joints")?.is_empty()
                || source.doc["nodes"][key.node]["skin"] == *skin)
        {
            return Err(bad("expected one different existing skin"));
        }
    }
    let replacement = if let Some(skin) = rebound {
        let mut doc = source.doc.clone();
        doc["nodes"][key.node]["skin"] = json!(skin);
        Some(Arc::new(source.with_doc(&doc)?))
    } else {
        None
    };
    let src = replacement.as_deref().unwrap_or(source);
    let g = src.geometry(key, &rev.changes)?;
    let mut patch = rev.changes.get(&key).cloned().unwrap_or_default();
    let streams = src.attributes(key, g.points.len() - patch.topology.added.len())?;
    let mut rows = Rows {
        streams,
        g: &g,
        region: rev.region.as_ref().filter(|r| r.key == key),
        patch: &mut patch,
        touched: BTreeSet::new(),
    };
    let mut material = None;
    for e in edits {
        match e {
            Edit::RebindSkin { .. } => {}
            Edit::Material { material: m } => {
                if material.replace(m).is_some() || !src.doc["materials"][m].is_object() {
                    return Err(bad("expected one valid material index"));
                }
                check_material(&src.doc, &primitive["attributes"], m)?;
                rows.patch.material = Some(m);
            }
            Edit::Attribute {
                vertex,
                name,
                values,
            } => rows.attr(vertex, name, &values)?,
            Edit::Uv { vertex, set, uv } => rows.attr(vertex, format!("TEXCOORD_{set}"), &uv)?,
            Edit::Morph {
                vertex,
                target,
                name,
                delta,
            } => {
                let path = format!("/targets/{target}/{name}");
                if !matches!(name.as_str(), "POSITION" | "NORMAL" | "TANGENT")
                    || !rows.streams.get(&path).is_some_and(Stream::is_continuous)
                {
                    return Err(bad("expected existing continuous morph delta"));
                }
                rows.put(path, vertex, &delta, false)?;
            }
            Edit::Skin {
                vertex,
                joints,
                weights,
            } => {
                let skin = src.doc["nodes"][key.node]["skin"]
                    .as_u64()
                    .ok_or_else(|| bad("node is not skinned"))?;
                rows.skin(
                    vertex,
                    joints,
                    weights,
                    list(&src.doc["skins"][skin as usize], "joints")?.len(),
                )?;
            }
            Edit::RecalculateNormals { vertices } => {
                if vertices.is_empty() {
                    return Err(bad("empty normals selection"));
                }
                let mut sums = BTreeMap::new();
                for &i in &vertices {
                    sums.insert(i, V3::ZERO);
                }
                for &f in &g.faces {
                    let n = normal(&g.points, f);
                    for i in f {
                        if let Some(sum) = sums.get_mut(&i) {
                            *sum += n;
                        }
                    }
                }
                for id in vertices {
                    let n = sums[&id]
                        .try_normalize()
                        .ok_or_else(|| bad("undefined vertex normal"))?;
                    rows.attr(id, "NORMAL".to_owned(), &n.to_array())?;
                }
            }
        }
    }
    let changed = rows
        .touched
        .iter()
        .filter(|(path, i)| {
            let s = &rows.streams[path];
            s.edited(*i, path, &rows.patch.topology.added, rev.changes.get(&key))
                != rows.patch.rows[path][i].as_slice()
        })
        .count();
    if changed == 0
        && rebound.is_none()
        && material.is_none_or(|m| {
            rev.changes
                .get(&key)
                .and_then(|p| p.material)
                .map_or(primitive["material"] == m, |old| old == m)
        })
    {
        return Err(bad("no representable change"));
    }
    if strict
        && rows.touched.iter().any(|(p, i)| {
            rows.patch
                .topology
                .rounded
                .get(p)
                .is_some_and(|s| s.contains(i))
        })
    {
        return Err(bad(
            "strict asset edit: normalized attribute rounding required",
        ));
    }
    let affected = if rebound.is_some() {
        list(&src.doc["meshes"][mesh], "primitives")?.len()
    } else {
        1
    };
    let rev = session.revise();
    if let Some(source) = replacement {
        rev.source = Some(source);
    }
    rev.changes.insert(key, patch);
    let src = rev.src()?;
    let poses = glb::Pose::samples(src)?;
    for pose in &poses {
        for i in 0..affected {
            pose.evaluate(
                src,
                &rev.changes,
                if rebound.is_some() {
                    Key {
                        node: key.node,
                        primitive: i,
                    }
                } else {
                    key
                },
            )?;
        }
    }
    Ok(
        json!({"key":key,"changed_rows":changed,"material":material,"node_skin":rebound,"affected_primitives":affected,"poses_checked":poses,"rounded":rev.changes[&key].topology.rounded,"strict":strict}),
    )
}

fn check_binding(
    src: &Source,
    packed: &Source,
    changes: &Changes,
    key: Key,
    poses: &[glb::Pose],
) -> Result<Value> {
    let g = src.geometry(key, changes)?;
    let empty = Patch::default();
    let patch = changes.get(&key).unwrap_or(&empty);
    let top = &patch.topology;
    let count = g.points.len() - top.added.len();
    let moved = top.remap(g.points.len());
    let output = |i: usize| moved.get(&i).copied().unwrap_or(i);
    let streams = src.attributes(key, count)?;
    let dest = packed.attributes(key, g.points.len() - top.removed.len())?;
    let (mesh, p) = src.binding(key)?;
    let (new_mesh, new_p) = packed.binding(key)?;
    let material = patch
        .material
        .map_or_else(|| p["material"].clone(), |m| json!(m));
    if new_p["material"] != material || streams.len() != dest.len() {
        return Err(bad("material or stream count changed in encoding"));
    }
    let mut levels = BTreeMap::new();
    let mut approximate = Vec::new();
    let mut provenance = Vec::new();
    let mut interpolated = false;
    for (n, v) in top.added.iter().enumerate() {
        let slot = count + n;
        let active = !top.removed.contains(&slot);
        interpolated |= active && !v.bary.to_array().contains(&ONE);
        provenance.push(json!({"slot":slot,"output":active.then(||output(slot)),"source":v.source,"barycentric":v.bary}));
    }
    for (path, s) in &streams {
        let t = dest
            .get(path)
            .ok_or_else(|| bad(format!("lost stream {path}")))?;
        if (s.kind, s.components, s.normalized) != (t.kind, t.components, t.normalized) {
            return Err(bad(format!("stream layout changed for {path}")));
        }
        for i in 0..g.points.len() {
            if top.removed.contains(&i) {
                continue;
            }
            if path == "/attributes/POSITION" && (i >= count || patch.positions.contains_key(&i)) {
                continue;
            }
            if s.edited(i, path, &top.added, Some(patch)) != t.row(output(i)) {
                return Err(bad(format!("lost {path} row {i}")));
            }
        }
        let rounded = top
            .rounded
            .get(path)
            .is_some_and(|rows| rows.iter().any(|id| !top.removed.contains(id)));
        let level =
            if rounded || interpolated && (path.starts_with("/attributes/_") || s.normalized) {
                approximate.push(path);
                "approximate"
            } else if interpolated {
                "reconstructed"
            } else if patch.rows.contains_key(path)
                || path == "/attributes/POSITION" && !patch.positions.is_empty()
            {
                "exact"
            } else {
                "preserved"
            };
        levels.insert(path, level);
    }
    let mut max_error = ZERO;
    for pose in poses {
        let live = pose.evaluate(src, changes, key)?;
        let saved = pose.evaluate(packed, &Changes::new(), key)?;
        if live.faces.len() != saved.faces.len()
            || live
                .faces
                .iter()
                .zip(&saved.faces)
                .any(|(before, after)| before.map(output) != *after)
        {
            return Err(bad("index mapping mismatch"));
        }
        for (i, p) in live.points.iter().enumerate() {
            if !live.removed.contains(&i) {
                max_error = max_error.max(p.distance(saved.points[output(i)]));
            }
        }
    }
    let old_removed = top.removed.range(..count).count();
    let level = if old_removed > 0 {
        "lost"
    } else if !approximate.is_empty() || max_error != ZERO {
        "approximate"
    } else if interpolated {
        "reconstructed"
    } else if changes.contains_key(&key) {
        "exact"
    } else {
        "preserved"
    };
    Ok(
        json!({"key":key,"level":level,"mesh":mesh,"output_mesh":new_mesh,"material":material,"streams":levels,"skin":src.doc["nodes"][key.node]["skin"],"old_to_new":{"unchanged_elsewhere":true,"moved":moved,"removed":top.removed},"added":provenance,"approximate":approximate,"lost_source_vertices":old_removed,"max_pose_error_mm":max_error,"strict_ok":old_removed==0 && approximate.is_empty() && max_error==ZERO}),
    )
}
fn fidelity(rev: &Revision, strict: bool, mut poses: Vec<glb::Pose>) -> Result<Value> {
    let src = rev.src()?;
    let (bytes, report) = src.encode(&rev.changes)?;
    let packed = Source::decode(bytes)?;
    let mut samples = glb::Pose::samples(src)?;
    samples.append(&mut poses);
    let mut bindings = Vec::new();
    let mut ok = true;
    for key in keys(src)? {
        let item = match check_binding(src, &packed, &rev.changes, key, &samples) {
            Ok(item) => item,
            Err(e) => json!({"key":key,"level":"unsupported","reason":e.message,"strict_ok":false}),
        };
        ok &= item["strict_ok"] == true;
        bindings.push(item);
    }
    if bindings.is_empty() {
        return Err(bad("no mesh bindings to verify"));
    }
    let out = json!({"scope":"current_revision_to_mgb","poses":samples,"bindings":bindings,"byte_identical":report["byte_identical"],"strict_ok":ok});
    if strict && !ok {
        return Err(bad("strict asset fidelity failed").details(out));
    }
    Ok(out)
}
fn native_capabilities(scene: &crate::scene::Scene) -> Value {
    let editable = scene.rig.is_none() && scene.motion.is_none();
    let parts = scene
        .parts
        .iter()
        .map(|part| {
            json!({
                "id":part.id,"material":scene.materials[part.material].id,
                "vertices":part.mesh.positions.len(),"faces":part.mesh.triangles.len(),
                "morph_targets":scene.morphs.get(&part.id).map_or(0,Vec::len)
            })
        })
        .collect::<Vec<_>>();
    json!({"read":true,"save":"json","native_open":editable,"local_edit":editable,
        "topology_edit":editable,"material_edit":true,"has_skin":scene.rig.is_some(),
        "has_animation":scene.motion.is_some()||scene.rig.is_some(),"has_morph":!scene.morphs.is_empty(),
        "parts":parts,"material_slots":scene.materials.len(),
        "lossless_export":{"json":"retain project and relative resources","mgb":"evaluated scene, no construction history"},
        "risks":if editable {Vec::new()} else {vec!["native_open requires static geometry; export MGB before editing animated streams"]}})
}

impl Op {
    pub(super) fn run(self, session: &mut Session) -> Result<Value> {
        match self {
            Self::QueryAssetCapabilities { path: Some(path) } => {
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    return Ok(native_capabilities(&crate::scene::Scene::load(
                        &path,
                        &Default::default(),
                    )?));
                }
                capabilities(&Source::open(&path)?, &Changes::new())
            }
            Self::QueryAssetCapabilities { path: None } => {
                if session.current.native.is_some() {
                    let p = session.current.project()?;
                    let source = crate::script::expand(&p.path, p.bytes()?)?;
                    return Ok(native_capabilities(&crate::scene::Scene::incremental(
                        source, &p.path,
                    )?));
                }
                capabilities(session.current.src()?, &session.current.changes)
            }
            Self::AssetEdit { key, edits, strict } => edit(session, key, edits, strict),
            Self::AssetFidelity { strict, poses } => fidelity(&session.current, strict, poses),
        }
    }
}
pub(super) fn describe(name: &str) -> Value {
    let (description, example) = match name {
        "query_asset_capabilities" => (
            "查询当前资产或独立文件的实例、可编辑性、骨骼、动画及导出风险",
            json!({"op":name}),
        ),
        "asset_edit" => (
            "按实例编辑现有属性、UV、法线、蒙皮、形态目标或材质槽；默认禁止量化误差",
            json!({"op":name,"key":{"node":0,"primitive":0},"edits":[{"kind":"uv","set":0,"vertex":1,"uv":[1,0]}]}),
        ),
        "asset_fidelity" => (
            "回读当前 MGB 编码，检查属性、索引映射、绑定姿态和动画采样，严格模式阻止损失",
            json!({"op":name,"strict":true}),
        ),
        _ => unreachable!(),
    };
    json!({"description":description,"example":example,"changes_topology":false,"undoable":name=="asset_edit"})
}
