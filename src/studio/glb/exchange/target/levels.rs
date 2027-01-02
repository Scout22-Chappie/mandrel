//! One GLB, one animation library. A scene selects roots, not a separate node
//! namespace: the original nodes must remain addressable even at a distant LOD.
use super::*;

const MAX_LEVELS: usize = 64;
const MAX_NODES: usize = 65536;

fn scene_index(v: &Value, count: usize) -> Result<usize> {
    v.as_u64()
        .filter(|&n| n < count as u64)
        .map(|n| n as usize)
        .ok_or_else(|| error(format!("scene index {v} outside 0..{count}")))
}

fn base_scene(doc: &Value, meta: &Value) -> Result<usize> {
    let count = list(doc, "scenes")?.len();
    let default = doc.get("scene").map_or(Ok(0), |v| scene_index(v, count))?;
    // A source without scenes has one implicit scene of all parentless nodes.
    meta.get("scene")
        .map_or(Ok(default), |v| scene_index(v, count.max(1)))
}

fn check_levels(base: usize, count: usize, levels: &[Value]) -> Result<()> {
    if levels.len() > MAX_LEVELS {
        return Err(error("at most 64 LOD scenes are allowed"));
    }
    let mut scenes = BTreeSet::from([base]);
    let mut last = 0;
    for (i, level) in levels.iter().enumerate() {
        object(level, "LOD", &["scene", "distance"])?;
        let id = scene_index(&level["scene"], count)?;
        if !scenes.insert(id) {
            return Err(error(format!("LOD {i} repeats scene {id}")));
        }
        let v = &level["distance"];
        if !v.is_number() {
            return Err(error(format!("LOD {i} needs a numeric distance in metres")));
        }
        let distance = Q::deserialize(v).map_err(|e| error(format!("LOD {i} distance: {e}")))?;
        if distance <= ZERO {
            return Err(error(format!("LOD {i} distance must be positive")));
        }
        // The runtime parses JSON through binary64 before narrowing. Preserve
        // that rounding at binary32 midpoints. Every positive Q is normal in
        // binary64, and positive IEEE encodings compare as unsigned integers.
        let wide = distance.bits(52, 1023);
        let significand = (wide & ((1 << 52) - 1)) | (1 << 52);
        let parsed = Q::from_bits(false, (wide >> 52) as i32 - 1075, significand);
        let bits = parsed.bits(23, 127);
        if !parsed.is_finite() || bits <= last {
            return Err(error(format!(
                "LOD {i} distance must be positive and strictly increasing in binary32"
            )));
        }
        last = bits;
    }
    Ok(())
}

pub(super) fn validate(src: &Source, meta: &Value) -> Result<()> {
    let doc = &src.doc;
    let base = base_scene(doc, meta)?;
    let scenes = list(doc, "scenes")?;
    check_levels(base, scenes.len().max(1), list(meta, "lods")?)?;
    let nodes = array(&doc["nodes"])?;
    if nodes.len() > MAX_NODES {
        return Err(error("StrataWeave supports at most 65536 nodes"));
    }
    let parents = Source::parent_index(nodes)?;
    for (i, scene) in scenes.iter().enumerate() {
        if !scene.is_object() {
            return Err(error(format!("expected scene object at index {i}")));
        }
        let mut seen = BTreeSet::new();
        for root in list(scene, "nodes")? {
            let id = number(root, "root node")?;
            if parents[id].is_some() || !seen.insert(id) {
                return Err(error(format!(
                    "scene {i}: invalid or repeated root node {id}"
                )));
            }
        }
    }
    Ok(())
}

// Both inputs are emitted by scene::export_buffers. Use its packed GLB views
// directly: no need to widen a second copy of every level to Q or decode its
// images. Keep the canonical layout (one view per accessor, then images).
fn packed(bytes: &[u8]) -> Result<(Value, &[u8])> {
    let end = 20 + word(bytes, 12)?;
    Ok((
        serde_json::from_slice(&bytes[20..end]).map_err(error)?,
        &bytes[end + 8..],
    ))
}

