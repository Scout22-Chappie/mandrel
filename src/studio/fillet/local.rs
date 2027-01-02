//! A bounded editing window. All triangles meeting the permitted movement
//! box participate in contact tests, even when disconnected from the selection.
//! Only the compact, immutable input is cached; candidate state is never shared.
use super::*;
use std::sync::Weak;

#[cfg(test)]
mod tests;

const MAX_FACES: usize = 65_536;
const MAX_VERTICES: usize = 3 * MAX_FACES;

type Tri = [usize; 3];
#[derive(Clone, Copy)]
struct Bounds {
    low: V3,
    high: V3,
}
impl Bounds {
    fn at(p: V3) -> Self {
        Self { low: p, high: p }
    }
    fn include(&mut self, p: V3) {
        self.low = self.low.min(p);
        self.high = self.high.max(p);
    }
    fn intersects(&self, [a, b, c]: [V3; 3]) -> bool {
        (0..3).all(|i| {
            !(a[i] < self.low[i] && b[i] < self.low[i] && c[i] < self.low[i]
                || a[i] > self.high[i] && b[i] > self.high[i] && c[i] > self.high[i])
        })
    }
    fn contains(&self, p: V3) -> bool {
        (0..3).all(|i| self.low[i] <= p[i] && p[i] <= self.high[i])
    }
}

pub(in crate::studio) struct Window {
    current: Weak<Revision>,
    detection: std::sync::OnceLock<(Q, Vec<Band>)>,
    pub(super) mapping_id: String,
    keys: Vec<Key>,
    companions: Vec<protocol::Companion>,
    margin: Q,
    prior: Arc<Revision>,
    bounds: Bounds,
    parts: Vec<Part>,
    assembly: assembly::Index,
}

// Parts occur in joint index order: primary first, then sorted companions.
// The compact mesh uses dense primitive indices, never dummy triangles or
// references to unwindowed accessors from another instance.
struct Part {
    key: Key,
    compact: Key,
    first_source_vertex: usize,
    first_source_face: usize,
    first_vertex: usize,
    first_face: usize,
    source_slots: usize,
    faces: Vec<Tri>,
    vertices: Vec<usize>,
    face_ids: Vec<usize>,
    uv: BTreeMap<String, Bounds>,
}

fn invalid(why: &str) -> Error {
    Error::new("fillet_window_conflict", why)
}
#[derive(Default)]
struct Container {
    primitives: BTreeMap<usize, Vec<Value>>,
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    vertices: usize,
    faces: usize,
    source_vertices: usize,
    source_faces: usize,
}
fn uv_value(stream: &glb::stream::Stream<'_>, bytes: &[u8]) -> Result<V3> {
    let values = stream.values(bytes)?;
    if values.len() != 2 {
        return Err(Error::new(
            "fillet_attribute_conflict",
            "expected VEC2 texture coordinates",
        ));
    }
    Ok(V3::new(values[0], values[1], ZERO))
}

