use super::*;
use std::borrow::Cow;

// An accessor may service several primitives, or simultaneously be an
// animation or instancing stream. Only repurpose unreserved slots, and only
// share a compacted accessor when its complete row selection also matches.
struct Writer<'a> {
    doc: Value,
    data: Vec<u8>,
    reserved: BTreeSet<usize>,
    selections: BTreeMap<(usize, &'a [usize]), usize>,
    geometry_bytes: usize,
}

impl<'a> Writer<'a> {
    fn new(src: &Source) -> Result<Self> {
        let doc = &src.doc;
        let mut reserved = BTreeSet::new();
        for anim in list(doc, "animations")? {
            for s in list(anim, "samplers")? {
                reserved.insert(field(s, "input")?);
                reserved.insert(field(s, "output")?);
            }
        }
        for skin in list(doc, "skins")? {
            if let Some(id) = skin.get("inverseBindMatrices") {
                reserved.insert(number(id, "inverseBindMatrices")?);
            }
        }
        for node in list(doc, "nodes")? {
            if let Some(attrs) =
                node["extensions"]["EXT_mesh_gpu_instancing"]["attributes"].as_object()
            {
                for id in attrs.values() {
                    reserved.insert(number(id, "instance attribute")?);
                }
            }
        }
        Ok(Self {
            doc: doc.clone(),
            data: vec![],
            reserved,
            selections: BTreeMap::new(),
            geometry_bytes: 0,
        })
    }

    fn bind(
        &mut self,
        original: Option<usize>,
        mut accessor: Value,
        start: usize,
        vertex: bool,
    ) -> usize {
        let mut view = if let Some(id) = original {
            let src = &self.doc["accessors"][id];
            self.doc["bufferViews"][src["bufferView"].as_u64().unwrap() as usize].clone()
        } else {
            json!({})
        };
        remove(&mut view, "byteStride");
        view["buffer"] = json!(1);
        view["byteOffset"] = json!(start);
        view["byteLength"] = json!(self.data.len() - start);
        view["target"] = json!(if vertex { 34962 } else { 34963 });
        accessor["bufferView"] = json!(push(&mut self.doc["bufferViews"], view));
        remove(&mut accessor, "byteOffset");
        if let Some(id) = original
            && self.reserved.insert(id)
        {
            self.doc["accessors"][id] = accessor;
            id
        } else {
            push(&mut self.doc["accessors"], accessor)
        }
    }

    fn attribute(
        &mut self,
        src: &Source,
        s: &Stream<'_>,
        rows: &'a [usize],
        position: bool,
    ) -> Result<usize> {
        if let Some(id) = self.selections.get(&(s.id, rows)) {
            return Ok(*id);
        }
        let mut a = src.doc["accessors"][s.id].clone();
        let start = self.data.len();
        let bounded = position || a.get("min").is_some() || a.get("max").is_some();
        let mut low = [Q::MAX; 16];
        let mut high = [-Q::MAX; 16];
        for &i in rows {
            let row = s.row(i);
            self.data.extend_from_slice(row);
            if bounded {
                for (j, c) in row.chunks_exact(s.size / s.components).enumerate() {
                    // Accessor bounds use the *raw* component domain even
                    // for normalized integer attributes, including signed -128.
                    let x = match s.kind {
                        FIXED => Q(I256::from_le_bytes(c.try_into().unwrap())),
                        5120 => num(c[0] as i8),
                        5121 => num(c[0]),
                        5122 => num(i16::from_le_bytes(c.try_into().unwrap())),
                        5123 => num(u16::from_le_bytes(c.try_into().unwrap())),
                        5125 => num(u32::from_le_bytes(c.try_into().unwrap())),
                        _ => unreachable!(),
                    };
                    low[j] = low[j].min(x);
                    high[j] = high[j].max(x);
                }
            }
        }
        a["count"] = json!(rows.len());
        if bounded {
            a["min"] = json!(&low[..s.components]);
            a["max"] = json!(&high[..s.components]);
        }
        let bytes = if s.is_continuous() {
            4 * s.components
        } else {
            s.size
        };
        self.geometry_bytes += rows.len() * bytes.next_multiple_of(4);
        let id = self.bind(Some(s.id), a, start, true);
        self.selections.insert((s.id, rows), id);
        Ok(id)
    }