fn copy_view(doc: &mut Value, bin: &mut Vec<u8>, mut view: Value, data: &[u8]) -> Result<usize> {
    let bytes = slice(data, offset(&view)?, field(&view, "byteLength")?)?;
    let start = bin.len().next_multiple_of(4);
    bin.resize(start, 0);
    view["byteOffset"] = json!(start);
    bin.extend_from_slice(bytes);
    Ok(push(&mut doc["bufferViews"], view))
}

fn vertices(doc: &Value, primitive: &Value) -> Result<usize> {
    let id = field(&primitive["attributes"], "POSITION")?;
    field(&doc["accessors"][id], "count")
}

fn merge_meshes(
    doc: &mut Value,
    bin: &mut Vec<u8>,
    bytes: &[u8],
    meshes: &mut BTreeMap<usize, usize>,
) -> Result<BTreeSet<usize>> {
    let (mut level, data) = packed(bytes)?;
    let mut incoming = take_list(&mut level, "meshes")?;
    let mut accessors = vec![None; list(&level, "accessors")?.len()];
    let mut changed = BTreeSet::new();
    let mut shared = Vec::new();
    for (&original, current) in meshes {
        let mesh = &mut incoming[original];
        let primitives = mesh["primitives"].as_array_mut().unwrap();
        shared.clear();
        for (i, primitive) in primitives.iter_mut().enumerate() {
            // The progressive reducer only removes rows (including welds of
            // triangle soup). With no row removed, reuse the last primitive,
            // even if standalone export picked another index component width.
            let previous = &doc["meshes"][*current]["primitives"][i];
            // A preceding material variant may already have moved the
            // shared POSITION accessor into the destination document.
            let position = field(&primitive["attributes"], "POSITION")?;
            let incoming_count = match accessors[position] {
                Some(mapped) => field(&doc["accessors"][mapped], "count")?,
                None => field(&level["accessors"][position], "count")?,
            };
            if vertices(doc, previous)? == incoming_count {
                shared.push(i);
                continue;
            }
            let mut import = |v: &mut Value| -> Result<()> {
                let id = number(v, "LOD accessor")?;
                let next = if let Some(index) = accessors[id] {
                    index
                } else {
                    let mut a = level["accessors"][id].take();
                    let view = level["bufferViews"][field(&a, "bufferView")?].take();
                    a["bufferView"] = json!(copy_view(doc, bin, view, data)?);
                    let index = push(&mut doc["accessors"], a);
                    accessors[id] = Some(index);
                    index
                };
                *v = json!(next);
                Ok(())
            };
            import(&mut primitive["indices"])?;
            for v in primitive["attributes"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                import(v)?;
            }
            if let Some(targets) = primitive.get_mut("targets") {
                for target in targets.as_array_mut().unwrap() {
                    for v in target.as_object_mut().unwrap().values_mut() {
                        import(v)?;
                    }
                }
            }
        }
        if shared.len() != primitives.len() {
            for &i in &shared {
                primitives[i] = doc["meshes"][*current]["primitives"][i].clone();
            }
            *current = push(&mut doc["meshes"], mesh.take());
            changed.insert(original);
        }
    }
    Ok(changed)
}

// A node can be a root in several scenes, but cannot acquire two parents.
// Copy whole changed trees. A copied joint also changes its skin, and hence
// every tree using that skin. Independent trees and rigs remain shared.
struct Layout {
    group: Vec<Option<usize>>,
    dependents: Vec<Vec<usize>>,
    nodes: Vec<usize>,
    skins: Vec<usize>,
    meshes: BTreeMap<usize, usize>,
}