impl Window {
    pub(super) fn detect(
        &self,
        g: &Geometry,
        selected: &BTreeSet<usize>,
        tolerance: Q,
    ) -> Result<Vec<Band>> {
        if let Some((tol, bands)) = self.detection.get()
            && *tol == tolerance
        {
            return Ok(bands.clone());
        }
        let found = detection::detect(g, selected, tolerance)?;
        self.detection.get_or_init(|| (tolerance, found.clone()));
        Ok(found)
    }
    fn build(
        revision: &Arc<Revision>,
        region: &Region,
        companions: Vec<protocol::Companion>,
        margin: Q,
    ) -> Result<Self> {
        let src = revision.src()?;
        let key = region.key;
        if revision.native.is_some() || region.selected.is_empty() {
            return Err(invalid("local scope needs a selected editable mesh"));
        }
        let keys: Vec<_> = std::iter::once(key)
            .chain(companions.iter().map(|p| p.key))
            .collect();
        let mut assembly = assembly::Index::new(revision, keys.iter().copied())?;
        // Intersect triangles in world space. A triangle from B can intersect
        // the swept patch on A even when the two bind boxes are far apart.
        let mut quantum = V3::ZERO;
        let mut inputs = Vec::with_capacity(keys.len());
        let mut bounds = Bounds {
            low: V3::splat(Q::MAX),
            high: V3::splat(-Q::MAX),
        };
        for (i, &key) in keys.iter().enumerate() {
            let g = geometry(revision, key)?;
            if g.points.iter().any(|p| !p.is_finite()) {
                return Err(invalid("world coordinate overflow").details(json!({"key":key})));
            }
            let [x, y, z] = src.world(key.node)?.basis.0;
            let unit = num(1000) * Q::ULP;
            let error = x.abs() * unit + y.abs() * unit + z.abs() * unit;
            quantum = quantum.max(error);
            if !g.indexed {
                return Err(
                    invalid("local scope needs indexed triangles").details(json!({"key":key}))
                );
            }
            let mut selected = vec![false; g.points.len()];
            let mut include = |v: usize| -> Result<()> {
                if v >= selected.len() || g.removed.contains(&v) {
                    return Err(bad("expected active primitive vertex")
                        .details(json!({"key":key,"vertex":v})));
                }
                selected[v] = true;
                bounds.include(g.points[v]);
                Ok(())
            };
            if i == 0 {
                region.selected.iter().copied().try_for_each(&mut include)?;
            } else {
                companions[i - 1]
                    .vertices
                    .iter()
                    .copied()
                    .try_for_each(&mut include)?;
            }
            for &f in &g.faces {
                if f.iter().any(|&v| selected[v]) {
                    for v in f {
                        bounds.include(g.points[v]);
                    }
                }
            }
            inputs.push((g, selected));
        }
        // Include one bind-space MGB quantum projected onto each world axis.
        let padding = V3::splat(margin) + quantum;
        bounds.low -= padding;
        bounds.high += padding;
        if !bounds.low.is_finite() || !bounds.high.is_finite() {
            return Err(invalid("local margin overflow"));
        }
        if !assembly.is_empty() {
            // A joint shell can enclose an object between disjoint chart
            // bounds. Include the union and all authorized future positions.
            let full = crate::scene::Bounds::from_points(
                [bounds.low, bounds.high]
                    .into_iter()
                    .chain(inputs.iter().flat_map(|(g, _)| g.points.iter().copied())),
            );
            assembly.bind_window_world(full);
        }
        let mut data = Container::default();
        let mut parts = Vec::with_capacity(keys.len());
        for ((g, selected), &k) in inputs.into_iter().zip(&keys) {
            let thickness = if k == key {
                region.thickness.as_slice()
            } else {
                &[]
            };
            parts.push(data.append(revision, k, g, selected, thickness, bounds)?);
        }
        let first = &parts[0];
        let index = |i| first.vertices.binary_search(&i).unwrap();
        let compact = Region {
            key: first.compact,
            selected: region.selected.iter().copied().map(index).collect(),
            free: region.free.iter().copied().map(index).collect(),
            thickness: region
                .thickness
                .iter()
                .map(|t| Thickness {
                    pair: t.pair.map(index),
                    range_mm: t.range_mm,
                })
                .collect(),
        };
        let prior = Arc::new(Revision {
            source: Some(Arc::new(data.finish(src)?)),
            region: Some(compact),
            ..Default::default()
        });
        let mapping: Vec<_> = parts
            .iter()
            .map(|p| (p.key, &p.vertices, &p.face_ids))
            .collect();
        let mapping_id =
            artifact::hash(&serde_json::to_vec(&(mapping, &companions, margin)).map_err(bad)?);
        Ok(Self {
            current: Arc::downgrade(revision),
            detection: std::sync::OnceLock::new(),
            mapping_id,
            keys,
            companions,
            margin,
            prior,
            bounds,
            parts,
            assembly,
        })
    }
}

