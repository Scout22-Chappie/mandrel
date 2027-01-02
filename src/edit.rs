//! Rebuild an operation log on the candidate scene. No live mesh is
//! mutated until all topology, UV and assembly checks have succeeded.
use crate::fixed::{q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    mesh::Mesh,
};

use serde::Deserialize;
use std::collections::{BTreeMap as Map, BTreeSet as Set};

mod metrics;
mod refinement;
mod schema;
mod sculpt;
pub(crate) use schema::mcp_tool;

type Edge = [u32; 2];
fn edge(a: u32, b: u32) -> Edge {
    [a.min(b), a.max(b)]
}
fn bad(s: impl Into<String>) -> Error {
    Error::new("invalid_edit", s)
}
#[derive(Deserialize)]
pub struct Op {
    pub part_id: String,
    #[serde(flatten)]
    action: Action,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    IndexedPatch {
        topology: String,
        offsets_m: Vec<(usize, V3)>,
        added_m: Vec<V3>,
        removed: Vec<usize>,
        triangles: Option<Vec<[u32; 3]>>,
        #[serde(default)]
        disabled: bool,
    },
    TopoEdit(Tool),
    SculptStroke(Box<sculpt::Stroke>),
}
#[derive(Deserialize)]
#[serde(tag = "operator", rename_all = "snake_case", deny_unknown_fields)]
enum Tool {
    InsetFaces {
        select: Box<Select>,
        factor: Q,
    },
    ExtrudeFaces {
        select: Box<Select>,
        distance: Q,
        direction: Option<V3>,
    },
    SplitEdges {
        edges: Vec<Edge>,
        factor: Option<Q>,
    },
    Subdivide {
        select: Box<Select>,
        levels: u8,
        edge_length: Option<Q>,
        curvature: Option<Q>,
    },
    Quadrangulate {
        select: Box<Select>,
    },
    Smooth {
        select: Box<Select>,
        factor: Q,
        iterations: u8,
        feature_angle_deg: Option<Q>,
    },
    Relax {
        select: Box<Select>,
        factor: Q,
        iterations: u8,
        feature_angle_deg: Option<Q>,
    },
    Remesh {
        select: Box<Select>,
        levels: u8,
        edge_length: Q,
        curvature: Option<Q>,
        feature_angle_deg: Option<Q>,
    },
    Decimate {
        select: Box<Select>,
        count: usize,
        max_error: Q,
        feature_angle_deg: Option<Q>,
    },
    BevelEdges {
        edges: Vec<Edge>,
        width: Q,
    },
    LoopCut {
        normal: V3,
        offset: Q,
    },
    BridgeLoops {
        loops: [Vec<u32>; 2],
    },
    SetCrease {
        edges: Vec<Edge>,
        weight: Q,
        levels: u8,
    },
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Select {
    faces: Option<Vec<usize>>,
    vertices: Option<Vec<u32>>,
    edges: Option<Vec<Edge>>,
    connected: Option<usize>,
    tag: Option<u32>,
    sphere: Option<(V3, Q)>,
    bounds: Option<[V3; 2]>,
    cone: Option<(V3, Q)>,
}
fn normal(p: [V3; 3]) -> V3 {
    (p[1] - p[0]).cross(p[2] - p[0]).normalize()
}
impl Select {
    pub fn faces(&self, m: &Mesh, w: Affine, tag: impl Fn(usize) -> u32) -> Result<Set<usize>> {
        if self
            .faces
            .as_ref()
            .is_some_and(|f| f.iter().any(|&i| i >= m.triangles.len()))
            || self
                .sphere
                .is_some_and(|(p, r)| !p.is_finite() || !r.is_finite() || r <= ZERO)
            || self.bounds.is_some_and(|[a, b]| a.max(b) != b)
            || self.cone.is_some_and(|(v, a)| {
                v.try_normalize().is_none() || !(ZERO..=num(180)).contains(&a)
            })
        {
            return Err(bad("invalid face selector"));
        }
        let vertices: Set<_> = self.vertices.iter().flatten().copied().collect();
        let edges: Set<_> = self
            .edges
            .iter()
            .flatten()
            .map(|&[a, b]| edge(a, b))
            .collect();
        if vertices.iter().any(|&v| v as usize >= m.positions.len())
            || self.connected.is_some_and(|i| i >= m.triangles.len())
        {
            return Err(bad("invalid selector vertex or connected face"));
        }
        let mut connected = Set::new();
        if self.connected.is_some() || !edges.is_empty() {
            let h = halves(m);
            if edges.iter().any(|e| !h.contains_key(e)) {
                return Err(bad("unknown selector edge"));
            }
            if let Some(seed) = self.connected {
                let mut stack = vec![seed];
                while let Some(i) = stack.pop() {
                    if connected.insert(i) {
                        let [a, b, c] = m.triangles[i].indices;
                        stack.extend(
                            [[b, a], [c, b], [a, c]]
                                .iter()
                                .filter_map(|e| h.get(e).map(|p| p.0)),
                        );
                    }
                }
            }
        }
        let indices = self
            .faces
            .as_ref()
            .map(|f| f.iter().copied().collect::<Set<_>>());
        Ok(m.triangles
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let p = t
                    .indices
                    .map(|j| w.transform_point3(m.positions[j as usize]));
                let c = p.into_iter().sum::<V3>() / num(3);
                let [a, b, d] = t.indices;
                (indices.as_ref().is_none_or(|f| f.contains(&i))
                    && (self.connected.is_none() || connected.contains(&i))
                    && (self.vertices.is_none() || t.indices.iter().any(|v| vertices.contains(v)))
                    && (self.edges.is_none()
                        || [edge(a, b), edge(b, d), edge(d, a)]
                            .iter()
                            .any(|e| edges.contains(e)))
                    && self.tag.is_none_or(|id| tag(i) == id)
                    && self.sphere.is_none_or(|(o, r)| o.distance(c) <= r)
                    && self
                        .bounds
                        .is_none_or(|[a, b]| a.max(c) == c && c.max(b) == b)
                    && self.cone.is_none_or(|(v, a)| {
                        (normal(p) * w.basis.determinant().signum()).dot(v.normalize())
                            >= a.to_radians().cos()
                    }))
                .then_some(i)
            })
            .collect())
    }
}
fn surface(m: &Mesh, w: Affine) -> Solid {
    let p: Vec<_> = m.positions.iter().map(|&p| w.transform_point3(p)).collect();
    Solid::surface(
        &p,
        m.triangles.iter().enumerate(),
        w.basis.determinant().signum(),
    )
}
pub fn intersections(m: &Mesh) -> Result<()> {
    if let Some(pair) = surface(m, Affine::IDENTITY).self_hit(m) {
        return Err(Error::new("self_intersection", format!("faces {pair:?}")));
    }
    Ok(())
}
fn halves(m: &Mesh) -> Map<Edge, (usize, u32)> {
    let mut h = Map::new();
    for (i, t) in m.triangles.iter().enumerate() {
        let mut v = t.indices;
        for _ in 0..3 {
            h.insert([v[0], v[1]], (i, v[2]));
            v.rotate_left(1)
        }
    }
    h
}
// Grow a disk by attaching one triangle along one boundary edge. A
// previously unseen opposite vertex guarantees a simple boundary.
pub fn unwrap(m: &mut Mesh) -> Result<()> {
    let h = halves(m);
    let normals: Vec<_> = m
        .triangles
        .iter()
        .map(|t| normal(t.indices.map(|i| m.positions[i as usize])))
        .collect();
    let mut groups = vec![u32::MAX; m.triangles.len()];
    for i in 0..groups.len() {
        if groups[i] != u32::MAX {
            continue;
        }
        let mut vertices = Set::from(m.triangles[i].indices);
        let mut stack = vec![i];
        groups[i] = i as u32;
        while let Some(j) = stack.pop() {
            let mut v = m.triangles[j].indices;
            for _ in 0..3 {
                let (k, c) = h[&[v[1], v[0]]];
                if groups[k] == u32::MAX
                    && normals[i].dot(normals[k]) > (num(82) / num(100))
                    && vertices.len() < 128
                    && vertices.insert(c)
                {
                    groups[k] = i as u32;
                    stack.push(k)
                }
                v.rotate_left(1)
            }
        }
    }
    crate::lscm::unwrap(m, groups)
}
fn push(m: &mut Mesh, p: V3) -> u32 {
    let i = m.positions.len();
    m.positions.push(p);
    i as u32
}
fn tri(m: &mut Mesh, t: [u32; 3]) {
    m.triangle(t, [normal(t.map(|v| m.positions[v as usize])); 3])
}
fn quad(m: &mut Mesh, [a, b, c, d]: [u32; 4]) {
    tri(m, [a, b, c]);
    tri(m, [a, c, d])
}
fn rebuild(m: &mut Mesh, smooth: bool) -> Result<()> {
    let ns = if smooth {
        Some(crate::subdiv::normals(m)?)
    } else {
        None
    };
    for (j, t) in m.triangles.iter_mut().enumerate() {
        let n = normal(t.indices.map(|v| m.positions[v as usize]));
        if !n.is_finite() || n.dot(t.normals.into_iter().sum()) <= ZERO {
            return Err(Error::new("flipped_face", format!("face {j}")));
        }
        t.normals = if let Some(s) = &ns {
            t.indices.map(|i| s[i as usize])
        } else {
            [n; 3]
        };
    }
    Ok(())
}
fn region(
    m: &mut Mesh,
    w: Affine,
    select: &Select,
    scale: Q,
    dist: Q,
    direction: Option<V3>,
) -> Result<()> {
    let faces = select.faces(m, w, |i| m.charts[i].0)?;
    if faces.is_empty() {
        return Err(bad("empty selection"));
    }
    let h = halves(m);
    let mut rim = Set::new();
    let mut ids = Set::new();
    let mut n = V3::ZERO;
    for &i in &faces {
        let mut f = m.triangles[i].indices;
        let [a, b, c] = f.map(|j| m.positions[j as usize]);
        n += (b - a).cross(c - a);
        for _ in 0..3 {
            ids.insert(f[0]);
            if !faces.contains(&h[&[f[1], f[0]]].0) {
                rim.insert([f[0], f[1]]);
            }
            f.rotate_left(1)
        }
    }
    if rim.is_empty() {
        return Err(bad("no boundary"));
    }
    let n = if let Some(v) = direction {
        w.inverse().transform_vector3(
            v.try_normalize()
                .ok_or_else(|| bad("invalid extrusion direction"))?,
        )
    } else {
        n.try_normalize()
            .ok_or_else(|| bad("undefined extrusion normal"))?
    };
    let center = ids.iter().map(|&i| m.positions[i as usize]).sum::<V3>() / num(ids.len());
    let boundary: Set<_> = rim.iter().flatten().copied().collect();
    let mut new = Map::new();
    for i in ids {
        let p = center + (m.positions[i as usize] - center) * scale + n * dist;
        let j = if boundary.contains(&i) {
            push(m, p)
        } else {
            m.positions[i as usize] = p;
            i
        };
        new.insert(i, j);
    }
    for i in faces {
        let t = &mut m.triangles[i];
        t.indices = t.indices.map(|j| new[&j])
    }
    for [a, b] in rim {
        quad(m, [a, b, new[&b], new[&a]])
    }
    Ok(())
}
// Split marked undirected edges once, including neighbours across the
// adaptive boundary. Two splits share an actual cut edge.
fn split(m: &mut Mesh, marks: &Map<Edge, u32>, skip: &Set<usize>) {
    split_with(m, marks, skip, &Map::new(), |_, _, _| {});
}
fn split_with(
    m: &mut Mesh,
    marks: &Map<Edge, u32>,
    skip: &Set<usize>,
    centers: &Map<usize, u32>,
    mut emit: impl FnMut(usize, [u32; 3], [u32; 3]),
) {
    for (i, t) in std::mem::take(&mut m.triangles).into_iter().enumerate() {
        if skip.contains(&i) {
            continue;
        }
        let mut f = t.indices;
        let mut mid = [0, 1, 2].map(|k| marks.get(&edge(f[k], f[(k + 1) % 3])).copied());
        let start = m.triangles.len();
        for _ in 0..3 {
            if mid[0].is_some() && (mid[1].is_none() || mid[2].is_some()) {
                break;
            }
            mid.rotate_left(1);
            f.rotate_left(1);
        }
        let [a, b, c] = f;
        match mid {
            [None, None, None] => {
                emit(i, t.indices, t.indices);
                m.triangles.push(t);
                continue;
            }
            [Some(x), None, None] => {
                tri(m, [a, x, c]);
                tri(m, [x, b, c])
            }
            [Some(x), None, Some(z)] => {
                tri(m, [a, x, z]);
                quad(m, [x, b, c, z])
            }
            [Some(x), Some(y), Some(z)] => {
                if let Some(&p) = centers.get(&i) {
                    quad(m, [a, x, p, z]);
                    quad(m, [b, y, p, x]);
                    quad(m, [c, z, p, y]);
                } else {
                    tri(m, [a, x, z]);
                    tri(m, [x, b, y]);
                    tri(m, [z, y, c]);
                    tri(m, [x, y, z])
                }
            }
            _ => unreachable!(),
        }
        for f in &mut m.triangles[start..] {
            emit(i, t.indices, f.indices);
            f.machined = t.machined;
            f.feature = t.feature;
            f.panel = t.panel;
        }
    }
}
fn bevel(m: &mut Mesh, [a, b]: Edge, width: Q) -> Result<()> {
    let h = halves(m);
    let &(i, c) = h
        .get(&[a, b])
        .ok_or_else(|| bad(format!("unknown edge {a}-{b}")))?;
    let (j, d) = h[&[b, a]];
    let [pa, pb, pc, pd] = [a, b, c, d].map(|v| m.positions[v as usize]);
    let axis = (pb - pa).normalize();
    let across = |p: V3| (p - pa).reject_from_normalized(axis);
    if !width.is_finite()
        || width <= ZERO
        || width * TWO >= pa.distance(pb)
        || width >= across(pc).length().min(across(pd).length())
    {
        return Err(bad(
            "bevel exceeds adjacent face altitude or half edge length",
        ));
    }
    if across(pc).normalize().dot(across(pd).normalize()) < -(num(999999) / num(1000000)) {
        return Err(bad("flat triangulation edge has no dihedral to bevel"));
    }
    // End the chamfer inside each incident triangle. The taper leaves
    // neighbouring faces and the original endpoint fans intact.
    let t = width / pa.distance(pb);
    let mut rail = |p: V3| {
        let u = width / across(p).length();
        [
            push(m, pa.lerp(pb, t).lerp(p, u)),
            push(m, pb.lerp(pa, t).lerp(p, u)),
        ]
    };
    let [x, y] = rail(pc);
    let [r, z] = rail(pd);
    split(m, &Map::new(), &Set::from([i, j]));
    for f in [
        [a, x, c],
        [x, y, c],
        [y, b, c],
        [b, z, d],
        [z, r, d],
        [r, a, d],
    ] {
        tri(m, f)
    }
    quad(m, [x, r, z, y]);
    tri(m, [a, r, x]);
    tri(m, [b, y, z]);
    Ok(())
}
fn topo(
    m: &mut Mesh,
    w: Affine,
    tool: &Tool,
    mask: &mut Vec<Q>,
    source: Option<&metrics::Baseline>,
) -> Result<()> {
    if refinement::is_local(tool) {
        return refinement::apply(m, w, tool, mask, &source.unwrap().tree);
    }
    if !mask.is_empty() {
        return Err(bad(
            "apply topology changes without mask transfer before painting a mask",
        ));
    }
    match tool {
        Tool::InsetFaces { select, factor } if *factor > ZERO && *factor < ONE => {
            region(m, w, select, ONE - *factor, ZERO, None)?
        }
        Tool::ExtrudeFaces {
            select,
            distance,
            direction,
        } if distance.is_finite() && *distance != ZERO => {
            region(m, w, select, ONE, *distance, *direction)?
        }
        Tool::BevelEdges { edges, width } if !edges.is_empty() => {
            for &e in edges {
                bevel(m, e, *width)?
            }
        }
        Tool::LoopCut { normal, offset } => {
            let mut marks = Map::new();
            for [a, b] in halves(m).into_keys().filter(|[a, b]| a < b) {
                let pa = m.positions[a as usize];
                let pb = m.positions[b as usize];
                let x = normal.dot(w.transform_point3(pa)) - *offset;
                let y = normal.dot(w.transform_point3(pb)) - *offset;
                if x * y < ZERO {
                    marks.insert([a, b], push(m, pa.lerp(pb, x / (x - y))));
                }
            }
            if marks.is_empty() {
                return Err(bad("plane misses target"));
            }
            split(m, &marks, &Set::new())
        }
        Tool::BridgeLoops { loops: [a, b] } if a.len() == b.len() && a.len() >= 3 => {
            let h = halves(m);
            let mut skip = Set::new();
            for ring in [a, b] {
                let ids: Set<_> = ring.iter().copied().collect();
                if ids.len() != ring.len() {
                    return Err(bad("duplicate ring vertex"));
                }
                for i in 0..ring.len() {
                    if !h.contains_key(&[ring[i], ring[(i + 1) % ring.len()]]) {
                        return Err(bad("missing ring edge"));
                    }
                }
                for (i, t) in m.triangles.iter().enumerate() {
                    if t.indices.iter().all(|v| ids.contains(v)) {
                        skip.insert(i);
                    }
                }
            }
            split(m, &Map::new(), &skip);
            for i in 0..a.len() {
                let j = (i + 1) % a.len();
                quad(m, [a[i], a[j], b[j], b[i]])
            }
        }
        Tool::SetCrease {
            edges,
            weight,
            levels,
        } if !edges.is_empty() => {
            let faces = m
                .triangles
                .iter()
                .enumerate()
                .map(|(i, t)| (i as u32, t.indices.map(|v| v as usize).to_vec()))
                .collect();
            let crease = edges
                .iter()
                .map(|&[a, b]| (a as usize, b as usize, *weight))
                .collect();
            *m = crate::subdiv::Cage::generated(
                std::mem::take(&mut m.positions).into_iter().collect(),
                faces,
                *levels,
                crease,
                vec![],
            )
            .build()?;
            return Ok(());
        }
        _ => return Err(bad("invalid operator dimensions or selection")),
    }
    rebuild(m, false)
}
pub(crate) fn topology_id(faces: impl Iterator<Item = [u32; 3]>) -> String {
    let data: Vec<_> = faces.flatten().flat_map(u32::to_le_bytes).collect();
    format!("{:016x}", crate::material::fingerprint(&data))
}
pub fn apply(m: &mut Mesh, w: Affine, id: &str, ops: &[Op]) -> Result<()> {
    let _perf = crate::perf::span("edit_ns");
    let mut mask = Vec::new();
    let mut history = Vec::new();
    for (i, op) in ops.iter().enumerate().filter(|(_, o)| o.part_id == id) {
        if !m.panel_uv.is_empty() || m.sdf.is_some() {
            return Err(bad("edit the support before panel or SDF extraction"));
        }
        let mut run = || -> Result<()> {
            let measure = match &op.action {
                Action::TopoEdit(tool) => {
                    refinement::is_local(tool)
                        || matches!(
                            tool,
                            Tool::ExtrudeFaces {
                                direction: Some(_),
                                ..
                            }
                        )
                }
                Action::SculptStroke(_) => true,
                _ => false,
            };
            let before = measure
                .then(|| metrics::Baseline::capture(m, w))
                .transpose()?;
            let mut effect = serde_json::json!({});
            match &op.action {
                Action::IndexedPatch {
                    topology,
                    offsets_m,
                    added_m,
                    removed,
                    triangles,
                    disabled,
                } => {
                    if *disabled {
                        return Ok(());
                    }
                    if topology_id(m.triangles.iter().map(|t| t.indices)) != *topology {
                        return Err(Error::new(
                            "binding_invalid",
                            "indexed edit topology changed, rebind first",
                        ));
                    }
                    let mut seen = Set::new();
                    for &(j, d) in offsets_m {
                        if !seen.insert(j) || !d.is_finite() {
                            return Err(bad("invalid indexed offset"));
                        }
                        let p = m
                            .positions
                            .get_mut(j)
                            .ok_or_else(|| bad("unknown patch vertex"))?;
                        *p += d;
                    }
                    if let Some(faces) = triangles {
                        if !mask.is_empty() {
                            return Err(bad(
                                "apply indexed topology patches before painting a mask",
                            ));
                        }
                        m.positions.extend(added_m.iter().copied());
                        let deleted = removed.iter().copied().collect::<Set<_>>();
                        if deleted.len() != removed.len()
                            || deleted.iter().any(|&i| i >= m.positions.len())
                            || faces.is_empty()
                        {
                            return Err(bad("invalid compact patch"));
                        }
                        let mut i = 0;
                        m.positions.retain(|_| {
                            let keep = !deleted.contains(&i);
                            i += 1;
                            keep
                        });
                        m.triangles.clear();
                        m.charts.clear();
                        for &f in faces {
                            if f.iter().any(|&i| i as usize >= m.positions.len()) {
                                return Err(bad("invalid patch triangle"));
                            }
                            tri(m, f)
                        }
                    } else if !added_m.is_empty() || !removed.is_empty() {
                        return Err(bad("vertex count change requires triangles"));
                    }
                    rebuild(m, false)?;
                }
                Action::TopoEdit(tool) => topo(m, w, tool, &mut mask, before.as_ref())?,
                Action::SculptStroke(stroke) => {
                    effect = stroke.run(m, w, &mut mask, &before.as_ref().unwrap().tree)?
                }
            }
            let (_, volume, _, _) = m.inspect(w, w.basis.inverse().transpose())?;
            intersections(m)?;
            let unwrap_needed = matches!(&op.action, Action::TopoEdit(tool) if !refinement::is_local(tool))
                || m.charts.is_empty();
            if unwrap_needed {
                unwrap(m)?
            }
            if let Some(before) = before {
                effect["op_index"] = serde_json::json!(i);
                history.push(before.finish(m, w, volume, unwrap_needed, effect)?);
            }
            Ok(())
        };
        run().map_err(|mut err| {
            err.message = format!("ops[{i}]: {}", err.message);
            err
        })?
    }
    m.edit_metrics = history;
    Ok(())
}