impl Layout {
    fn new(doc: &Value, base: usize) -> Result<Self> {
        let nodes = array(&doc["nodes"])?;
        let skins = list(doc, "skins")?;
        let roots = list(&doc["scenes"][base], "nodes")?;
        let mut group = vec![None; nodes.len()];
        // Groups 0..skins.len() are skins; the remaining groups are trees.
        let mut dependents = vec![Vec::new(); skins.len() + roots.len()];
        let mut meshes = BTreeMap::new();
        let mut pending = Vec::new();
        for (i, root) in roots.iter().enumerate() {
            let tree = skins.len() + i;
            pending.push(number(root, "root")?);
            while let Some(id) = pending.pop() {
                if group[id].replace(tree).is_some() {
                    return Err(error(format!("scene {base} repeats node {id}")));
                }
                let node = &nodes[id];
                if let Some(mesh) = node.get("mesh") {
                    let m = number(mesh, "mesh")?;
                    meshes.insert(m, m);
                }
                if let Some(skin) = node.get("skin") {
                    dependents[number(skin, "skin")?].push(tree);
                }
                for child in list(node, "children")? {
                    pending.push(number(child, "child")?);
                }
            }
        }
        if meshes.is_empty() {
            return Err(error(format!("LOD base scene {base} has no mesh nodes")));
        }
        for (id, skin) in skins.iter().enumerate() {
            if dependents[id].is_empty() {
                continue;
            }
            for joint in list(skin, "joints")?.iter().chain(skin.get("skeleton")) {
                let tree = group[number(joint, "joint")?].ok_or_else(|| {
                    error(format!(
                        "skin {id} references node {joint} outside scene {base}"
                    ))
                })?;
                dependents[tree].push(id);
            }
        }
        Ok(Self {
            group,
            dependents,
            nodes: (0..nodes.len()).collect(),
            skins: (0..skins.len()).collect(),
            meshes,
        })
    }

    fn fork(&mut self, src: &Value, doc: &mut Value, changed: &BTreeSet<usize>) -> Result<()> {
        let nodes = array(&src["nodes"])?;
        let mut dirty = vec![false; self.dependents.len()];
        let mut pending = Vec::new();
        for (id, node) in nodes.iter().enumerate() {
            if let Some(tree) = self.group[id]
                && let Some(mesh) = node.get("mesh")
                && changed.contains(&number(mesh, "mesh")?)
            {
                pending.push(tree);
            }
        }
        while let Some(group) = pending.pop() {
            if !dirty[group] {
                dirty[group] = true;
                pending.extend_from_slice(&self.dependents[group]);
            }
        }
        // Assign all node IDs before fixing forward references in the rig.
        let first = array(&doc["nodes"])?.len();
        let mut next = first;
        for (id, group) in self.group.iter().enumerate() {
            if group.is_some_and(|tree| dirty[tree]) {
                self.nodes[id] = next;
                next += 1;
            }
        }
        if next > MAX_NODES {
            return Err(error(format!(
                "LOD requires {next} nodes; StrataWeave limit is {MAX_NODES}"
            )));
        }
        for (id, &changed) in dirty[..self.skins.len()].iter().enumerate() {
            if changed {
                let mut skin = src["skins"][id].clone();
                if let Some(root) = skin.get_mut("skeleton") {
                    *root = json!(self.nodes[number(root, "skeleton")?]);
                }
                self.remap_nodes(&mut skin, "joints")?;
                self.skins[id] = push(&mut doc["skins"], skin);
            }
        }
        for (id, node) in nodes.iter().enumerate() {
            if self.nodes[id] < first {
                continue;
            }
            let mut node = node.clone();
            self.remap_nodes(&mut node, "children")?;
            if let Some(v) = node.get_mut("mesh") {
                *v = json!(self.meshes[&number(v, "mesh")?]);
            }
            if let Some(v) = node.get_mut("skin") {
                *v = json!(self.skins[number(v, "skin")?]);
            }
            push(&mut doc["nodes"], node);
        }
        // Reuse the exact same animation samplers, including weight curves.
        for (id, animation) in list(src, "animations")?.iter().enumerate() {
            for channel in array(&animation["channels"])? {
                let target = self.nodes[field(&channel["target"], "node")?];
                if target >= first {
                    let mut channel = channel.clone();
                    channel["target"]["node"] = json!(target);
                    push(&mut doc["animations"][id]["channels"], channel);
                }
            }
        }
        Ok(())
    }