impl Container {
    fn append(
        &mut self,
        revision: &Revision,
        key: Key,
        g: Geometry,
        mut selected: Vec<bool>,
        thickness: &[Thickness],
        bounds: Bounds,
    ) -> Result<Part> {
        let src = revision.src()?;
        let source_slots = g.points.len();
        let mut included = vec![false; g.faces.len()];
        for (i, &f) in g.faces.iter().enumerate() {
            included[i] = bounds.intersects(f.map(|v| g.points[v]));
        }
        let patch = revision.changes.get(&key);
        let added = patch.map_or(&[][..], |p| p.topology.added.as_slice());
        let streams = src.attributes(key, source_slots - added.len())?;
        let mut uv = BTreeMap::new();
        // Disconnected geometry may occupy the same UV space. Include the
        // candidate overlap pairs for each chart as well as spatial neighbours.
        for (path, stream) in streams
            .iter()
            .filter(|(name, _)| name.starts_with("/attributes/TEXCOORD_"))
        {
            let mut values = Vec::with_capacity(source_slots);
            for v in 0..source_slots {
                values.push(uv_value(stream, stream.edited(v, path, added, patch))?);
            }
            let mut rows = selected
                .iter()
                .enumerate()
                .filter_map(|(i, &active)| active.then_some(i));
            let Some(start) = rows.next() else { continue };
            let mut chart = Bounds::at(values[start]);
            for i in rows {
                chart.include(values[i]);
            }
            for (i, &f) in g.faces.iter().enumerate() {
                if !included[i] && chart.intersects(f.map(|v| values[v])) {
                    included[i] = true;
                }
            }
            uv.insert(path.clone(), chart);
        }
        let mut face_ids = vec![];
        for (id, &inside) in included.iter().enumerate() {
            if inside {
                if self.faces + face_ids.len() == MAX_FACES {
                    return Err(Error::new(
                        "fillet_budget_exceeded",
                        "local window too large; narrow selection or use selection scope",
                    )
                    .details(json!({"max_window_faces":MAX_FACES})));
                }
                face_ids.push(id);
                for v in g.faces[id] {
                    selected[v] = true;
                }
            }
        }
        if face_ids.is_empty() {
            return Err(invalid("no incident triangles"));
        }
        for t in thickness {
            for i in t.pair {
                selected[i] = true;
            }
        }
        let vertices: Vec<_> = selected
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| v.then_some(i))
            .collect();
        if self.vertices + vertices.len() > MAX_VERTICES {
            return Err(Error::new(
                "fillet_budget_exceeded",
                "local vertex limit exceeded",
            ));
        }
        let index = |i| vertices.binary_search(&i).unwrap();
        let mut primitive = src.binding(key)?.1.clone();
        if let Some(material) = patch.and_then(|p| p.material) {
            primitive["material"] = json!(material);
        }
        let bin = &mut self.bin;
        let views = &mut self.views;
        let accessors = &mut self.accessors;
        for (path, stream) in &streams {
            bin.resize(bin.len().next_multiple_of(4), 0);
            let start = bin.len();
            for &v in &vertices {
                // g is world-space; preserve the source binding rather than
                // inverse-transforming a rounded position back to local mm.
                if path == "/attributes/POSITION" {
                    if let Some(p) = patch
                        .and_then(|p| p.positions.get(&v))
                        .copied()
                        .or_else(|| v.checked_sub(stream.count).map(|i| added[i].point))
                    {
                        for x in (p / num(1000)).to_array() {
                            src.encoding.store(bin, x);
                        }
                    } else {
                        bin.extend_from_slice(stream.row(v));
                    }
                } else {
                    bin.extend_from_slice(stream.edited(v, path, added, patch));
                }
            }
            let id = views.len();
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":bin.len()-start}));
            let a = &src.doc["accessors"][stream.id];
            accessors.push(json!({"bufferView":id,"componentType":stream.kind,"normalized":stream.normalized,"count":vertices.len(),"type":a["type"]}));
            *primitive.pointer_mut(path).unwrap() = json!(id);
        }
        bin.resize(bin.len().next_multiple_of(4), 0);
        let start = bin.len();
        for &id in &face_ids {
            for v in g.faces[id] {
                bin.extend((index(v) as u32).to_le_bytes());
            }
        }
        let id = views.len();
        views.push(json!({"buffer":0,"byteOffset":start,"byteLength":bin.len()-start}));
        accessors.push(
            json!({"bufferView":id,"componentType":5125,"count":face_ids.len()*3,"type":"SCALAR"}),
        );
        primitive["indices"] = json!(id);
        // Preserve node IDs. Within a node the primary, if present, is
        // always first, so re-sorting compact companions preserves offsets.
        let primitives = self.primitives.entry(key.node).or_default();
        let part = Part {
            key,
            compact: Key {
                node: key.node,
                primitive: primitives.len(),
            },
            first_source_vertex: self.source_vertices,
            first_source_face: self.source_faces,
            first_vertex: self.vertices,
            first_face: self.faces,
            source_slots,
            faces: g.faces,
            vertices,
            face_ids,
            uv,
        };
        self.vertices += part.vertices.len();
        self.faces += part.face_ids.len();
        self.source_vertices += source_slots;
        self.source_faces += part.faces.len();
        primitives.push(primitive);
        Ok(part)
    }
    fn copy_skin(
        &mut self,
        src: &glb::Source,
        id: usize,
        binds: &mut BTreeMap<usize, usize>,
    ) -> Result<Value> {
        let mut skin = src.doc["skins"]
            .get(id)
            .ok_or_else(|| bad("unknown skin"))?
            .clone();
        if let Some(matrices) = skin.get_mut("inverseBindMatrices") {
            let old = matrices
                .as_u64()
                .ok_or_else(|| bad("invalid inverseBindMatrices"))? as usize;
            if let std::collections::btree_map::Entry::Vacant(b) = binds.entry(old) {
                let s = src.stream(old)?;
                s.continuous(16)?;
                self.bin.resize(self.bin.len().next_multiple_of(4), 0);
                let start = self.bin.len();
                for i in 0..s.count {
                    self.bin.extend_from_slice(s.row(i));
                }
                let index = self.views.len();
                self.views
                    .push(json!({"buffer":0,"byteOffset":start,"byteLength":self.bin.len()-start}));
                self.accessors.push(json!({"bufferView":index,"componentType":s.kind,"count":s.count,"type":"MAT4"}));
                b.insert(index);
            }
            *matrices = json!(binds[&old]);
        }
        Ok(skin)
    }
    fn finish(mut self, src: &glb::Source) -> Result<glb::Source> {
        // Keep ancestors and joints, but give each participating instance
        // its own compact mesh and retain only the skins it actually uses.
        let mut doc = json!({"asset":{"version":"2.0"}});
        for name in ["scene", "scenes", "nodes", "materials"] {
            if let Some(value) = src.doc.get(name) {
                doc[name] = value.clone();
            }
        }
        let mut meshes = Vec::with_capacity(self.primitives.len());
        let mut skins = vec![];
        let mut skin_ids = BTreeMap::new();
        let mut binds = BTreeMap::new();
        for (id, node) in doc["nodes"].as_array_mut().unwrap().iter_mut().enumerate() {
            let Some(primitives) = self.primitives.remove(&id) else {
                for field in ["mesh", "skin", "weights"] {
                    node.as_object_mut().unwrap().remove(field);
                }
                continue;
            };
            let original = node["mesh"].as_u64().unwrap() as usize;
            let mut mesh = json!({});
            if let Some(weights) = src.doc["meshes"][original].get("weights") {
                mesh["weights"] = weights.clone();
            }
            mesh["primitives"] = Value::Array(primitives);
            node["mesh"] = json!(meshes.len());
            meshes.push(mesh);
            if let Some(skin_id) = node.get_mut("skin") {
                let source = skin_id.as_u64().ok_or_else(|| bad("invalid skin index"))? as usize;
                if let std::collections::btree_map::Entry::Vacant(slot) = skin_ids.entry(source) {
                    slot.insert(skins.len());
                    skins.push(self.copy_skin(src, source, &mut binds)?);
                }
                *skin_id = json!(skin_ids[&source]);
            }
        }
        if !skins.is_empty() {
            doc["skins"] = Value::Array(skins);
        }
        doc["meshes"] = Value::Array(meshes);
        doc["accessors"] = Value::Array(self.accessors);
        doc["bufferViews"] = Value::Array(self.views);
        glb::Source::decode(glb::exchange::mgb_container(doc, self.bin)?)
    }
}
impl Part {
    fn vertex(&self, i: usize) -> usize {
        if i < self.vertices.len() {
            self.vertices[i]
        } else {
            self.source_slots + (i - self.vertices.len())
        }
    }
    fn lift(
        &self,
        next: &mut Revision,
        trial: &Revision,
        bounds: Bounds,
        margin: Q,
    ) -> Result<Option<Vec<usize>>> {
        let key = self.key;
        let Some(delta) = trial.changes.get(&self.compact) else {
            return Ok(None);
        };
        let to_source = |id| self.vertex(id);
        let world = next.src()?.world(key.node)?;
        for p in delta
            .positions
            .values()
            .chain(delta.topology.added.iter().map(|v| &v.point))
        {
            let position = world.transform_point3(*p);
            if !position.is_finite() || !bounds.contains(position) {
                return Err(invalid(
                    "position beyond collision-tested window; increase local_margin_mm",
                )
                .details(json!({"key":key,"local_mm":p,"margin_mm":margin})));
            }
        }
        if !self.uv.is_empty() && !delta.topology.added.is_empty() {
            let streams = trial.src()?.attributes(self.compact, self.vertices.len())?;
            for v in &delta.topology.added {
                for (path, bounds) in &self.uv {
                    let uv = uv_value(&streams[path], &v.rows[path])?;
                    if !bounds.contains(uv) {
                        return Err(invalid("new UV outside overlap-tested chart").details(json!({"key":key,"stream":path,"source":v.source.map(to_source),"uv":uv,"low":bounds.low,"high":bounds.high})));
                    }
                }
            }
        }
        let dst = next.changes.entry(key).or_default();
        dst.positions
            .extend(delta.positions.iter().map(|(&i, &p)| (to_source(i), p)));
        for (path, rows) in &delta.rows {
            dst.rows
                .entry(path.clone())
                .or_default()
                .extend(rows.iter().map(|(&i, r)| (to_source(i), r.clone())));
        }
        let mut slots = None;
        if let Some(faces) = &delta.topology.faces {
            let dst_ids = delta
                .topology
                .removed
                .iter()
                .copied()
                .map(to_source)
                .collect::<BTreeSet<_>>();
            if next
                .view
                .regions
                .iter()
                .filter(|r| r.key == key)
                .any(|r| !r.selected.is_disjoint(&dst_ids))
            {
                return Err(invalid("cannot remove a solver station"));
            }
            for &i in &dst_ids {
                dst.positions.remove(&i);
                for rows in dst.rows.values_mut() {
                    rows.remove(&i);
                }
            }
            dst.topology.removed.extend(dst_ids);
            dst.topology
                .added
                .extend(delta.topology.added.iter().cloned().map(|mut v| {
                    v.source = v.source.map(to_source);
                    v
                }));
            for (path, ids) in &delta.topology.rounded {
                dst.topology
                    .rounded
                    .entry(path.clone())
                    .or_default()
                    .extend(ids.iter().copied().map(to_source));
            }
            let new_faces: Vec<_> = faces.iter().map(|f| f.map(to_source)).collect();
            let (all, ids, _) = reconstruction::replace(
                &self.faces,
                &self.face_ids.iter().copied().collect(),
                &new_faces,
            );
            slots = Some(ids);
            dst.faces.clear();
            dst.topology.faces = Some(Arc::new(all));
            dst.topology.map_selections(
                key,
                self.source_slots,
                self.source_slots + delta.topology.added.len(),
                &mut next.selections,
            )?;
            if let Some(r) = next.region.as_mut().filter(|r| r.key == key) {
                let compact = trial.region.as_ref().unwrap();
                r.selected = compact.selected.iter().copied().map(to_source).collect();
                r.free = compact.free.iter().copied().map(to_source).collect();
            }
            if next.view.bindings.values().any(|b| b.key == key) {
                let g = next.src()?.geometry(key, &next.changes)?;
                for (name, binding) in next.view.bindings.iter().filter(|(_, b)| b.key == key) {
                    blockout::connected(&g, binding, next.view.line(name)?.closed)?;
                }
            }
        }
        // Secondary charts have explicit row permissions, not a replacement
        // for any named or solver thickness constraints on the source.
        let mut distances = next
            .region
            .iter()
            .chain(next.selections.values())
            .chain(&next.view.regions)
            .filter(|r| r.key == key)
            .flat_map(|r| &r.thickness)
            .peekable();
        if distances.peek().is_some() {
            let src = next.src()?;
            let g = src.geometry(key, &next.changes)?;
            for t in distances {
                if t.pair.iter().any(|v| g.removed.contains(v)) {
                    return Err(invalid("cannot remove a thickness station")
                        .details(json!({"key":key,"pair":t.pair})));
                }
                t.check(&g.points, world)?;
            }
        }
        Ok(slots)
    }
    fn report(&self, slots: Option<&[usize]>) -> Value {
        json!({"key":self.key,"first_source_vertex":self.first_source_vertex,"first_source_face":self.first_source_face,
            "source_vertices":self.vertices,"source_faces":self.face_ids,"source_vertex_count":self.source_slots,
            "source_face_count":self.faces.len(),"new_vertices_start":self.source_slots,"output_faces":slots.unwrap_or(&self.face_ids)})
    }
}

