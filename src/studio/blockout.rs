use super::*;
use alignment::Binding;
use redline::{area, inside, intersects, simple};

use subpixel::segments;

fn disjoint(a: &[V2], b: &[V2]) -> bool {
    !segments(a, true).any(|(p, q)| segments(b, true).any(|(r, s)| intersects(p, q, r, s)))
}
fn append(
    previous: Option<&glb::Source>,
    encoding: crate::storage::Encoding,
    part: &str,
    points: &[V3],
    faces: &[[usize; 3]],
) -> Result<(glb::Source, Key)> {
    let mut builder = Builder::new(previous, encoding)?;
    let key = builder.add(part, points, faces)?;
    Ok((builder.finish()?, key))
}

pub(super) struct Builder {
    encoding: crate::storage::Encoding,
    doc: Value,
    bin: Vec<u8>,
}

impl Builder {
    pub(super) fn new(
        previous: Option<&glb::Source>,
        encoding: crate::storage::Encoding,
    ) -> Result<Self> {
        let (doc, bin) = if let Some(src) = previous {
            if encoding != src.encoding {
                return Err(bad("cannot mix container encodings"));
            }
            (src.doc.clone(), src.payload().to_vec())
        } else {
            (
                json!({"asset":{"version":"2.0","generator":crate::PRODUCT},"scene":0,"scenes":[{"nodes":[]}],"nodes":[],"meshes":[],"buffers":[{}],"bufferViews":[],"accessors":[]}),
                vec![],
            )
        };
        Ok(Self { doc, bin, encoding })
    }
    pub(super) fn add(&mut self, part: &str, points: &[V3], faces: &[[usize; 3]]) -> Result<Key> {
        let Self { doc, bin, encoding } = self;
        let mut min = V3::splat(Q::MAX);
        let mut max = -min;
        let start = bin.len();
        for p in points {
            let v = *p / num(1000);
            if !v.is_finite() {
                return Err(bad("coordinate outside container range"));
            }
            min = min.min(v);
            max = max.max(v);
            for c in v.to_array() {
                encoding.store(bin, c)
            }
        }
        let mid = bin.len();
        for &i in faces.iter().flatten() {
            bin.extend((i as u32).to_le_bytes())
        }
        let views = doc["bufferViews"].as_array_mut().unwrap();
        let v = views.len();
        views.push(json!({"buffer":0,"byteOffset":start,"byteLength":mid-start,"target":34962}));
        views.push(json!({"buffer":0,"byteOffset":mid,"byteLength":bin.len()-mid,"target":34963}));
        let access = doc["accessors"].as_array_mut().unwrap();
        let a = access.len();
        access.push(json!({"bufferView":v,"componentType":encoding.kind(),"type":"VEC3","count":points.len(),"min":min,"max":max}));
        access.push(
            json!({"bufferView":v+1,"componentType":5125,"type":"SCALAR","count":faces.len()*3}),
        );
        let node = doc["nodes"].as_array().unwrap().len();
        doc["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":part,"mesh":node}));
        doc["scenes"][0]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!(node));
        doc["meshes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"primitives":[{"attributes":{"POSITION":a},"indices":a+1}]}));
        Ok(Key { node, primitive: 0 })
    }
    pub(super) fn finish(self) -> Result<glb::Source> {
        let Self {
            mut doc,
            bin,
            encoding,
        } = self;
        doc["buffers"][0]["byteLength"] = json!(bin.len());
        let mut header = encoding.header(doc)?;
        header.resize(header.len().next_multiple_of(4), b' ');
        let mut out = encoding.magic().to_vec();
        for x in [
            encoding.version(),
            u32::try_from(28 + bin.len() + header.len()).map_err(bad)?,
            header.len() as u32,
            0x4e4f534a,
        ] {
            out.extend(x.to_le_bytes())
        }
        out.extend(header);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        glb::Source::decode(out)
    }
}
pub(super) fn extrude(
    rev: &mut Revision,
    part: String,
    outer: String,
    holes: Vec<String>,
    [thickness, center]: [Q; 2],
    bind: bool,
    encoding: Option<crate::storage::Encoding>,
) -> Result<Value> {
    let view = &mut rev.view;
    if thickness <= ZERO
        || !rev.changes.is_empty()
        || rev.source.is_some() && !view.generated
        || view.bindings.values().any(|b| b.part == part)
    {
        return Err(bad(
            "positive thickness and a new blockout part required before mesh edits",
        ));
    }
    let camera = view.camera()?;
    let c = camera.projection()?;
    let mut points = vec![];
    let mut constraints = vec![];
    let mut rings: Vec<Vec<V2>> = vec![];
    let mut map = BTreeMap::new();
    for (i, id) in std::iter::once(outer).chain(holes).enumerate() {
        let line = view.line(&id)?;
        if !line.locked
            || !line.closed
            || line.part != part
            || line.role != if i == 0 { "outer" } else { "hole" }
        {
            return Err(bad(format!(
                "{id}: need locked closed ring of correct part and role"
            )));
        }
        let p = &line.points_px;
        if i > 0
            && (!inside(p[0], &rings[0])
                || rings.iter().any(|r| !disjoint(p, r))
                || rings[1..]
                    .iter()
                    .any(|r| inside(p[0], r) || inside(r[0], p)))
        {
            return Err(bad("holes must be strictly inside and disjoint"));
        }
        let start = points.len();
        points.extend_from_slice(p);
        rings.push(p.clone());
        let ids: Vec<_> = (start..points.len()).collect();
        for j in 0..p.len() {
            let mut edge = [ids[j], ids[(j + 1) % p.len()]];
            if (area(p) > ZERO) != (i == 0) {
                edge.reverse()
            }
            constraints.push(edge)
        }
        map.insert(id, ids);
    }
    let n = points.len();
    let coords = points.into_iter().collect::<Vec<_>>();
    let lines = constraints.iter().copied().collect();
    let mut faces = vec![];
    for ([a, b, d], _) in crate::planar::triangulate(&coords, &lines).map_err(bad)? {
        faces.extend([[a, d, b], [a + n, b + n, d + n]]);
    }
    for [i, j] in constraints {
        faces.extend([[i, j, j + n], [i, j + n, i + n]])
    }
    let depth = thickness;
    let z = c.back.dot(c.origin - camera.target_mm) + center - depth * crate::fixed::MID;
    let mut xyz = coords
        .iter()
        .map(|&p| c.unproject(p, z))
        .collect::<Result<Vec<_>>>()?;
    for i in 0..n {
        xyz.push(xyz[i] - c.back * depth)
    }
    let (src, key) = append(
        rev.source.as_deref(),
        encoding
            .or_else(|| rev.source.as_deref().map(|s| s.encoding))
            .unwrap_or(crate::storage::Encoding::Mgb),
        &part,
        &xyz,
        &faces,
    )?;
    let g = src.geometry(key, &Changes::new())?;
    let volume = solid(&g)?;
    let mut mapping = BTreeMap::new();
    for (id, front) in map {
        let back = front.iter().map(|i| i + n).collect();
        let b = Binding {
            key,
            vertices: front,
            back,
            part: part.clone(),
            thickness_mm: Some(thickness),
            center_mm: center,
        };
        if bind {
            view.bindings.insert(id.clone(), b.clone());
        }
        mapping.insert(id, b);
    }
    view.generated = true;
    rev.region = Some(g.select(key, (0..2 * n).collect(), vec![], false)?);
    rev.source = Some(Arc::new(src));
    Ok(
        json!({"key":key,"mapping":mapping,"triangles":faces.len(),"volume_mm3":volume,"thickness_prior_mm":thickness,"back":"inferred"}),
    )
}
pub(super) fn solid(g: &Geometry) -> Result<crate::fixed::Q> {
    let points = g.points.to_vec();
    solid_at(g, &points)
}
pub(super) fn solid_at(g: &Geometry, points: &[crate::fixed::V3]) -> Result<crate::fixed::Q> {
    use crate::fixed::*;
    let mut directed = BTreeSet::new();
    let mut v = ZERO;
    for (i, &f) in g.faces.iter().enumerate() {
        let [a, b, c] = f.map(|i| points[i]);
        let normal = (b - a).cross(c - a);
        if normal.length_squared() == ZERO || edges(f).iter().any(|&e| !directed.insert(e)) {
            return Err(bad(format!("degenerate or inconsistent face {i}")));
        }
        v += normal.dot(a - points[0]);
    }
    if !v.is_finite()
        || v <= ZERO
        || directed.iter().any(|&(a, b)| !directed.contains(&(b, a)))
        || g.faces.iter().flatten().collect::<BTreeSet<_>>().len()
            != g.points.len() - g.removed.len()
    {
        return Err(bad(
            "expected outward closed nonempty solid with no orphan points",
        ));
    }
    let s = crate::contact::Solid::indexed(points, g.faces.iter().copied().enumerate(), ONE);
    if let Some(pair) = s.self_hit_indexed(|i| g.faces[i]) {
        return Err(Error::new(
            "constraint_conflict",
            format!("intersecting faces {pair:?}"),
        ));
    }
    Ok(v / num(6))
}
pub(super) fn keys(src: &glb::Source) -> Result<Vec<Key>> {
    graph_keys(src, true)
}