    fn remap_nodes(&self, v: &mut Value, key: &str) -> Result<()> {
        if let Some(ids) = v.get_mut(key) {
            for id in ids.as_array_mut().unwrap() {
                *id = json!(self.nodes[number(id, key)?]);
            }
        }
        Ok(())
    }
}

pub(super) fn append(
    src: &Source,
    path: &Path,
    options: &Value,
    meta: &mut Value,
    pkg: &mut Package,
) -> Result<Vec<u8>> {
    let base = base_scene(&src.doc, meta)?;
    let first = list(&src.doc, "scenes")?.len().max(1);
    let mut plan = options.clone();
    let items = if plan.get("levels").is_some() {
        plan["levels"]
            .as_array_mut()
            .ok_or_else(|| error("expected LOD levels array"))?
            .as_mut_slice()
    } else {
        std::slice::from_mut(&mut plan)
    };
    let mut refs = Vec::with_capacity(items.len());
    for (i, item) in items.iter_mut().enumerate() {
        let distance = item
            .as_object_mut()
            .and_then(|v| v.remove("distance"))
            .ok_or_else(|| error(format!("LOD {i} requires an explicit distance in metres")))?;
        refs.push(json!({"distance":distance,"scene":first+i}));
    }
    check_levels(base, first + refs.len(), &refs)?;
    let (mut doc, data) = packed(&pkg.files.last().unwrap().1)?;
    if list(&doc, "scenes")?.is_empty() {
        let parents = Source::parent_index(array(&doc["nodes"])?)?;
        let roots = parents
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.is_none().then_some(i))
            .collect::<Vec<_>>();
        doc["scenes"] = json!([{"nodes":roots}]);
    }
    let mut layout = Layout::new(&doc, base)?;
    let mut generated = lod::generate(src, &plan, path)?;
    let count = array(&doc["accessors"])?.len();
    let images = doc["bufferViews"].as_array_mut().unwrap().split_off(count);
    let last = &doc["bufferViews"][count - 1];
    let mut bin = data[..offset(last)? + field(last, "byteLength")?].to_vec();
    let mut reports = take_list(&mut generated.report, "lods")?;
    for (((_, bytes), report), reference) in
        generated.files.into_iter().zip(&mut reports).zip(&refs)
    {
        let start = bin.len();
        let changed = merge_meshes(&mut doc, &mut bin, &bytes, &mut layout.meshes)?;
        if !changed.is_empty() {
            layout.fork(&src.doc, &mut doc, &changed)?;
        }
        let mut scene = doc["scenes"][base].clone();
        layout.remap_nodes(&mut scene, "nodes")?;
        let scene = push(&mut doc["scenes"], scene);
        for k in ["path", "output", "resources", "bytes"] {
            remove(report, k);
        }
        report["scene"] = json!(scene);
        report["distance"] = reference["distance"].clone();
        report["added_buffer_bytes"] = json!(bin.len() - start);
    }
    for (i, view) in images.into_iter().enumerate() {
        let id = copy_view(&mut doc, &mut bin, view, data)?;
        doc["images"][i]["bufferView"] = json!(id);
    }
    for (id, reason) in list(&generated.report, "loss_ids")?
        .iter()
        .zip(list(&generated.report, "losses")?)
    {
        pkg.loss(id.as_str().unwrap(), reason.as_str().unwrap());
    }
    meta["lods"] = Value::Array(refs);
    pkg.report["lods"] = Value::Array(reports);
    scene::container(doc, bin, false)
}