impl Window {
    fn local_id(&self, i: usize, vertex: bool) -> Result<usize> {
        let base = |p: &Part| {
            if vertex {
                p.first_source_vertex
            } else {
                p.first_source_face
            }
        };
        let part = &self.parts[self.parts.partition_point(|p| base(p) <= i) - 1];
        let (indices, first) = if vertex {
            (&part.vertices, part.first_vertex)
        } else {
            (&part.face_ids, part.first_face)
        };
        indices
            .binary_search(&(i - base(part)))
            .map(|j| first + j)
            .map_err(|_| {
                invalid("row outside local window; enlarge selection or local_margin_mm")
                    .details(json!({"source_index":i,"key":part.key}))
            })
    }
    fn arguments(&self, c: &Value) -> Result<Value> {
        let mut opts = c.clone();
        opts["scope"] = json!("selection");
        opts["key"] = json!(self.parts[0].compact);
        if !self.companions.is_empty() {
            opts["primitives"] = Value::Array(
                self.parts[1..]
                    .iter()
                    .zip(&self.companions)
                    .map(|(p, c)| {
                        let ids: Vec<_> = c
                            .vertices
                            .iter()
                            .map(|v| p.vertices.binary_search(v).unwrap())
                            .collect();
                        json!({"key":p.compact,"vertices":ids})
                    })
                    .collect(),
            );
        }
        for (ptr, vertex) in [
            ("/fixed_vertices", true),
            ("/feature_vertices", true),
            ("/boundary", true),
            ("/corner_faces", false),
            ("/recovery/support_faces", false),
            ("/recovery/fragment_faces", false),
        ] {
            if let Some(values) = opts.pointer_mut(ptr).and_then(Value::as_array_mut) {
                for v in values {
                    *v = json!(self.local_id(v.as_u64().unwrap() as usize, vertex)?);
                }
            }
        }
        // The outer transaction validates the lifted edit even for a preview.
        if edits(c["op"].as_str().unwrap()) {
            opts["preview_only"] = json!(false);
            opts.as_object_mut().unwrap().remove("min_clearance_mm");
        }
        Ok(opts)
    }
    fn restore_keys(&self, value: &mut Value) {
        match value {
            Value::Object(obj) => {
                if let (Some(node), Some(id)) = (
                    obj.get("node").and_then(Value::as_u64),
                    obj.get("primitive").and_then(Value::as_u64),
                ) {
                    let key = Key {
                        node: node as usize,
                        primitive: id as usize,
                    };
                    let companions = &self.parts[1..];
                    if key == self.parts[0].compact {
                        obj.insert("primitive".into(), json!(self.parts[0].key.primitive));
                    } else if let Ok(i) = companions.binary_search_by_key(&key, |p| p.compact) {
                        obj.insert("primitive".into(), json!(companions[i].key.primitive));
                    }
                }
                for v in obj.values_mut() {
                    self.restore_keys(v);
                }
            }
            Value::Array(values) => {
                for v in values {
                    self.restore_keys(v);
                }
            }
            _ => {}
        }
    }
    fn report(&self, slots: &[Option<Vec<usize>>]) -> Value {
        let mut parts = self
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| p.report(slots.get(i).and_then(Option::as_deref)));
        let mut report = if self.parts.len() == 1 {
            parts.next().unwrap()
        } else {
            json!({"primitives":parts.collect::<Vec<_>>()})
        };
        report["margin_mm"] = json!(self.margin);
        report["index_space"] = json!("window");
        report["measurements"] = json!("window_only");
        report
    }
}