// Graph editing does not perform screen-space visibility tests.
pub(super) fn graph_keys(src: &glb::Source, require_opaque: bool) -> Result<Vec<Key>> {
    let doc = &src.doc;
    let nodes = doc["nodes"]
        .as_array()
        .ok_or_else(|| bad("missing nodes"))?;
    let scene = doc
        .get("scene")
        .map_or(Some(0), Value::as_u64)
        .ok_or_else(|| bad("invalid scene"))? as usize;
    let mut todo = doc["scenes"][scene]["nodes"]
        .as_array()
        .ok_or_else(|| bad("need explicit scene roots"))?
        .clone();
    let mut visited = BTreeSet::new();
    let mut keys = vec![];
    while let Some(v) = todo.pop() {
        let i = v.as_u64().ok_or_else(|| bad("invalid node"))? as usize;
        if !visited.insert(i) || i >= nodes.len() {
            return Err(bad("invalid or repeated scene node"));
        }
        let n = &nodes[i];
        if let Some(c) = n.get("children") {
            todo.extend_from_slice(c.as_array().ok_or_else(|| bad("invalid children"))?)
        }
        if let Some(m) = n.get("mesh") {
            let mesh = m.as_u64().ok_or_else(|| bad("invalid mesh"))? as usize;
            let prim = doc["meshes"][mesh]["primitives"]
                .as_array()
                .ok_or_else(|| bad("missing primitives"))?;
            for (primitive, p) in prim.iter().enumerate() {
                if let Some(mat) = p.get("material") {
                    let material = &doc["materials"]
                        [mat.as_u64().ok_or_else(|| bad("invalid material"))? as usize];
                    if material.is_null()
                        || require_opaque
                            && material.get("alphaMode").is_some_and(|m| m != "OPAQUE")
                    {
                        return Err(Error::new("visibility_unresolved", "need opaque material"));
                    }
                }
                keys.push(Key { node: i, primitive });
            }
        }
    }
    keys.sort();
    if keys.is_empty() || visited.len() != nodes.len() {
        return Err(bad("empty scene or unreachable nodes"));
    }
    Ok(keys)
}
pub(super) fn connected(g: &Geometry, b: &Binding, closed: bool) -> Result<()> {
    let edges: BTreeSet<_> = g.faces.iter().flat_map(|&f| edges(f)).collect();
    for ids in [&b.vertices, &b.back] {
        if ids.is_empty() && std::ptr::eq(ids, &b.back) {
            continue;
        }
        if ids.len() < if closed { 3 } else { 2 }
            || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            || ids
                .iter()
                .copied()
                .zip(ids.iter().copied().cycle().skip(1))
                .take(ids.len() - usize::from(!closed))
                .any(|(a, b)| !edges.contains(&(a, b)) && !edges.contains(&(b, a)))
        {
            return Err(Error::new(
                "binding_invalid",
                "expected connected active edge chain",
            ));
        }
    }
    if !b.back.is_empty() && b.back.len() != b.vertices.len() {
        return Err(bad("back correspondence mismatch"));
    }
    Ok(())
}
// Cancel shared interior edges of the front-facing triangles. This gives a
// projected union only for non-overlapping sheets. Crossing rims are unresolved.
pub(super) fn rims(g: &Geometry, p: &[V2]) -> Result<Vec<Vec<usize>>> {
    let mut rim = BTreeSet::new();
    for &f in &g.faces {
        let [a, b, c] = f.map(|i| p[i]);
        if (b - a).perp_dot(c - a) < ZERO {
            for (i, j) in edges(f) {
                if !rim.remove(&(j, i)) && !rim.insert((i, j)) {
                    return Err(bad("nonmanifold projected face"));
                }
            }
        }
    }
    let mut next: BTreeMap<_, _> = rim.iter().copied().collect();
    if rim.len() != next.len() {
        return Err(Error::new(
            "visibility_unresolved",
            "branched projected boundary",
        ));
    }
    let mut loops = vec![];
    while let Some((&start, _)) = next.first_key_value() {
        let mut i = start;
        let mut ids = vec![];
        loop {
            ids.push(i);
            i = next
                .remove(&i)
                .ok_or_else(|| Error::new("visibility_unresolved", "open projected rim"))?;
            if i == start {
                break;
            }
        }
        let ring: Vec<_> = ids.iter().map(|&i| p[i]).collect();
        simple(&ring, true).map_err(|e| Error::new("visibility_unresolved", e.message))?;
        loops.push(ids)
    }
    Ok(loops)
}
pub(super) fn overlap(a: &[V2], b: &[V2]) -> bool {
    !disjoint(a, b) || inside(a[0], b) || inside(b[0], a)
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Form {
    Lathe {
        axis_px: Q,
        segments: u32,
    },
    Sweep {
        radius_mm: Q,
        segments: u32,
        fillet_mm: Q,
    },
    Loft {
        sections: Vec<(String, Q)>,
        segments: u32,
        steps: u32,
    },
    ControlCage {
        thickness_mm: Q,
        levels: u8,
    },
    Subdiv {
        thickness_mm: Q,
        levels: u8,
    },
}
pub(super) fn form(
    rev: &mut Revision,
    part: String,
    line: String,
    shape: Form,
    encoding: Option<crate::storage::Encoding>,
) -> Result<Value> {
    let v = &rev.view;
    if !rev.changes.is_empty() || rev.source.is_some() && !v.generated {
        return Err(bad(
            "create forms before indexed edits in a blockout session",
        ));
    }
    let l = v.line(&line)?;
    if l.part != part || !l.locked {
        return Err(bad("lock the matching part's source line"));
    }
    let cam = v.camera()?;
    let c = cam.projection()?;
    let z = c.back.dot(c.origin - cam.target_mm);
    let local = |q: V2, depth: Q| -> Result<V2> {
        let p = c.unproject(q, z + depth)? - cam.target_mm;
        Ok(V2::new(c.right.dot(p), -c.down.dot(p)) / num(1000))
    };
    let mut provenance = vec![line.clone()];
    let mut basis = Matrix3::from_cols(c.right, -c.down, c.back);
    let mut origin = cam.target_mm;
    let mesh = match shape {
        Form::Lathe { axis_px, segments } => {
            let axis = local(V2::new(axis_px, c.principal.y), ZERO)?.x;
            origin += c.right * (axis * num(1000));
            let mut profile = l
                .points_px
                .iter()
                .map(|&p| Ok(local(p, ZERO)? - V2::X * axis))
                .collect::<Result<Vec<_>>>()?;
            if !l.closed || profile.iter().any(|p| p.x < ZERO) {
                return Err(bad(
                    "lathe requires a closed meridian to the right of axis_px",
                ));
            }
            if area(&profile) < ZERO {
                profile.reverse()
            }
            let profile = profile
                .iter()
                .map(|p| json!({"r":p.x,"y":p.y}))
                .collect::<Vec<_>>();
            serde_json::from_value::<crate::mesh::Shape>(
                json!({"type":"lathe","segments":segments,"profile":profile}),
            )
            .map_err(bad)?
            .build()?
        }
        Form::Sweep {
            radius_mm,
            segments,
            fillet_mm,
        } => {
            if l.closed || fillet_mm < ZERO {
                return Err(bad("need an open path and a nonnegative fillet"));
            }
            let mut path = vec![];
            for (i, &q) in l.points_px.iter().enumerate() {
                let p = local(q, ZERO)?;
                path.push(json!({"at":[p.x,p.y,ZERO],"fillet":if i>0&&i+1<l.points_px.len(){fillet_mm/num(1000)}else{ZERO}}))
            }
            serde_json::from_value::<crate::mesh::Shape>(json!({"type":"sweep","path":path,"bend_segments":segments,"up":[0,0,1],"section":{"type":"circle","radius":radius_mm/num(1000),"segments":segments}})).map_err(bad)?.build()?
        }
        Form::Loft {
            sections,
            segments,
            steps,
        } => {
            basis = Matrix3::from_cols(c.right, -c.back, -c.down);
            let mut stations = vec![];
            for (id, d) in std::iter::once((line.clone(), ZERO)).chain(sections) {
                let section = v.line(&id)?;
                if !section.closed || !section.locked || section.part != part {
                    return Err(bad("each loft section needs a locked closed line"));
                }
                let mut points = section
                    .points_px
                    .iter()
                    .map(|&p| local(p, d))
                    .collect::<Result<Vec<_>>>()?;
                if area(&points) < ZERO {
                    points.reverse()
                }
                stations.push(json!({"y":d/num(1000),"points":points}));
                if id != line {
                    provenance.push(id)
                }
            }
            serde_json::from_value::<crate::mesh::Shape>(
                json!({"type":"loft","sections":stations,"segments":segments,"steps":steps}),
            )
            .map_err(bad)?
            .build()?
        }
        Form::ControlCage {
            thickness_mm,
            levels,
        }
        | Form::Subdiv {
            thickness_mm,
            levels,
        } => {
            if !l.closed || thickness_mm <= ZERO {
                return Err(bad("cage requires closed ring and thickness"));
            }
            let mut ring = l
                .points_px
                .iter()
                .map(|&p| local(p, ZERO))
                .collect::<Result<Vec<_>>>()?;
            if area(&ring) < ZERO {
                ring.reverse()
            }
            let n = ring.len();
            let mut pos = vec![];
            for sign in [ONE, -ONE] {
                for q in &ring {
                    pos.push(q.extend(sign * thickness_mm / num(2000)))
                }
            }
            let mut faces = vec![(0, (0..n).collect()), (1, (n..2 * n).rev().collect())];
            for i in 0..n {
                let j = (i + 1) % n;
                faces.push((i as u32 + 2, vec![j, i, i + n, j + n]));
            }
            crate::subdiv::Cage::generated(pos, faces, levels, vec![], vec![]).evaluate(false)?
        }
    };
    let points = mesh
        .positions
        .iter()
        .map(|q| origin + basis * *q * num(1000))
        .collect::<Vec<_>>();
    let faces = mesh
        .triangles
        .iter()
        .map(|f| f.indices.map(|i| i as usize))
        .collect::<Vec<_>>();
    let (src, key) = append(
        rev.source.as_deref(),
        encoding
            .or_else(|| rev.source.as_deref().map(|s| s.encoding))
            .unwrap_or(crate::storage::Encoding::Mgb),
        &part,
        &points,
        &faces,
    )?;
    let g = src.geometry(key, &Changes::new())?;
    let volume = solid(&g)?;
    rev.region = Some(g.select(key, (0..g.points.len()).collect(), vec![], false)?);
    rev.source = Some(Arc::new(src));
    rev.view.frozen = None;
    rev.view.generated = true;
    Ok(
        json!({"part":part,"key":key,"source_lines":provenance,"vertices":points.len(),"triangles":faces.len(),"volume_mm3":volume,"back":"inferred"}),
    )
}