    fn indices(&mut self, src: &Source, s: &Surface<'_>, rows: &[usize]) -> Result<usize> {
        let p = &src.doc["meshes"][s.mesh]["primitives"][s.primitive];
        let original = p.get("indices").map(|n| number(n, "indices")).transpose()?;
        let mut a = original.map_or_else(
            || json!({"type":"SCALAR"}),
            |i| src.doc["accessors"][i].clone(),
        );
        let (width, kind) = if rows.len() <= 255 && a["componentType"] == 5121 {
            (1, 5121)
        } else if rows.len() <= 65535 {
            (2, 5123)
        } else {
            (4, 5125)
        };
        let mut remap = vec![u32::MAX; s.incident.len()];
        for (i, &v) in rows.iter().enumerate() {
            remap[v] = i as u32;
        }
        let start = self.data.len();
        for face in &s.faces {
            if face[0] == usize::MAX {
                continue;
            }
            for &id in face {
                self.data
                    .extend_from_slice(&remap[id].to_le_bytes()[..width]);
            }
        }
        let size = self.data.len() - start;
        self.geometry_bytes += size;
        a["componentType"] = json!(kind);
        a["count"] = json!(size / width);
        a["min"] = json!([0]);
        a["max"] = json!([rows.len() - 1]);
        let id = self.bind(original, a, start, false);
        self.doc["meshes"][s.mesh]["primitives"][s.primitive]["indices"] = json!(id);
        Ok(size / (width * 3))
    }
}

pub(super) fn encode(src: &Source, surfaces: &[Surface<'_>], path: &Path) -> Result<(Package, Q)> {
    let selections = surfaces
        .iter()
        .map(|s| {
            s.incident
                .iter()
                .enumerate()
                .filter_map(|(i, ring)| (!ring.is_empty()).then_some(i))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut out = Writer::new(src)?;
    let mut report = Package::new(path);
    scene::attributes_report(&src.doc, "glb", &mut report)?;
    let mut removed = 0;
    let mut vertices = 0;
    let mut changes = vec![];
    for (s, rows) in surfaces.iter().zip(&selections) {
        removed += s.incident.len() - rows.len();
        vertices += rows.len();
        for binding in &s.attributes {
            let id = out.attribute(src, &binding.stream, rows, binding.name == "POSITION")?;
            let p = &mut out.doc["meshes"][s.mesh]["primitives"][s.primitive];
            let attrs = if let Some(t) = binding.target {
                &mut p["targets"][t]
            } else {
                &mut p["attributes"]
            };
            attrs[binding.name] = json!(id);
        }
        let triangles = out.indices(src, s, rows)?;
        changes.push(json!({"mesh":s.mesh,"primitive":s.primitive,
            "source_vertices":s.incident.len(),"vertices":rows.len(),
            "protected_vertices":s.features.iter().filter(|f|f.lock.is_some()).count(),
            "components":s.components.len(),"source_triangles":s.faces.len(),"triangles":triangles}));
    }
    report.report["attributes"]["removed_vertex_rows"] = json!(removed);
    report.report["attributes"]["survivors"] = json!("source rows; see precision for GLB encoding");
    report.report["attributes"]["primitives"] = json!(changes);
    report.report["vertices"] = json!(vertices);
    report.report["geometry_bytes"] = json!(out.geometry_bytes);
    let buffers = vec![Cow::Borrowed(src.payload()), Cow::Owned(out.data)];
    let mut pkg = scene::export_buffers(out.doc, buffers, path, report)?;
    let measured = metrics::measure(surfaces, &selections, path, &mut pkg)?;
    Ok((pkg, measured))
}