pub(super) fn run(session: &mut Session, key: Key, c: &Value) -> Result<Value> {
    let margin = parameter(c, "local_margin_mm", ZERO)?;
    if margin < ZERO {
        return Err(bad("local_margin_mm must be nonnegative"));
    }
    if parameter(c, "min_clearance_mm", ONE)? <= ZERO {
        return Err(bad("positive min_clearance_mm required"));
    }
    if c.get("min_wall_mm").is_some() || c["budget"].get("max_volume_change_mm3").is_some() {
        return Err(invalid("whole-shell budgets require selection scope"));
    }
    let region = session
        .current
        .region
        .as_ref()
        .filter(|r| r.key == key)
        .ok_or_else(|| invalid("select the local window first"))?;
    let mut companions = vec![];
    if let Some(p) = c.get("primitives") {
        companions = Vec::<protocol::Companion>::deserialize(p).map_err(bad)?;
        companions.sort_unstable_by_key(|p| p.key);
        if companions.is_empty()
            || companions.iter().any(|p| p.key == key)
            || companions.windows(2).any(|p| p[0].key == p[1].key)
        {
            return Err(bad(
                "primitives requires distinct additional primitive keys",
            ));
        }
        for part in &mut companions {
            part.vertices.sort_unstable();
            if part.vertices.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(bad("expected distinct active primitive vertices")
                    .details(json!({"key":part.key})));
            }
        }
    }
    let hit = session.fillet_window.as_ref().is_some_and(|w| {
        w.keys[0] == key
            && w.margin == margin
            && w.current.ptr_eq(&Arc::downgrade(&session.current))
            && w.companions
                .iter()
                .map(|p| (p.key, &p.vertices))
                .eq(companions.iter().map(|p| (p.key, &p.vertices)))
    });
    if !hit {
        session.fillet_window = Some(Arc::new(Window::build(
            &session.current,
            region,
            companions,
            margin,
        )?));
    }
    let window = session.fillet_window.as_ref().unwrap();
    let revision = session.replay_identity()?;
    let opts = window.arguments(c)?;
    let mut trial = Session {
        current: window.prior.clone(),
        ..Default::default()
    };
    let compact = window.parts[0].compact;
    let outcome = if window.companions.is_empty() {
        process_at(&mut trial, compact, &opts, &revision, Some(window))
    } else {
        joint::run_at(&mut trial, compact, &opts, &revision, Some(window))
    };
    let rekey = window.parts.iter().any(|p| p.key != p.compact);
    let mut result = outcome.map_err(|mut e| {
        let mut details = e.details.take();
        if rekey && let Some(v) = details.as_mut() {
            window.restore_keys(v);
        }
        e.details(json!({"window":window.report(&[]),"local_error":details}))
    })?;
    if rekey {
        window.restore_keys(&mut result);
    }
    let mut slots = vec![];
    if result["committed"] != true && result.get("changes").is_some() {
        // An unchanged winner has no patch to lift, but must still satisfy
        // explicit clearance constraints in the original assembly.
        let prior = &session.current;
        let report = window
            .assembly
            .validate_local(prior, prior, &window.keys, c)?;
        if !report.is_null() {
            result["assembly"] = report;
        }
        if c["preview_only"] == true {
            result["status"] = json!("preview");
        }
    } else if result["committed"] == true {
        let prior = &session.current;
        let mut next = prior.as_ref().clone();
        for part in &window.parts {
            slots.push(part.lift(&mut next, &trial.current, window.bounds, margin)?);
        }
        if !next.view.constraints.is_empty() {
            next.check_constraints()?;
        }
        let next = Arc::new(next);
        if !next.paths.is_empty() {
            let mut validation = Session {
                current: next.clone(),
                ..Default::default()
            };
            validation.remap_paths(prior)?;
        }
        let report = window
            .assembly
            .validate_local(prior, &next, &window.keys, c)?;
        if !report.is_null() {
            result["assembly"] = report;
        }
        if c["preview_only"] == true {
            result["status"] = json!("preview");
            result["committed"] = json!(false);
        } else {
            session
                .history
                .push(std::mem::replace(&mut session.current, next));
            session.future.clear();
        }
    }
    result["window"] = window.report(&slots);
    for (path, data) in trial.staged {
        session.stage(path, data)?;
    }
    Ok(result)
}
