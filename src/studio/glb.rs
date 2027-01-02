//! Preserve the source container. Only append data for changed primitive bindings.
pub(crate) mod exchange;
mod operations;
mod pose;
pub(super) mod rebuild;
pub(super) mod stream;
pub(super) use operations::Edit;
pub(crate) use pose::{Collision, Pose};
use rebuild::Vertex;
pub(crate) use rebuild::{Rebuild, Topology};
const POSITION: &str = "/attributes/POSITION";
use super::*;
use crate::storage::{Encoding, FIXED};

use std::ops::Range;

pub(super) struct Source {
    pub(super) encoding: Encoding,
    pub(super) doc: Value,
    pub(super) bytes: Vec<u8>,
    bin: Range<usize>,
    fingerprint: std::sync::OnceLock<u64>,
    parents: std::sync::OnceLock<Vec<Option<usize>>>,
}
fn number(v: &Value, name: &str) -> Result<usize> {
    v.as_u64()
        .filter(|n| *n <= u32::MAX as u64)
        .map(|n| n as usize)
        .ok_or_else(|| bad(format!("expected unsigned {name}, got {v}")))
}
fn offset(v: &Value) -> Result<usize> {
    v.get("byteOffset")
        .map_or(Ok(0), |x| number(x, "byteOffset"))
}
fn word(bytes: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at + 4)
            .ok_or_else(|| bad("truncated MGB"))?
            .try_into()
            .unwrap(),
    ) as usize)
}
fn array(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().ok_or_else(|| bad("missing MGB array"))
}
fn push(v: &mut Value, item: Value) -> usize {
    let a = v.as_array_mut().unwrap();
    a.push(item);
    a.len() - 1
}
// Header syntax and key uniqueness were validated at import. Find the
// original byte range of a child without interpreting its numeric tokens.
// IgnoredAny walks balanced arrays and objects, including escaped strings.
fn child<'a, T: serde::de::DeserializeOwned>(rest: &mut &'a [u8]) -> Result<(T, &'a [u8])> {
    let raw = rest.trim_ascii_start();
    let mut stream = serde_json::Deserializer::from_slice(raw).into_iter::<T>();
    let value = stream
        .next()
        .ok_or_else(|| bad("missing JSON member"))?
        .map_err(bad)?;
    let end = stream.byte_offset();
    *rest = raw[end..].trim_ascii_start();
    Ok((value, &raw[..end]))
}
fn punctuation(rest: &mut &[u8], expected: u8) -> Result<()> {
    *rest = rest
        .strip_prefix(&[expected])
        .ok_or_else(|| bad("unexpected JSON delimiter"))?;
    Ok(())
}
// Write changed containers only. Retain the source spelling of untouched
// subtrees, including arbitrary-precision numeric extension payloads.
// The writer below only changes existing fields and appends array elements.
fn write_json(out: &mut Vec<u8>, raw: &[u8], old: &Value, new: &Value) -> Result<()> {
    if old == new {
        out.extend_from_slice(raw);
    } else if let (Some(a), Some(b)) = (old.as_array(), new.as_array()) {
        let mut rest = &raw.trim_ascii_start()[1..];
        out.push(b'[');
        for (i, item) in b.iter().enumerate() {
            if i != 0 {
                out.push(b',')
            }
            if i < a.len() {
                if i != 0 {
                    punctuation(&mut rest, b',')?;
                }
                let (_, bytes) = child::<serde::de::IgnoredAny>(&mut rest)?;
                write_json(out, bytes, &a[i], item)?
            } else {
                serde_json::to_writer(&mut *out, item).map_err(bad)?
            }
        }
        out.push(b']');
    } else if old.is_object() && new.is_object() {
        let mut fields = BTreeMap::new();
        let mut rest = &raw.trim_ascii_start()[1..];
        for i in 0..old.as_object().unwrap().len() {
            if i != 0 {
                punctuation(&mut rest, b',')?;
            }
            let (key, _) = child::<String>(&mut rest)?;
            punctuation(&mut rest, b':')?;
            let (_, bytes) = child::<serde::de::IgnoredAny>(&mut rest)?;
            fields.insert(key, bytes);
        }
        out.push(b'{');
        for (i, (k, next)) in new.as_object().unwrap().iter().enumerate() {
            if i != 0 {
                out.push(b',')
            }
            serde_json::to_writer(&mut *out, k).map_err(bad)?;
            out.push(b':');
            if let Some(v) = fields.get(k) {
                write_json(out, v, &old[k], next)?;
            } else {
                serde_json::to_writer(&mut *out, next).map_err(bad)?;
            }
        }
        out.push(b'}');
    } else {
        serde_json::to_writer(out, new).map_err(bad)?;
    }
    Ok(())
}
impl Source {
    fn edited_header(&self, doc: Value) -> Result<Vec<u8>> {
        let raw = self.bytes[20..20 + word(&self.bytes, 12)?].trim_ascii();
        let old: Value = serde_json::from_slice(raw).map_err(bad)?;
        let encoded = self.encoding.wire(doc)?;
        let mut out = Vec::new();
        write_json(&mut out, raw, &old, &encoded)?;
        Ok(out)
    }
    pub(super) fn with_doc(&self, doc: &Value) -> Result<Self> {
        let mut header = self.edited_header(doc.clone())?;
        header.resize(header.len().next_multiple_of(4), b' ');
        let tail = &self.bytes[20 + word(&self.bytes, 12)?..];
        let len = u32::try_from(20 + header.len() + tail.len()).map_err(bad)?;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(self.encoding.magic());
        for n in [
            self.encoding.version(),
            len,
            header.len() as u32,
            0x4e4f534a,
        ] {
            out.extend(n.to_le_bytes())
        }
        out.extend(header);
        out.extend(tail);
        Self::decode(out)
    }
    pub(super) fn payload(&self) -> &[u8] {
        &self.bytes[self.bin.clone()]
    }
    pub fn open(path: &Path) -> Result<Self> {
        Self::decode(exchange::load(path)?)
    }
    pub(super) fn decode(bytes: Vec<u8>) -> Result<Self> {
        let encoding = Encoding::Mgb;
        if !bytes.starts_with(encoding.magic())
            || word(&bytes, 4)? != encoding.version() as usize
            || word(&bytes, 8)? != bytes.len()
            || word(&bytes, 16)? != 0x4e4f534a
        {
            return Err(bad("invalid scene container header"));
        }
        let end = 20 + word(&bytes, 12)?;
        let doc = encoding
            .decode_header(bytes.get(20..end).ok_or_else(|| bad("truncated JSON"))?)
            .map_err(|e| bad(e.message))?;
        encoding
            .validate_streams(&doc)
            .map_err(|e| bad(e.message))?;
        if doc["asset"]["version"] != "2.0" || end % 4 != 0 {
            return Err(bad("invalid MGB version or alignment"));
        }
        let mut bin = end..end;
        let mut cursor = end;
        while cursor < bytes.len() {
            let len = word(&bytes, cursor)?;
            let kind = word(&bytes, cursor + 4)?;
            if len % 4 != 0 || cursor + 8 + len > bytes.len() {
                return Err(bad("invalid MGB chunk length"));
            }
            if kind == 0x004e4942 {
                if cursor != end {
                    return Err(bad("BIN must follow JSON"));
                }
                bin = cursor + 8..cursor + 8 + len;
                let n = number(&doc["buffers"][0]["byteLength"], "buffer length")?;
                if !(n..=n + 3).contains(&len) {
                    return Err(bad("BIN length mismatch"));
                }
            }
            cursor += 8 + len;
        }
        Ok(Self {
            encoding,
            doc,
            bytes,
            bin,
            fingerprint: std::sync::OnceLock::new(),
            parents: std::sync::OnceLock::new(),
        })
    }
    pub(super) fn fingerprint(&self) -> u64 {
        *self
            .fingerprint
            .get_or_init(|| crate::material::fingerprint(&self.bytes))
    }
    pub fn info(&self) -> Value {
        let nodes=self.doc["nodes"].as_array().into_iter().flatten().enumerate().map(|(id,n)|json!({"node":id,"name":n["name"],"mesh":n["mesh"],"skin":n["skin"],"children":n["children"]})).collect::<Vec<_>>();
        let mut info = json!({"skins":self.doc["skins"],"animations":self.doc["animations"],"meshes":self.doc["meshes"],"accessors":self.doc["accessors"],"source_bytes":self.bytes.len(),"fingerprint":self.fingerprint().to_string()});
        info["nodes"] = Value::Array(nodes);
        info
    }
    pub(super) fn uv_identity(&self, id: usize) -> Result<Value> {
        let s = self.stream(id)?;
        if s.components != 2
            || !(s.is_continuous() || matches!(s.kind, 5121 | 5123) && s.normalized)
        {
            return Err(bad("expected FLOAT or normalized UV pairs"));
        }
        let mut h = 0xcbf29ce484222325;
        for i in 0..s.count {
            let row = s.row(i);
            s.values(row)?;
            h = crate::material::extend_fingerprint(h, row);
        }
        Ok(json!({"kind":s.kind,"count":s.count,"hash":format!("{h:016x}")}))
    }
    pub(super) fn binding(&self, key: Key) -> Result<(usize, &Value)> {
        let node = &self.doc["nodes"][key.node];
        let mesh = number(&node["mesh"], "node.mesh")?;
        let p = &self.doc["meshes"][mesh]["primitives"][key.primitive];
        if p.is_null()
            || p.get("mode").is_some_and(|v| v != 4)
            || !p["extensions"]["KHR_draco_mesh_compression"].is_null()
            || !node["extensions"]["EXT_mesh_gpu_instancing"].is_null()
        {
            return Err(bad(format!(
                "{key:?}: expected existing uncompressed TRIANGLES without GPU instancing"
            )));
        }
        Ok((mesh, p))
    }
    pub(super) fn triangle_streams(
        &self,
        key: Key,
    ) -> Result<(stream::Stream<'_>, Option<stream::Stream<'_>>)> {
        let (_, p) = self.binding(key)?;
        let positions = self.stream(number(&p["attributes"]["POSITION"], "POSITION")?)?;
        positions.continuous(3)?;
        let indices = if let Some(i) = p.get("indices") {
            let indices = self.stream(number(i, "indices")?)?;
            if indices.components != 1
                || !matches!(indices.kind, 5121 | 5123 | 5125)
                || indices.normalized
                || indices.stride != indices.size
            {
                return Err(bad("expected packed unsigned indices"));
            }
            Some(indices)
        } else {
            None
        };
        if !indices
            .as_ref()
            .map_or(positions.count, |s| s.count)
            .is_multiple_of(3)
        {
            return Err(bad("invalid TRIANGLES indices"));
        }
        Ok((positions, indices))
    }
    pub(super) fn point_query(
        &self,
        key: Key,
        changes: &Changes,
        vertices: &[usize],
        region: Option<&Region>,
    ) -> Result<Value> {
        let (positions, indices) = self.triangle_streams(key)?;
        let world = self.world(key.node)?;
        let patch = changes.get(&key);
        let topology = patch.map(|c| &c.topology);
        let next = positions.count + topology.map_or(0, |t| t.added.len());
        let removed = topology.map(|t| &t.removed);
        let triangles = topology.and_then(|t| t.faces.as_deref()).map_or_else(
            || indices.as_ref().map_or(positions.count, |s| s.count) / 3,
            Vec::len,
        );
        let free = region.filter(|r| r.key == key).map(|r| &r.free);
        let mut out = Vec::with_capacity(vertices.len());
        for &i in vertices {
            if i >= next {
                return Err(bad(format!("unknown vertex {i}")));
            }
            if removed.is_some_and(|ids| ids.contains(&i)) {
                return Err(bad(format!("deleted vertex {i}")));
            }
            let p = if let Some(&point) = patch.and_then(|c| c.positions.get(&i)) {
                point
            } else if i < positions.count {
                positions.position_mm(i)?
            } else {
                topology.unwrap().added[i - positions.count].point
            };
            out.push(json!({"vertex":i,"local_mm":p,"world_mm":world.transform_point3(p),"editable":free.is_some_and(|ids|ids.contains(&i))}));
        }
        Ok(
            json!({"vertices":out,"count":next-removed.map_or(0,BTreeSet::len),"next_vertex":next,"removed":removed.map_or_else(||json!([]),|ids|json!(ids)),"triangles":triangles,"faces":{}}),
        )
    }
    pub fn geometry(&self, key: Key, changes: &Changes) -> Result<Geometry> {
        let (positions, index_stream) = self.triangle_streams(key)?;
        let mut points = Vec::with_capacity(
            positions.count + changes.get(&key).map_or(0, |c| c.topology.added.len()),
        );
        for i in 0..positions.count {
            points.push(positions.position_mm(i)?);
        }
        let indexed = index_stream.is_some();
        let face_count = index_stream.as_ref().map_or(positions.count, |s| s.count) / 3;
        let mut faces = Vec::with_capacity(face_count);
        if let Some(indices) = index_stream {
            for i in 0..face_count {
                let mut face = [0; 3];
                for (k, id) in face.iter_mut().enumerate() {
                    *id = match indices.row(3 * i + k) {
                        [x] => *x as usize,
                        [lo, hi] => u16::from_le_bytes([*lo, *hi]) as usize,
                        word => u32::from_le_bytes(word.try_into().unwrap()) as usize,
                    };
                    if *id >= positions.count {
                        return Err(bad("invalid TRIANGLES indices"));
                    }
                }
                faces.push(face);
            }
        } else {
            faces.extend((0..face_count).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]));
        }
        let mut removed = BTreeSet::new();
        if let Some(c) = changes.get(&key) {
            removed = c.topology.removed.clone();
            points.extend(c.topology.added.iter().map(|v| v.point));
            if let Some(f) = &c.topology.faces {
                faces.clone_from(f)
            }
            for (&id, &p) in &c.positions {
                points[id] = p
            }
            for (&id, &f) in &c.faces {
                faces[id] = f
            }
        }
        Ok(Geometry {
            removed,
            points,
            faces,
            indexed,
        })
    }
    pub fn world(&self, node: usize) -> Result<Affine> {
        let nodes = array(&self.doc["nodes"])?;
        // Hierarchy edits create a new Source. Build this immutable index only
        // for consumers that request a world transform, not for byte copies.
        let parents = match self.parents.get() {
            Some(index) => index,
            None => {
                let index = Self::parent_index(nodes)?;
                self.parents.get_or_init(|| index)
            }
        };
        Self::compose_world(nodes, parents, node)
    }
    fn local_transform(n: &Value) -> Result<Affine> {
        let m = if let Some(a) = n.get("matrix") {
            Affine::from_columns(Deserialize::deserialize(a).map_err(bad)?)?
        } else if n.get("scale").is_none() && n.get("rotation").is_none() {
            Affine::from_translation(
                n.get("translation")
                    .map_or(Ok(V3::ZERO), V3::deserialize)
                    .map_err(bad)?,
            )
        } else {
            Affine::from_scale_rotation_translation(
                n.get("scale")
                    .map_or(Ok(V3::splat(ONE)), V3::deserialize)
                    .map_err(bad)?,
                n.get("rotation")
                    .map_or(Ok(V4::new(ZERO, ZERO, ZERO, ONE)), V4::deserialize)
                    .map_err(bad)?,
                n.get("translation")
                    .map_or(Ok(V3::ZERO), V3::deserialize)
                    .map_err(bad)?,
            )?
        };
        Ok(m)
    }
    fn parent_index(nodes: &[Value]) -> Result<Vec<Option<usize>>> {
        let mut parents = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            if let Some(children) = n.get("children") {
                for c in array(children)? {
                    let c = number(c, "child")?;
                    if c >= nodes.len() || parents[c].replace(i).is_some() {
                        return Err(bad("invalid child or multiple parents"));
                    }
                }
            }
        }
        Ok(parents)
    }
    fn world_in(nodes: &[Value], node: usize) -> Result<Affine> {
        Self::compose_world(nodes, &Self::parent_index(nodes)?, node)
    }
    fn compose_world(nodes: &[Value], parents: &[Option<usize>], node: usize) -> Result<Affine> {
        let mut world = Affine::IDENTITY;
        let mut id = node;
        for depth in 0..nodes.len() {
            let n = nodes.get(id).ok_or_else(|| bad("unknown node"))?;
            let mut m = Self::local_transform(n)?;
            m.origin *= num(1000);
            world = if depth == 0 { m } else { m * world };
            let Some(parent) = parents[id] else {
                if !world.inverse().is_finite() {
                    return Err(bad("singular node matrix"));
                }
                return Ok(world);
            };
            id = parent;
        }
        Err(bad("cyclic node tree"))
    }
    pub fn encode(&self, changes: &Changes) -> Result<(Vec<u8>, Value)> {
        let unchanged = || {
            Ok((
                self.bytes.clone(),
                json!({"bindings":[],"byte_identical":true}),
            ))
        };
        if changes.is_empty() {
            return unchanged();
        }
        let mut doc = self.doc.clone();
        // Stage only appended views. The source BIN (including its padding)
        // goes straight into the final allocation once the header is known.
        let original = self.payload();
        let mut bin = Vec::new();
        let mut report = vec![];
        let mut layouts = vec![];
        let mut cloned = BTreeMap::new();
        for (&key, c) in changes {
            let (mesh, p) = self.binding(key)?;
            let geo = self.geometry(key, changes)?;
            let topology = &c.topology;
            let resized = !topology.added.is_empty() || !topology.removed.is_empty();
            let active = geo.points.len() - topology.removed.len();
            let moved = topology.remap(geo.points.len());
            let source_ids = (!moved.is_empty()).then(|| {
                let mut ids = (0..active).collect::<Vec<_>>();
                for (&tail, &hole) in &moved {
                    ids[hole] = tail;
                }
                ids
            });
            if topology.faces.is_some() {
                layouts.push(json!({"key":key,"deleted":topology.removed,"vertex_remap":moved,"count":active,"triangles":geo.faces.len()}));
            }
            let mut streams = if resized || !c.rows.is_empty() {
                self.attributes(key, geo.points.len() - topology.added.len())?
            } else {
                BTreeMap::new()
            };
            if !resized {
                streams.retain(|path, _| c.rows.contains_key(path));
            }
            if !resized && !c.positions.is_empty() {
                streams.insert(
                    POSITION.to_string(),
                    self.stream(number(&p["attributes"]["POSITION"], "POSITION")?)?,
                );
            }
            if topology.faces.is_some() || !c.faces.is_empty() {
                streams.insert(
                    "/indices".to_string(),
                    self.stream(number(&p["indices"], "indices")?)?,
                );
            }
            let mut target_mesh = |doc: &mut Value| {
                *cloned.entry(key.node).or_insert_with(|| {
                    if self.doc["nodes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|n| n["mesh"] == mesh)
                        .take(2)
                        .count()
                        == 1
                    {
                        return mesh;
                    }
                    let copy = push(&mut doc["meshes"], self.doc["meshes"][mesh].clone());
                    doc["nodes"][key.node]["mesh"] = json!(copy);
                    copy
                })
            };
            if let Some(material) = c.material.filter(|m| p["material"] != *m) {
                let target = target_mesh(&mut doc);
                doc["meshes"][target]["primitives"][key.primitive]["material"] = json!(material);
                report.push(json!({"key":key,"mesh":target,"original_mesh":mesh,"binding":"/material","old_material":p["material"],"material":material}));
            }
            for (ptr, s) in streams {
                let index = ptr == "/indices";
                let old = s.id;
                let mut accessor = doc["accessors"][old].clone();
                let start = bin.len();
                let count = if index { geo.faces.len() * 3 } else { active };
                let size = if index
                    && ((s.size == 1 && active > 255) || (s.size == 2 && active > 65535))
                {
                    4
                } else {
                    s.size
                };
                let width = if index {
                    size
                } else {
                    size.next_multiple_of(4)
                };
                bin.reserve(count * width);
                let mut changed = vec![];
                let mut min = vec![Q::MAX; s.components];
                let mut max = vec![-Q::MAX; s.components];
                let bounds = ptr.ends_with("/POSITION")
                    || (!index && (accessor.get("min").is_some() || accessor.get("max").is_some()));
                for i in 0..count {
                    let at = bin.len();
                    if index {
                        let j = geo.faces[i / 3][i % 3];
                        let id = moved.get(&j).copied().unwrap_or(j);
                        bin.extend(&u32::try_from(id).map_err(bad)?.to_le_bytes()[..size]);
                    } else {
                        let j = source_ids.as_ref().map_or(i, |ids| ids[i]);
                        if ptr == POSITION && (j >= s.count || c.positions.contains_key(&j)) {
                            for x in (geo.points[j] / num(1000)).to_array() {
                                self.encoding.store(&mut bin, x)
                            }
                        } else if let Some(row) = c.rows.get(&ptr).and_then(|r| r.get(&j)) {
                            bin.extend(row);
                        } else {
                            bin.extend(s.vertex(j, &ptr, &topology.added))
                        }
                        if bounds {
                            let mut values = s.values(&bin[at..])?;
                            for (k, x) in values.iter_mut().enumerate() {
                                if s.normalized {
                                    *x = (*x * if s.kind == 5121 { num(255) } else { num(65535) })
                                        .round()
                                }
                                min[k] = min[k].min(*x);
                                max[k] = max[k].max(*x);
                            }
                        }
                    }
                    if i >= s.count || &bin[at..] != s.row(i) {
                        changed.push(i)
                    }
                    bin.resize(at + width, 0);
                }
                if changed.is_empty() && count == s.count {
                    bin.truncate(start);
                    continue;
                }
                let target = target_mesh(&mut doc);
                let len = bin.len() - start;
                let start = original.len() + start;
                let mut view = json!({"buffer":0,"byteOffset":start,"byteLength":len,"target":if index{34963}else{34962}});
                if width != size {
                    view["byteStride"] = json!(width)
                }
                let view = push(&mut doc["bufferViews"], view);
                accessor["bufferView"] = json!(view);
                accessor["byteOffset"] = json!(0);
                accessor["count"] = json!(count);
                if index && size != s.size {
                    accessor["componentType"] = json!(5125)
                }
                if bounds {
                    accessor["min"] = json!(min);
                    accessor["max"] = json!(max)
                } else {
                    let obj = accessor.as_object_mut().unwrap();
                    obj.remove("min");
                    obj.remove("max");
                }
                let id = push(&mut doc["accessors"], accessor);
                *doc["meshes"][target]["primitives"][key.primitive]
                    .pointer_mut(&ptr)
                    .unwrap() = json!(id);
                report.push(json!({"key":key,"mesh":target,"original_mesh":mesh,"binding":ptr,"old_accessor":old,"accessor":id,"buffer_view":view,"bin_offset":start,"byte_length":len,"old_count":s.count,"count":count,"element_bytes":width,"changed_elements":changed}));
                bin.resize(bin.len().next_multiple_of(4), 0);
            }
        }
        if report.is_empty() {
            return unchanged();
        }
        let bin_len = original.len() + bin.len();
        doc["buffers"][0]["byteLength"] = json!(bin_len);
        let mut header = self.edited_header(doc)?;
        header.resize(header.len().next_multiple_of(4), b' ');
        let tail = &self.bytes[self.bin.end..];
        let len = u32::try_from(28 + header.len() + bin_len + tail.len()).map_err(bad)?;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(self.encoding.magic());
        for x in [
            self.encoding.version(),
            len,
            header.len() as u32,
            0x4e4f534a,
        ] {
            out.extend(x.to_le_bytes())
        }
        out.extend(header);
        out.extend((bin_len as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend_from_slice(original);
        out.extend(bin);
        out.extend(tail);
        Ok((
            out,
            json!({"layouts":layouts,"bindings":report,"original_bin_bytes_preserved":self.bin.len(),"byte_identical":false,"json_reserialized":true}),
        ))
    }
}

impl Source {
    pub(super) fn split(
        &self,
        mut g: Geometry,
        r: &mut Region,
        c: &mut Patch,
        [a, b]: [usize; 2],
        t: Q,
    ) -> Result<Value> {
        if !g.indexed
            || a == b
            || !r.selected.contains(&a)
            || !r.selected.contains(&b)
            || !(ZERO < t && t < ONE)
        {
            return Err(bad(
                "split requires selected indexed edge and interior parameter",
            ));
        }
        let incident: Vec<_> = g
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.contains(&a) && f.contains(&b))
            .map(|(i, &f)| (i, f))
            .collect();
        if !(1..=2).contains(&incident.len())
            || incident
                .iter()
                .any(|(_, f)| f.iter().any(|i| !r.selected.contains(i)))
        {
            return Err(bad("absent, non-manifold or unselected edge fan"));
        }
        let id = g.points.len();
        let streams = self.attributes(r.key, id - c.topology.added.len())?;
        let f = incident[0].1;
        let bary = V3::from_array(f.map(|i| {
            if i == a {
                ONE - t
            } else if i == b {
                t
            } else {
                ZERO
            }
        }));
        let mut discarded = ZERO;
        let rows = stream::transfer(&streams, c, f, bary, &mut discarded)?;
        let topo = &mut c.topology;
        if discarded > ZERO {
            return Err(bad("split exceeds joint influence budget"));
        }
        let point = (g.points[a].lerp(g.points[b], t) / num(1000)) * num(1000);
        g.points.push(point);
        for &(i, f) in &incident {
            let j = f.iter().position(|&x| x != a && x != b).unwrap();
            let u = f[j];
            let x = f[(j + 1) % 3];
            let y = f[(j + 2) % 3];
            let left = [u, x, id];
            let right = [u, id, y];
            for new in [left, right] {
                if normal(&g.points, new).dot(normal(&g.points, f)) <= ZERO {
                    return Err(bad("degenerate split after FLOAT conversion"));
                }
            }
            g.faces[i] = left;
            g.faces.push(right);
        }
        topo.added.push(Vertex {
            point,
            rows,
            source: f,
            bary,
        });
        topo.faces = Some(Arc::new(g.faces));
        c.faces.clear();
        r.selected.insert(id);
        r.free.insert(id);
        Ok(
            json!({"inserted":id,"edge":[a,b],"t":t,"source_faces":incident,"barycentric":bary,"discarded_weight":discarded}),
        )
    }
}

impl Source {
    // Only extrapolate a chart across a shared edge. A seam, a fold, or
    // disagreeing incident charts needs an explicit repair instead.
    pub(super) fn extend_uv(
        &self,
        key: Key,
        changes: &Changes,
        g: &Geometry,
        free: &BTreeSet<usize>,
        set: usize,
    ) -> Result<Vec<(usize, V2)>> {
        let path = format!("/attributes/TEXCOORD_{set}");
        let patch = changes.get(&key);
        let added = patch.map_or(&[][..], |p| p.topology.added.as_slice());
        let streams = self.attributes(key, g.points.len() - added.len())?;
        let uv = streams.get(&path).ok_or_else(|| bad("unknown UV set"))?;
        let rows = (0..g.points.len())
            .map(|i| {
                let xy = uv.values(uv.edited(i, &path, added, patch))?;
                Ok(V2::from_slice(&xy))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut charts = BTreeMap::new();
        let mut broken = vec![];
        for &f in &g.faces {
            let [a, b, c] = f.map(|i| rows[i]);
            if (b - a).perp_dot(c - a) == ZERO {
                broken.push(f);
            } else {
                for (u, v) in edges(f) {
                    charts.insert((u, v), f);
                }
            }
        }
        let mut result = BTreeMap::<usize, V2>::new();
        for f in broken {
            let valid = f
                .iter()
                .filter(|i| free.contains(i))
                .copied()
                .collect::<Vec<_>>();
            let [id] = valid.as_slice() else {
                return Err(Error::new(
                    "ambiguous_repair",
                    "one editable UV station per degenerate face required",
                ));
            };
            let (u, v) = edges(f)
                .into_iter()
                .find(|(i, j)| i != id && j != id)
                .unwrap();
            let Some(&adjacent) = charts.get(&(v, u)) else {
                return Err(Error::new(
                    "ambiguous_repair",
                    "need a continuous sound adjacent chart",
                ));
            };
            let [a, b, c] = adjacent.map(|i| g.points[i]);
            let e = b - a;
            let h = c - a;
            let q = g.points[*id] - a;
            let n = e.cross(h);
            if n.length_squared() == ZERO
                || q.dot(n).abs() > (num(1) / num(1000000u128)) * q.length() * n.length()
            {
                return Err(Error::new(
                    "ambiguous_repair",
                    "nonplanar chart continuation",
                ));
            }
            let s = q.cross(h).dot(n) / n.length_squared();
            let t = e.cross(q).dot(n) / n.length_squared();
            let [a, b, c] = adjacent.map(|i| rows[i]);
            let prediction = a + s * (b - a) + t * (c - a);
            if result
                .insert(*id, prediction)
                .is_some_and(|prior| prior.distance(prediction) > (num(1) / num(10000000u128)))
            {
                return Err(Error::new(
                    "ambiguous_repair",
                    "incident chart predictions disagree",
                ));
            }
        }
        Ok(result.into_iter().collect())
    }
}

// Mesh import uses the same bounded stream reader as editing. The import
// builder welds seams in one node only, after world transformation.
pub(crate) fn ingest_mesh(
    data: Vec<u8>,
    node: Option<usize>,
    expected: Encoding,
    builder: &mut crate::import::Builder,
) -> Result<()> {
    let src = Source::decode(data)?;
    if src.encoding != expected {
        return Err(bad("file extension differs from scene encoding"));
    }
    let doc = &src.doc;
    if array(&doc["buffers"])?.len() != 1
        || doc["buffers"][0].get("uri").is_some()
        || src.bin.is_empty()
    {
        return Err(bad("expected one embedded buffer"));
    }
    let length = number(&doc["buffers"][0]["byteLength"], "length")?;
    for v in array(&doc["bufferViews"])? {
        if v["buffer"] != 0 || offset(v)? + number(&v["byteLength"], "bufferView length")? > length
        {
            return Err(bad("invalid bufferView range"));
        }
    }
    for i in 0..array(&doc["accessors"])?.len() {
        src.stream(i)?;
    }
    let mut found = false;
    for (id, item) in array(&doc["nodes"])?.iter().enumerate() {
        let Some(mesh) = item.get("mesh") else {
            continue;
        };
        let primitives = array(&doc["meshes"][number(mesh, "mesh")?]["primitives"])?;
        if node.is_some_and(|n| n != id) {
            continue;
        }
        found = true;
        let world = src.world(id)?;
        builder.next_node();
        for (primitive, prim) in primitives.iter().enumerate() {
            let key = Key {
                node: id,
                primitive,
            };
            let geom = src.geometry(key, &Changes::new())?;
            let count = geom.points.len();
            let ids = geom
                .points
                .into_iter()
                .map(|p| builder.vertex(world.transform_point3(p) / num(1000)))
                .collect::<Result<Vec<_>>>()?;
            let uv = if let Some(index) = prim["attributes"].get("TEXCOORD_0") {
                let stream = src.stream(number(index, "TEXCOORD_0")?)?;
                if stream.count != count
                    || stream.components != 2
                    || !(stream.is_continuous() || matches!(stream.kind, 5121 | 5123))
                {
                    return Err(bad("invalid UV stream or attribute count"));
                }
                Some(
                    (0..count)
                        .map(|i| {
                            let v = V2::from_slice(&stream.values(stream.row(i))?);
                            Ok(if stream.is_continuous() || stream.normalized {
                                v
                            } else {
                                v / num(if stream.kind == 5121 { 255 } else { 65535 })
                            })
                        })
                        .collect::<Result<Vec<_>>>()?,
                )
            } else {
                None
            };
            let mirror = world.basis.determinant() < ZERO;
            for mut tri in geom.faces {
                if mirror {
                    tri.swap(1, 2);
                }
                builder.face(tri.map(|i| ids[i]), uv.as_ref().map(|u| tri.map(|i| u[i])))?;
            }
        }
    }
    if !found {
        return Err(bad("missing mesh node"));
    }
    Ok(())
}

#[cfg(test)]
mod header_tests {
    use super::*;
    fn indexed_triangle() -> Source {
        let mut payload = Vec::new();
        for p in [V3::ZERO, V3::X, V3::Y] {
            for x in p.to_array() {
                Encoding::Mgb.store(&mut payload, x);
            }
        }
        payload.extend_from_slice(&[0, 1, 2, 0]);
        let mut header = Encoding::Mgb.header(json!({
            "asset":{"version":"2.0"},
            "nodes":[{"children":[1],"translation":[3,0,0]},{"mesh":0,"translation":[0,4,0]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
            "buffers":[{"byteLength":291}],
            "bufferViews":[{"buffer":0,"byteLength":288},{"buffer":0,"byteOffset":288,"byteLength":3}],
            "accessors":[{"bufferView":0,"componentType":FIXED,"count":3,"type":"VEC3"},
                         {"bufferView":1,"componentType":5121,"count":3,"type":"SCALAR"}]
        })).unwrap();
        header.resize(header.len().next_multiple_of(4), b' ');
        let mut bytes = b"MGB\0".to_vec();
        for n in [
            1,
            (28 + header.len() + payload.len()) as u32,
            header.len() as u32,
            0x4e4f534a,
        ] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend(header);
        bytes.extend((payload.len() as u32).to_le_bytes());
        bytes.extend(b"BIN\0");
        bytes.extend(payload);
        Source::decode(bytes).unwrap()
    }

    #[test]
    fn parent_lookup_tracks_the_source_and_rejects_invalid_hierarchies() {
        let src = indexed_triangle();
        assert_eq!(
            src.world(1).unwrap().origin,
            V3::new(num(3000), num(4000), ZERO)
        );
        let mut doc = src.doc.clone();
        doc["nodes"][0].as_object_mut().unwrap().remove("children");
        let detached = src.with_doc(&doc).unwrap();
        assert_eq!(detached.world(1).unwrap().origin, V3::Y * num(4000));
        assert_eq!(src.world(1).unwrap().origin.x, num(3000));
        for nodes in [
            json!([{"children":[1]}, {"children":[0]}]),
            json!([{"children":[1,1]}, {}]),
            json!([{"children":[2]}, {}]),
        ] {
            doc["nodes"] = nodes;
            assert!(src.with_doc(&doc).unwrap().world(1).is_err());
        }
    }

    #[test]
    fn appended_streams_follow_the_padded_bin_and_reload_exactly() {
        let src = indexed_triangle();
        let key = Key {
            node: 1,
            primitive: 0,
        };
        let mut patch = Patch::default();
        patch.positions.insert(0, V3::Z * num(500));
        patch.faces.insert(0, [1, 2, 0]);
        let (bytes, report) = src.encode(&Changes::from([(key, patch)])).unwrap();
        let reloaded = Source::decode(bytes).unwrap();
        assert!(reloaded.payload().starts_with(src.payload()));
        assert_eq!(report["bindings"][0]["bin_offset"], 292);
        assert_eq!(report["bindings"][1]["bin_offset"], 580);
        let g = reloaded.geometry(key, &Changes::new()).unwrap();
        assert_eq!(
            g.points,
            [V3::Z * num(500), V3::X * num(1000), V3::Y * num(1000)]
        );
        assert_eq!(g.faces, [[1, 2, 0]]);
        assert_eq!(reloaded.encode(&Changes::new()).unwrap().0, reloaded.bytes);
    }

    #[test]
    fn retains_original_tokens_through_nested_edits() {
        let input=br#" { "a\u0022b" : [ 1e-20, {"k": 999999999999999999999.222333}, "},]" ], "b" : { "c" : 1 } } "#;
        let old: Value = serde_json::from_slice(input).unwrap();
        let mut next = old.clone();
        next["a\"b"][0] = json!(17);
        next["b"]["c"] = json!(9);
        next["a\"b"].as_array_mut().unwrap().push(json!(true));
        let mut data = Vec::new();
        write_json(&mut data, input, &old, &next).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), next);
        assert!(
            String::from_utf8(data)
                .unwrap()
                .contains(r#"{"k": 999999999999999999999.222333}"#)
        );
    }
}
