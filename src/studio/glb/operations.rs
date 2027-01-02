//! Indexed surface operations. Positions stay in mm and existing source slots
//! keep their identity through a batch. The MGB encoder compacts only on save.
use super::*;
use std::collections::VecDeque;
mod builders;
mod refine;
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::studio) enum Edit {
    SplitEdge {
        edge: [usize; 2],
        t: Q,
        #[serde(default)]
        seams: bool,
    },
    InsertLoop {
        normal: V3,
        offset_mm: Q,
    },
    Cut {
        normal: V3,
        offset_mm: Q,
    },
    InsertVertex {
        face: usize,
        barycentric: V3,
    },
    AddFace {
        vertices: [usize; 3],
    },
    DeleteFaces {
        faces: Vec<usize>,
    },
    DeleteVertices {
        vertices: Vec<usize>,
    },
    DeleteEdge {
        edge: [usize; 2],
    },
    DissolveVertex {
        vertex: usize,
    },
    DissolveEdge {
        edge: [usize; 2],
    },
    DissolveFaces {
        faces: Vec<usize>,
    },
    MergeFaces {
        faces: Vec<usize>,
    },
    MergeVertices {
        keep: usize,
        remove: usize,
    },
    MergeEdges {
        first: [usize; 2],
        second: [usize; 2],
        tolerance_mm: Q,
    },
    Weld {
        keep: usize,
        remove: usize,
        tolerance_mm: Q,
    },
    Fill {
        ring: Vec<usize>,
    },
    GridFill {
        ring: Vec<usize>,
        span: usize,
    },
    Bridge {
        first: Vec<usize>,
        second: Vec<usize>,
        segments: Option<usize>,
    },
    Solidify {
        faces: Vec<usize>,
        thickness_mm: Q,
        wall_uv: Option<[V2; 2]>,
    },
    Array {
        faces: Vec<usize>,
        count: usize,
        delta_mm: V3,
    },
    Extrude {
        faces: Vec<usize>,
        distance_mm: Q,
        wall_uv: Option<[V2; 2]>,
    },
    Inset {
        faces: Vec<usize>,
        factor: Q,
        wall_uv: Option<[V2; 2]>,
    },
    Bevel {
        edge: [usize; 2],
        width_mm: Q,
        segments: Option<usize>,
    },
    Crease {
        edge: [usize; 2],
        depth_mm: Q,
    },
    Subdivide {
        faces: Vec<usize>,
    },
    Reduce {
        edge: [usize; 2],
        max_error_mm: Q,
    },
    Decimate {
        faces: Vec<usize>,
        target_triangles: usize,
        max_error_mm: Q,
    },
    Remesh {
        faces: Vec<usize>,
        max_edge_mm: Q,
        max_splits: usize,
    },
    Retriangulate {
        faces: Vec<usize>,
    },
    Mirror {
        normal: V3,
        offset_mm: Q,
    },
    EdgeSlide {
        rails: Vec<[usize; 2]>,
        factor: Q,
    },
    Stroke {
        brush: String,
        seed: usize,
        radius_mm: Q,
        strength_mm: Q,
        delta_mm: Option<V3>,
    },
    RemoveDuplicateFaces {
        faces: Vec<usize>,
    },
    FlipFaces {
        faces: Vec<usize>,
    },
    RepairWeights {
        vertices: Vec<usize>,
    },
    RepairUv {
        set: usize,
        values: Vec<(usize, V2)>,
    },
    SeparateFan {
        vertex: usize,
        faces: Vec<usize>,
    },
    SeparateEdge {
        edge: [usize; 2],
        faces: Vec<usize>,
    },
    RepairPositions {
        world_mm: Vec<(usize, V3)>,
    },
}
fn edge(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}
fn fan(g: &Geometry, e: [usize; 2]) -> Vec<usize> {
    g.faces
        .iter()
        .enumerate()
        .filter(|(_, f)| e.iter().all(|v| f.contains(v)))
        .map(|(i, _)| i)
        .collect()
}
fn face_set(g: &Geometry, ids: &[usize]) -> Result<BTreeSet<usize>> {
    let s: BTreeSet<_> = ids.iter().copied().collect();
    if ids.is_empty() || s.len() != ids.len() || s.last().is_some_and(|&i| i >= g.faces.len()) {
        return Err(bad("need distinct existing faces"));
    }
    Ok(s)
}
fn components(edges: impl Iterator<Item = [usize; 2]>) -> usize {
    let mut links = BTreeMap::<usize, Vec<usize>>::new();
    for [a, b] in edges {
        links.entry(a).or_default().push(b);
        links.entry(b).or_default().push(a);
    }
    let mut count = 0;
    while let Some((&first, _)) = links.first_key_value() {
        count += 1;
        let mut pending = vec![first];
        while let Some(v) = pending.pop() {
            if let Some(next) = links.remove(&v) {
                pending.extend(next)
            }
        }
    }
    count
}
fn inspect(g: &Geometry) -> Value {
    let mut positions = BTreeMap::new();
    let mut duplicate = vec![];
    let mut canonical: Vec<usize> = (0..g.points.len()).collect();
    let mut degenerate = vec![];
    let mut adjacency: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (i, p) in g.points.iter().enumerate() {
        if g.removed.contains(&i) {
            continue;
        }
        if let Some(prev) = positions.insert(p.to_array(), i) {
            duplicate.push([prev, i]);
            canonical[i] = canonical[prev];
        }
    }
    for (i, &f) in g.faces.iter().enumerate() {
        if normal(&g.points, f).length_squared() == ZERO {
            degenerate.push(i)
        }
        for (a, b) in edges(f) {
            adjacency.entry(edge(a, b)).or_default().push((i, a < b))
        }
    }
    let mut boundary = vec![];
    let mut flipped = vec![];
    let mut nonmanifold = vec![];
    let mut fans = vec![vec![]; g.points.len()];
    for &[a, b, c] in &g.faces {
        for [i, x, y] in [[a, b, c], [b, c, a], [c, a, b]] {
            fans[i].push([x, y])
        }
    }
    for (i, fan) in fans.iter().enumerate() {
        if fan.len() > 1 && components(fan.iter().copied()) > 1 {
            nonmanifold.push(json!({"disconnected_fan":i}));
        }
    }
    for (e, v) in &adjacency {
        match v.len() {
            1 => boundary.push(e),
            2 => {
                if v[0].1 == v[1].1 {
                    flipped.push(e)
                }
            }
            _ => nonmanifold.push(json!(e)),
        }
    }
    let hit = if !g.faces.is_empty() && degenerate.is_empty() {
        let s = crate::contact::Solid::indexed(&g.points, g.faces.iter().copied().enumerate(), ONE);
        // Coincident UV seam endpoints are adjacent for contact testing
        // only. Keep the actual vertex IDs and different attribute rows.
        s.self_hit_indexed(|i| g.faces[i].map(|j| canonical[j]))
    } else {
        None
    };
    let n = g.points.len() - g.removed.len();
    let parts = components(adjacency.keys().copied());
    let loops = nonmanifold
        .is_empty()
        .then(|| components(boundary.iter().copied().copied()));
    json!({"vertices":n,"faces":g.faces.len(),"edges":adjacency.len(),"components":parts,"boundary_loops":loops,"euler":n as i64+g.faces.len()as i64-adjacency.len()as i64,"coincident_pairs":duplicate,"degenerate":degenerate,"boundary":boundary,"flipped":flipped,"nonmanifold":nonmanifold,"self_hit":hit})
}
impl Revision {
    pub(in crate::studio) fn defects(&self, key: Key) -> Result<Value> {
        let s = self.src()?;
        let g = s.geometry(key, &self.changes)?;
        let report = inspect(&g);
        if !self.changes.contains_key(&key) {
            return Self::stream_defects(s, key, &g, report);
        }
        self.attribute_defects(key, report)
    }
    fn attribute_defects(&self, key: Key, report: Value) -> Result<Value> {
        let s = self.src()?;
        let (encoded, _) = s.encode(&self.changes)?;
        let file = Source::decode(encoded)?;
        let packed = file.geometry(key, &Changes::new())?;
        Self::stream_defects(&file, key, &packed, report)
    }
    fn stream_defects(
        file: &Source,
        key: Key,
        packed: &Geometry,
        mut report: Value,
    ) -> Result<Value> {
        let streams = file.attributes(key, packed.points.len())?;
        let sets = stream::skin_sets(&streams)?;
        let mut invalid = vec![];
        let mut bad_uv = vec![];
        if !sets.is_empty() {
            let mut row = Vec::new();
            for i in 0..packed.points.len() {
                if let Err(e) = stream::influences(&sets, &[], None, i, &mut row) {
                    invalid.push(json!({"vertex":i,"message":e.message}))
                }
            }
        }
        for (path, a) in streams
            .iter()
            .filter(|(path, _)| path.starts_with("/attributes/TEXCOORD_"))
        {
            if a.components != 2 {
                return Err(bad("expected VEC2 texture coordinates"));
            }
            let uv = (0..a.count)
                .map(|i| Ok(V2::from_slice(&a.values(a.row(i))?)))
                .collect::<Result<Vec<_>>>()?;
            for (i, &f) in packed.faces.iter().enumerate() {
                let [x, y, z] = f.map(|j| uv[j]);
                if (y - x).perp_dot(z - x) == ZERO {
                    bad_uv.push(json!({"face":i,"stream":path}))
                }
            }
        }
        report["invalid_weights"] = json!(invalid);
        report["degenerate_uv"] = json!(bad_uv);
        report["key"] = json!(key);
        Ok(report)
    }
}
struct Surface<'a> {
    attrs: BTreeMap<String, stream::Stream<'a>>,
    g: Geometry,
    r: &'a mut Region,
    patch: &'a mut Patch,
    world: Affine,
    transfer: Vec<Value>,
    report: Value,
    cuts: Vec<([usize; 2], usize)>,
}
impl Surface<'_> {
    fn editable(&self, i: usize) -> Result<()> {
        if !self.r.free.contains(&i) || self.g.removed.contains(&i) {
            return Err(Error::new(
                "constraint_conflict",
                format!("vertex {i} locked, removed or outside region"),
            ));
        }
        Ok(())
    }
    fn face(&self, i: usize) -> Result<[usize; 3]> {
        let f = *self
            .g
            .faces
            .get(i)
            .ok_or_else(|| bad(format!("unknown face {i}")))?;
        for v in f {
            self.editable(v)?
        }
        Ok(f)
    }
    fn xyz(&self, i: usize) -> V3 {
        self.world.transform_point3(self.g.points[i])
    }
    fn local(&self, p: V3) -> Result<V3> {
        let q = (self.world.inverse().transform_point3(p) / num(1000)) * num(1000);
        if !q.is_finite() {
            return Err(bad("unrepresentable local coordinate"));
        }
        Ok(q)
    }
    fn set(&mut self, i: usize, p: V3) -> Result<()> {
        self.editable(i)?;
        let q = self.local(p)?;
        self.g.points[i] = q;
        self.patch.positions.insert(i, q);
        Ok(())
    }
    fn insert(&mut self, f: [usize; 3], weights: V3, p: V3) -> Result<usize> {
        self.insert_local(f, weights, self.world.inverse().transform_point3(p))
    }
    fn insert_local(&mut self, f: [usize; 3], weights: V3, p: V3) -> Result<usize> {
        if weights.min_element() < ZERO
            || (weights.element_sum() - ONE).abs() > (num(1) / num(10000000000u128))
        {
            return Err(bad("invalid barycentric weights"));
        }
        let point = p / num(1000) * num(1000);
        if !point.is_finite() {
            return Err(bad("unrepresentable vertex coordinate"));
        }
        let id = self.g.points.len();
        let mut discarded = ZERO;
        let rows = stream::transfer(&self.attrs, self.patch, f, weights, &mut discarded)?;
        if discarded > ZERO {
            return Err(bad("skin influence loss")
                .details(json!({"source":f,"discarded_weight":discarded})));
        }
        self.transfer.push(json!({"vertex":id,"source":f,"weights":weights,"streams":rows.keys().collect::<Vec<_>>(),"discarded_weight":discarded}));
        self.patch.topology.added.push(Vertex {
            point,
            rows,
            source: f,
            bary: weights,
        });
        self.g.points.push(point);
        self.r.selected.insert(id);
        self.r.free.insert(id);
        Ok(id)
    }
    fn remove(&mut self, i: usize) -> Result<()> {
        self.editable(i)?;
        if self.r.thickness.iter().any(|t| t.pair.contains(&i)) {
            return Err(bad("cannot remove thickness station"));
        }
        self.r.free.remove(&i);
        self.r.selected.remove(&i);
        self.patch.positions.remove(&i);
        self.patch.topology.removed.insert(i);
        self.g.removed.insert(i);
        Ok(())
    }
    fn drop_faces(&mut self, ids: &[usize]) -> Result<()> {
        let ids = face_set(&self.g, ids)?;
        let mut active = BTreeSet::new();
        for &id in &ids {
            active.extend(self.face(id)?)
        }
        let mut n = 0;
        self.g.faces.retain(|f| {
            let keep = !ids.contains(&n);
            n += 1;
            if keep {
                for i in f {
                    active.remove(i);
                }
            }
            keep
        });
        for i in active {
            self.remove(i)?
        }
        Ok(())
    }
    fn merge(&mut self, a: usize, b: usize, limit: Option<Q>) -> Result<()> {
        self.editable(a)?;
        self.editable(b)?;
        if a == b || limit.is_some_and(|t| t < ZERO || self.xyz(a).distance(self.xyz(b)) > t) {
            return Err(bad("merge exceeds position budget"));
        }
        for (k, s) in self.attrs.iter().filter(|(k, _)| *k != POSITION) {
            if s.edited(a, k, &self.patch.topology.added, Some(self.patch))
                != s.edited(b, k, &self.patch.topology.added, Some(self.patch))
            {
                return Err(bad(format!("merge crosses attribute discontinuity {k}")));
            }
        }
        for id in fan(&self.g, [b, b]) {
            let f = self.face(id)?;
            if !f.contains(&a) {
                let new = f.map(|v| if v == b { a } else { v });
                if normal(&self.g.points, f).dot(normal(&self.g.points, new)) <= ZERO {
                    return Err(bad("merge flips a triangle"));
                }
                self.g.faces[id] = new;
            }
        }
        self.g.faces.retain(|f| !f.contains(&b));
        self.remove(b)
    }
    fn wall(&mut self, [a, b, c, d]: [usize; 4]) {
        self.g.faces.extend([[a, b, c], [a, c, d]])
    }
    fn lift(
        &mut self,
        faces: Vec<usize>,
        scale: Q,
        distance: Q,
        wall_uv: Option<[V2; 2]>,
    ) -> Result<()> {
        let ids = face_set(&self.g, &faces)?;
        let mut rim = BTreeSet::new();
        let mut verts = BTreeSet::new();
        let mut axis = V3::ZERO;
        for &i in &ids {
            let f = self.face(i)?;
            verts.extend(f);
            let [a, b, c] = f.map(|i| self.xyz(i));
            axis += (b - a).cross(c - a);
            for (x, y) in edges(f) {
                if !rim.remove(&(y, x)) {
                    rim.insert((x, y));
                }
            }
        }
        if rim.is_empty() {
            return Err(bad("no extrusion boundary"));
        }
        let direction = axis
            .try_normalize()
            .ok_or_else(|| bad("no average normal"))?;
        let center = verts.iter().map(|&i| self.xyz(i)).sum::<V3>() / num(verts.len());
        let border: BTreeSet<_> = rim.iter().map(|p| p.0).collect();
        if border.len() != rim.len() {
            return Err(bad("pinched boundary; select separate face patches"));
        }
        if distance == ZERO
            && (components(rim.iter().map(|&(a, b)| [a, b])) != 1
                || rim.iter().any(|&(a, b)| {
                    (self.xyz(b) - self.xyz(a))
                        .cross(center - self.xyz(a))
                        .dot(direction)
                        <= ZERO
                }))
        {
            return Err(bad("inset requires one ring visible from its center"));
        }
        let mut remap = BTreeMap::new();
        for i in verts {
            let p = center + (self.xyz(i) - center) * scale + direction * distance;
            let j = if border.contains(&i) {
                self.insert([i; 3], V3::X, p)?
            } else {
                self.set(i, p)?;
                i
            };
            remap.insert(i, j);
        }
        for i in ids {
            self.g.faces[i] = self.g.faces[i].map(|v| remap[&v])
        }
        self.side_walls(
            rim.into_iter().map(|(a, b)| [a, b, remap[&b], remap[&a]]),
            wall_uv,
        )
    }
    fn bevel(&mut self, [a, b]: [usize; 2], width: Q, segments: usize) -> Result<()> {
        if !(1..=64).contains(&segments) || a == b || fan(&self.g, [a, b]).len() != 2 {
            return Err(bad(
                "bevel requires an interior manifold edge and 1..64 segments",
            ));
        }
        let find = |x, y| {
            self.g
                .faces
                .iter()
                .position(|&f| edges(f).contains(&(x, y)))
                .ok_or_else(|| bad("bevel requires an interior edge"))
        };
        let (i, j) = (find(a, b)?, find(b, a)?);
        let c = self
            .face(i)?
            .into_iter()
            .find(|&i| i != a && i != b)
            .unwrap();
        let d = self
            .face(j)?
            .into_iter()
            .find(|&i| i != a && i != b)
            .unwrap();
        let pa = self.xyz(a);
        let pb = self.xyz(b);
        let axis = (pb - pa)
            .try_normalize()
            .ok_or_else(|| bad("zero length bevel edge"))?;
        let across = |x: V3| (x - pa).reject_from_normalized(axis);
        let t = width / pa.distance(pb);
        if !(ZERO < t && t < MID)
            || across(self.xyz(c))
                .normalize()
                .dot(across(self.xyz(d)).normalize())
                < -(num(999999) / num(1000000))
        {
            return Err(bad("invalid bevel width or flat edge"));
        }
        let mut rail = |k| -> Result<[usize; 2]> {
            let q = self.xyz(k);
            let u = width / across(q).length();
            if !(ZERO < u && u < ONE) {
                return Err(bad("bevel width exceeds adjacent triangle altitude"));
            }
            let mut ids = [0; 2];
            for (i, s) in [t, ONE - t].into_iter().enumerate() {
                ids[i] = self.insert(
                    [a, b, k],
                    V3::new((ONE - s) * (ONE - u), s * (ONE - u), u),
                    pa.lerp(pb, s).lerp(q, u),
                )?
            }
            Ok(ids)
        };
        let [x, y] = rail(c)?;
        let [r, z] = rail(d)?;
        self.g.faces[i] = [a, x, c];
        self.g.faces[j] = [b, z, d];
        self.g
            .faces
            .extend([[x, y, c], [y, b, c], [z, r, d], [r, a, d]]);
        let mut previous = [x, y];
        for step in 1..=segments {
            let next = if step == segments {
                [r, z]
            } else {
                let u = num(step) / num(segments);
                let mut pair = [0; 2];
                for (k, (s, left, right)) in [(t, x, r), (ONE - t, y, z)].into_iter().enumerate() {
                    let guide = pa.lerp(pb, s);
                    let p = self
                        .xyz(left)
                        .lerp(guide, u)
                        .lerp(guide.lerp(self.xyz(right), u), u);
                    pair[k] = self.insert([left, right, left], V3::new(ONE - u, u, ZERO), p)?;
                }
                pair
            };
            self.g
                .faces
                .extend([[a, next[0], previous[0]], [b, previous[1], next[1]]]);
            self.wall([previous[0], next[0], next[1], previous[1]]);
            previous = next;
        }
        Ok(())
    }
    fn mirror(&mut self, n: V3, offset: Q) -> Result<()> {
        let n = n.try_normalize().ok_or_else(|| bad("zero mirror normal"))?;
        let refl = |v: V3| v - TWO * v.dot(n) * n;
        let w = self.world;
        let inv = w.inverse();
        let topo = &self.patch.topology;
        for (path, s) in self.attrs.iter().filter(|(k, _)| {
            k.ends_with("/NORMAL")
                || k.ends_with("/TANGENT")
                || k.starts_with("/targets/") && k.ends_with("/POSITION")
        }) {
            s.continuous(if path == "/attributes/TANGENT" { 4 } else { 3 })?;
            for &i in &self.r.free {
                let mut data = s.values(s.edited(i, path, &topo.added, Some(self.patch)))?;
                let p = V3::from_slice(&data);
                let mut q = if path.ends_with("/NORMAL") {
                    w.basis.transpose() * refl(inv.basis.transpose() * p)
                } else {
                    inv.transform_vector3(refl(w.transform_vector3(p)))
                };
                if path.starts_with("/attributes/") {
                    q = q
                        .try_normalize()
                        .ok_or_else(|| bad("invalid normal or tangent"))?;
                }
                data[..3].copy_from_slice(&q.to_array());
                if s.components == 4 {
                    if data[3].abs() != ONE {
                        return Err(bad(format!("invalid tangent handedness at {i}")));
                    }
                    data[3] = -data[3]
                }
                self.patch
                    .rows
                    .entry(path.clone())
                    .or_default()
                    .insert(i, s.pack(&data));
            }
        }
        for f in &mut self.g.faces {
            let count = f.iter().filter(|i| self.r.free.contains(i)).count();
            if count == 3 {
                f.swap(1, 2)
            } else if count > 0 {
                return Err(bad("mirror requires complete components"));
            }
        }
        for i in self.r.free.iter().copied().collect::<Vec<_>>() {
            self.set(i, refl(self.xyz(i)) + TWO * offset * n)?
        }
        Ok(())
    }
}

impl Surface<'_> {
    fn repair_weights(&mut self, vertices: Vec<usize>) -> Result<()> {
        let topo = &self.patch.topology;
        let attrs = &self.attrs;
        let sets = stream::skin_sets(attrs)?;
        if sets.is_empty() || vertices.is_empty() {
            return Err(bad("expected weighted vertices"));
        }
        for i in vertices {
            self.editable(i)?;
            let mut values = Vec::new();
            for j in 0..sets.len() {
                let path = format!("/attributes/WEIGHTS_{j}");
                let s = &attrs[&path];
                let row = s.values(s.edited(i, &path, &topo.added, Some(self.patch)))?;
                if row.iter().any(|v| *v < ZERO) {
                    return Err(bad("negative weights"));
                }
                values.extend(row)
            }
            let total = values.iter().copied().sum::<Q>();
            if total <= ZERO {
                return Err(bad("zero total weights require explicit joint assignment"));
            }
            let mut cumulative = ZERO;
            let mut previous = ZERO;
            for (j, chunk) in values.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let path = format!("/attributes/WEIGHTS_{j}");
                let s = &attrs[&path];
                for x in chunk.iter_mut() {
                    *x /= total;
                    if s.normalized {
                        let unit = if s.kind == 5121 { num(255) } else { num(65535) };
                        cumulative += *x;
                        let next = (cumulative * unit).round();
                        *x = (next - previous) / unit;
                        previous = next
                    }
                }
                self.patch
                    .rows
                    .entry(path)
                    .or_default()
                    .insert(i, s.pack(chunk));
            }
        }
        Ok(())
    }
    fn boundary(&self, ring: &[usize]) -> Result<()> {
        if ring.len() < 3 || ring.iter().collect::<BTreeSet<_>>().len() != ring.len() {
            return Err(bad("simple boundary ring required"));
        }
        let mut wanted = BTreeMap::new();
        for (i, &a) in ring.iter().enumerate() {
            self.editable(a)?;
            let b = ring[(i + 1) % ring.len()];
            wanted.insert(edge(a, b), (b, a, false));
        }
        for (x, y) in self.g.faces.iter().flat_map(|&f| edges(f)) {
            if let Some((b, a, seen)) = wanted.get_mut(&edge(x, y)) {
                if *seen || (*b, *a) != (x, y) {
                    return Err(bad(format!("need oriented open boundary {a}-{b}")));
                }
                *seen = true;
            }
        }
        if let Some(&(b, a, _)) = wanted.values().find(|p| !p.2) {
            return Err(bad(format!("missing boundary edge {a}-{b}")));
        }
        Ok(())
    }
    fn fill(&mut self, mut ring: Vec<usize>) -> Result<()> {
        self.boundary(&ring)?;
        let origin = self.xyz(ring[0]);
        let axis = ring
            .iter()
            .enumerate()
            .map(|(i, &a)| {
                (self.xyz(a) - origin).cross(self.xyz(ring[(i + 1) % ring.len()]) - origin)
            })
            .sum::<V3>()
            .try_normalize()
            .ok_or_else(|| bad("singular boundary"))?;
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let mut points = vec![];
        for &i in &ring {
            let q = self.xyz(i) - origin;
            if q.dot(axis).abs() > (num(1) / num(10000u128)) {
                return Err(bad("nonplanar fill requires explicit faces"));
            }
            points.push(V2::new(q.dot(u), q.dot(v)))
        }
        redline::simple(&points, true)?;
        while ring.len() > 3 {
            let n = ring.len();
            let mut ear = None;
            for j in 0..n {
                let f = [(j + n - 1) % n, j, (j + 1) % n];
                let [a, b, c] = f.map(|k| points[k]);
                if (b - a).perp_dot(c - a) <= ZERO {
                    continue;
                }
                if points.iter().enumerate().any(|(i, &p)| {
                    !f.contains(&i)
                        && (b - a).perp_dot(p - a) >= ZERO
                        && (c - b).perp_dot(p - b) >= ZERO
                        && (a - c).perp_dot(p - c) >= ZERO
                }) {
                    continue;
                }
                self.g.faces.push(f.map(|k| ring[k]));
                ear = Some(j);
                break;
            }
            let j = ear.ok_or_else(|| bad("no valid fill diagonal"))?;
            ring.remove(j);
            points.remove(j);
        }
        self.g.faces.push([ring[0], ring[1], ring[2]]);
        Ok(())
    }
    fn stroke(
        &mut self,
        brush: String,
        seed: usize,
        radius: Q,
        strength: Q,
        delta: Option<V3>,
    ) -> Result<()> {
        self.editable(seed)?;
        if radius <= ZERO || strength == ZERO {
            return Err(bad("positive stroke radius and nonzero strength required"));
        }
        let mut adjacent = vec![BTreeSet::new(); self.g.points.len()];
        let mut normals = vec![V3::ZERO; self.g.points.len()];
        for &f in &self.g.faces {
            let [a, b, c] = f.map(|i| self.xyz(i));
            let normal = (b - a).cross(c - a);
            for (i, j) in edges(f) {
                adjacent[i].insert(j);
                adjacent[j].insert(i);
                normals[i] += normal
            }
        }
        // Truncate the shortest-path search at the brush radius. No influence
        // travels through empty space, disconnected shells or protected stations.
        let mut dist = vec![Q::MAX; self.g.points.len()];
        dist[seed] = ZERO;
        let mut queue = VecDeque::from([seed]);
        while let Some(i) = queue.pop_front() {
            for &j in &adjacent[i] {
                let d = dist[i] + self.xyz(i).distance(self.xyz(j));
                if d < radius && d < dist[j] && self.r.free.contains(&j) {
                    dist[j] = d;
                    queue.push_back(j)
                }
            }
        }
        let mut out = vec![];
        for &i in &self.r.free {
            if dist[i] >= radius {
                continue;
            }
            let n = normals[i]
                .try_normalize()
                .ok_or_else(|| bad("invalid stroke normal"))?;
            let x = dist[i] / radius;
            let smooth = (ONE - x).powi(2) * (ONE + TWO * x);
            let p = self.xyz(i);
            let shift = match brush.as_str() {
                "grab" => delta.ok_or_else(|| bad("grab requires delta_mm"))? * smooth,
                "draw" => n * smooth * strength,
                "inflate" => n * (ONE - x * x).powi(2) * strength,
                "clay" => n * smooth * (TWO - smooth) * strength,
                "groove" => -n * strength * (ONE - x).powi(4),
                "crease" => {
                    ((self.xyz(seed) - p).reject_from_normalized(n) / radius - n)
                        * strength
                        * smooth
                        * (ONE - x)
                }
                "smooth" if (ZERO..=ONE).contains(&strength) => {
                    let mean = adjacent[i].iter().map(|&j| self.xyz(j)).sum::<V3>()
                        / num(adjacent[i].len());
                    (mean - p) * strength * smooth
                }
                _ => return Err(bad("unknown brush or invalid smoothing factor")),
            };
            out.push((i, p + shift))
        }
        for (i, p) in out {
            self.set(i, p)?
        }
        Ok(())
    }
    fn modify(&mut self, action: Edit) -> Result<()> {
        match action {
            Edit::AddFace { vertices } => {
                for i in vertices {
                    self.editable(i)?
                }
                self.g.faces.push(vertices)
            }
            Edit::InsertVertex {
                face,
                barycentric: b,
            } => {
                let f = self.face(face)?;
                if b.min_element() <= ZERO {
                    return Err(bad("need interior weights, use split_edge on boundary"));
                }
                let [a, x, y] = f;
                let q = self.xyz(a) * b.x + self.xyz(x) * b.y + self.xyz(y) * b.z;
                let m = self.insert(f, b, q)?;
                self.g.faces[face] = [a, x, m];
                self.g.faces.extend([[x, y, m], [y, a, m]])
            }
            Edit::DeleteFaces { faces } => self.drop_faces(&faces)?,
            Edit::DeleteVertices { vertices } => {
                for &v in &vertices {
                    self.editable(v)?
                }
                let ids: Vec<_> = self
                    .g
                    .faces
                    .iter()
                    .enumerate()
                    .filter_map(|(i, f)| f.iter().any(|p| vertices.contains(p)).then_some(i))
                    .collect();
                self.drop_faces(&ids)?
            }
            Edit::DeleteEdge { edge: e } => self.drop_faces(&fan(&self.g, e))?,
            Edit::Weld {
                keep,
                remove,
                tolerance_mm,
            } => self.merge(keep, remove, Some(tolerance_mm))?,
            Edit::MergeVertices { keep, remove } => self.merge(keep, remove, None)?,
            Edit::MergeEdges {
                first,
                second,
                tolerance_mm,
            } => {
                for pair in [first, second] {
                    if fan(&self.g, pair).len() != 1 {
                        return Err(bad("merge requires boundary edges"));
                    }
                }
                self.merge(first[0], second[1], Some(tolerance_mm))?;
                self.merge(first[1], second[0], Some(tolerance_mm))?
            }
            Edit::Reduce {
                edge: e,
                max_error_mm,
            } => {
                if fan(&self.g, e).is_empty() {
                    return Err(bad("missing collapse edge"));
                }
                self.merge(e[0], e[1], Some(max_error_mm))?
            }
            Edit::Fill { ring } => self.fill(ring)?,
            Edit::GridFill { ring, span } => self.grid_fill(ring, span)?,
            Edit::Bridge {
                first,
                second,
                segments,
            } => self.bridge(first, second, segments.unwrap_or(1))?,
            Edit::Solidify {
                faces,
                thickness_mm,
                wall_uv,
            } => self.solidify(faces, thickness_mm, wall_uv)?,
            Edit::Array {
                faces,
                count,
                delta_mm,
            } => self.array(faces, count, delta_mm)?,
            Edit::Extrude {
                faces,
                distance_mm,
                wall_uv,
            } if distance_mm != ZERO => self.lift(faces, ONE, distance_mm, wall_uv)?,
            Edit::Inset {
                faces,
                factor,
                wall_uv,
            } if factor > ZERO && factor < ONE => self.lift(faces, ONE - factor, ZERO, wall_uv)?,
            Edit::Bevel {
                edge,
                width_mm,
                segments,
            } => self.bevel(edge, width_mm, segments.unwrap_or(1))?,
            Edit::Cut { normal, offset_mm } | Edit::InsertLoop { normal, offset_mm } => {
                self.plane_cut(normal, offset_mm)?
            }
            Edit::Subdivide { faces } => self.refine(faces, None)?,
            Edit::Remesh {
                faces,
                max_edge_mm,
                max_splits,
            } => self.refine(faces, Some((max_edge_mm, max_splits)))?,
            Edit::Decimate {
                faces,
                target_triangles,
                max_error_mm,
            } => self.decimate(faces, target_triangles, max_error_mm)?,
            Edit::Mirror { normal, offset_mm } => self.mirror(normal, offset_mm)?,
            Edit::EdgeSlide { rails, factor } if factor > ZERO && factor < ONE => {
                let mut updates = BTreeMap::new();
                for [i, j] in rails {
                    self.editable(i)?;
                    if i == j
                        || fan(&self.g, [i, j]).is_empty()
                        || updates
                            .insert(i, self.xyz(i).lerp(self.xyz(j), factor))
                            .is_some()
                    {
                        return Err(bad("invalid edge slide rail"));
                    }
                }
                for (i, q) in updates {
                    self.set(i, q)?
                }
            }
            Edit::Stroke {
                brush,
                seed,
                radius_mm,
                strength_mm,
                delta_mm,
            } => self.stroke(brush, seed, radius_mm, strength_mm, delta_mm)?,
            Edit::RemoveDuplicateFaces { faces } => {
                let ids = face_set(&self.g, &faces)?;
                let canonical = |[a, b, c]: [usize; 3]| [a, b, c].min([b, c, a]).min([c, a, b]);
                let retained = self
                    .g
                    .faces
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !ids.contains(i))
                    .map(|(_, f)| canonical(*f))
                    .collect::<BTreeSet<_>>();
                for &i in &ids {
                    if !retained.contains(&canonical(self.face(i)?)) {
                        return Err(bad("cannot delete a unique oriented triangle"));
                    }
                }
                self.drop_faces(&faces)?;
            }
            Edit::FlipFaces { faces } => {
                for i in face_set(&self.g, &faces)? {
                    let [a, b, c] = self.face(i)?;
                    self.g.faces[i] = [a, c, b]
                }
            }
            Edit::RepairWeights { vertices } => self.repair_weights(vertices)?,
            Edit::RepairUv { set, values } => {
                let path = format!("/attributes/TEXCOORD_{set}");
                let s = self.attrs.get(&path).ok_or_else(|| bad("missing UV set"))?;
                if s.components != 2
                    || !(s.is_continuous() || s.normalized && matches!(s.kind, 5121 | 5123))
                {
                    return Err(bad("unsupported UV layout"));
                }
                for (i, q) in values {
                    self.editable(i)?;
                    if q.min_element() < ZERO || q.max_element() > ONE {
                        return Err(bad("expected normalized repair coordinates"));
                    }
                    self.patch
                        .rows
                        .entry(path.clone())
                        .or_default()
                        .insert(i, s.pack(&q.to_array()));
                }
            }
            Edit::SeparateEdge { edge, faces } => {
                let ids = face_set(&self.g, &faces)?;
                if edge[0] == edge[1] || fan(&self.g, edge).len() <= 2 {
                    return Err(bad("expected a nonmanifold edge"));
                }
                for &i in &ids {
                    let f = self.face(i)?;
                    if !edge.iter().all(|v| f.contains(v)) {
                        return Err(bad("unrelated edge fan"));
                    }
                }
                for vertex in edge {
                    let m = self.insert([vertex; 3], V3::X, self.xyz(vertex))?;
                    for &i in &ids {
                        self.g.faces[i] = self.g.faces[i].map(|v| if v == vertex { m } else { v });
                    }
                }
            }
            Edit::SeparateFan { vertex, faces } => {
                self.editable(vertex)?;
                let m = self.insert([vertex; 3], V3::X, self.xyz(vertex))?;
                for i in face_set(&self.g, &faces)? {
                    let f = self.face(i)?;
                    if !f.contains(&vertex) {
                        return Err(bad("unrelated fan face"));
                    }
                    self.g.faces[i] = f.map(|x| if x == vertex { m } else { x })
                }
            }
            Edit::RepairPositions { world_mm } => {
                for (i, p) in world_mm {
                    self.set(i, p)?
                }
            }
            _ => return Err(bad("invalid mesh operation or dimensions")),
        }
        Ok(())
    }
}

fn check_surface(g: &Geometry) -> Result<Value> {
    if g.faces.is_empty()
        || g.faces.iter().flatten().collect::<BTreeSet<_>>().len()
            != g.points.len() - g.removed.len()
    {
        return Err(bad("empty geometry or orphaned vertices"));
    }
    let audit = inspect(g);
    for k in ["degenerate", "nonmanifold", "flipped"] {
        if audit[k].as_array().unwrap().is_empty() {
            continue;
        }
        return Err(bad(format!("{k} after edit")).details(audit));
    }
    if !audit["self_hit"].is_null() {
        return Err(bad("self-intersection after edit").details(audit));
    }
    Ok(audit)
}
impl Session {
    fn topology(&mut self, action: Edit) -> Result<Value> {
        let rev = &self.current;
        let src = rev.src()?;
        let r = rev
            .region
            .as_ref()
            .ok_or_else(|| bad("select region first"))?;
        let key = r.key;
        let g = src.geometry(key, &rev.changes)?;
        if !g.indexed {
            return Err(bad("indexed triangles required"));
        }
        let world = src.world(key.node)?;
        let rebuild = |faces: Vec<usize>, remove: Vec<usize>| -> Result<Command> {
            for &i in &faces {
                if i >= g.faces.len() || g.faces[i].iter().any(|j| !r.free.contains(j)) {
                    return Err(bad("rebuild crosses locked faces"));
                }
            }
            Ok(Command::Rebuild {
                spec: serde_json::from_value(json!({"faces":faces,"remove":remove}))
                    .map_err(bad)?,
            })
        };
        match action {
            Edit::SplitEdge {
                edge: [a, b],
                t,
                seams,
            } => {
                if a == b || a >= g.points.len() || b >= g.points.len() {
                    return Err(bad("invalid split endpoints"));
                }
                let mut edges_to_split = BTreeSet::from([[a, b]]);
                if seams {
                    for &f in &g.faces {
                        for (i, j) in edges(f) {
                            for [x, y] in [[i, j], [j, i]] {
                                if g.points[x] == g.points[a] && g.points[y] == g.points[b] {
                                    edges_to_split.insert([x, y]);
                                }
                            }
                        }
                    }
                }
                let mut split = vec![];
                for edge in edges_to_split {
                    split.push(self.split(edge, t)?)
                }
                Ok(json!({"splits":split}))
            }
            Edit::Crease { edge: e, depth_mm } if depth_mm != ZERO => {
                let mut axis = V3::ZERO;
                for id in fan(&g, e) {
                    let [a, b, c] = g.faces[id].map(|j| world.transform_point3(g.points[j]));
                    axis += (b - a).cross(c - a)
                }
                let n = axis
                    .try_normalize()
                    .ok_or_else(|| bad("crease normal undefined"))?;
                let q =
                    world.transform_point3((g.points[e[0]] + g.points[e[1]]) * MID) - n * depth_mm;
                let id = g.points.len();
                let split = self.split(e, MID)?;
                self.step(Command::SetPositions {
                    world_mm: BTreeMap::from([(id, q)]),
                })?;
                Ok(split)
            }
            Edit::DissolveVertex { vertex } => {
                self.step(rebuild(fan(&g, [vertex, vertex]), vec![vertex])?)
            }
            Edit::DissolveEdge { edge: [a, b] } => {
                let i = g
                    .faces
                    .iter()
                    .position(|&f| edges(f).contains(&(a, b)))
                    .ok_or_else(|| bad("unknown edge"))?;
                let j = g
                    .faces
                    .iter()
                    .position(|&f| edges(f).contains(&(b, a)))
                    .ok_or_else(|| bad("need interior edge"))?;
                let c = g.faces[i]
                    .iter()
                    .find(|&&v| v != a && v != b)
                    .copied()
                    .ok_or_else(|| bad("degenerate face"))?;
                let d = g.faces[j]
                    .iter()
                    .find(|&&v| v != a && v != b)
                    .copied()
                    .ok_or_else(|| bad("degenerate face"))?;
                self.step(Command::Retopology {
                    faces: BTreeMap::from([(i, [c, a, d]), (j, [d, b, c])]),
                })
            }
            Edit::Retriangulate { faces } => self.step(rebuild(faces, vec![])?),
            Edit::MergeFaces { faces } | Edit::DissolveFaces { faces } => {
                let ids = face_set(&g, &faces)?;
                let mut rim = BTreeSet::new();
                let mut verts = BTreeSet::new();
                for i in ids {
                    verts.extend(g.faces[i]);
                    for (a, b) in edges(g.faces[i]) {
                        if !rim.remove(&(b, a)) {
                            rim.insert((a, b));
                        }
                    }
                }
                for (x, y) in rim {
                    verts.remove(&x);
                    verts.remove(&y);
                }
                self.step(rebuild(faces, verts.into_iter().collect())?)
            }
            action => {
                let mut region = r.clone();
                let mut patch = match rev.changes.get(&key) {
                    Some(p) => p.clone(),
                    None => Patch::default(),
                };
                let retain = matches!(
                    action,
                    Edit::Stroke { .. } | Edit::EdgeSlide { .. } | Edit::RepairPositions { .. }
                );
                let mut surface = Surface {
                    attrs: src.attributes(key, g.points.len() - patch.topology.added.len())?,
                    g,
                    r: &mut region,
                    patch: &mut patch,
                    world,
                    transfer: vec![],
                    report: json!({}),
                    cuts: vec![],
                };
                surface.modify(action)?;
                if retain {
                    let prev = src.geometry(key, &rev.changes)?;
                    for (id, &f) in prev.faces.iter().enumerate() {
                        let old = normal(&prev.points, f);
                        if old.length_squared() != ZERO
                            && old.dot(normal(&surface.g.points, f)) <= ZERO
                        {
                            return Err(bad(format!("triangle {id} collapsed or flipped")));
                        }
                    }
                }
                let Surface {
                    g,
                    transfer,
                    mut report,
                    cuts,
                    ..
                } = surface;
                patch.faces.clear();
                patch.topology.faces = Some(Arc::new(g.faces));
                let rev = self.revise();
                rev.changes.insert(key, patch);
                rev.region = Some(region);
                for (name, binding) in rev
                    .view
                    .bindings
                    .iter_mut()
                    .filter(|(_, b)| b.key == key && !cuts.is_empty())
                {
                    let closed = rev.view.lines[name].closed;
                    for chain in [&mut binding.vertices, &mut binding.back] {
                        for &(pair, id) in &cuts {
                            let n = if closed {
                                chain.len()
                            } else {
                                chain.len().saturating_sub(1)
                            };
                            if let Some(i) = (0..n)
                                .find(|&i| edge(chain[i], chain[(i + 1) % chain.len()]) == pair)
                            {
                                chain.insert(i + 1, id);
                            }
                        }
                    }
                }
                report["transfer"] = Value::Array(transfer);
                Ok(report)
            }
        }
    }
    pub(in crate::studio) fn mesh_edit(&mut self, action: Edit) -> Result<Value> {
        let prior = self.current.clone();
        let height = self.history.len();
        let key = prior
            .region
            .as_ref()
            .ok_or_else(|| bad("need an active region"))?
            .key;
        let before = prior.src()?.geometry(key, &prior.changes)?;
        // Only the pre-edit boundary status is needed. The full fan, BVH and
        // contact audit is performed once, on the resulting geometry.
        let closed = {
            let mut counts = BTreeMap::<_, usize>::new();
            for (a, b) in before.faces.iter().flat_map(|&f| edges(f)) {
                *counts.entry(edge(a, b)).or_default() += 1;
            }
            counts.values().all(|&n| n != 1)
        };
        let open = matches!(
            action,
            Edit::DeleteFaces { .. }
                | Edit::DeleteVertices { .. }
                | Edit::DeleteEdge { .. }
                | Edit::SeparateFan { .. }
                | Edit::SeparateEdge { .. }
        );
        let seams = matches!(
            action,
            Edit::SplitEdge { seams: true, .. } | Edit::SeparateFan { .. }
        );
        let mut out = self.topology(action)?;
        let rev = &self.current;
        let g = rev.src()?.geometry(key, &rev.changes)?;
        let audit = check_surface(&g)?;
        if closed && !open && !seams {
            if let Some(first) = out["wall_charts"]["first_duplicate"].as_u64() {
                // Check the closed surface before the newly generated normal/UV
                // splits. Only join exact copies introduced by this operation.
                let first = first as usize;
                let added = &rev.changes[&key].topology.added;
                let start = g.points.len() - added.len();
                let joined = Geometry {
                    points: vec![],
                    faces: g
                        .faces
                        .iter()
                        .map(|f| {
                            f.map(|v| {
                                if v < first {
                                    v
                                } else {
                                    added[v - start].source[0]
                                }
                            })
                        })
                        .collect(),
                    indexed: true,
                    removed: g.removed.clone(),
                };
                blockout::solid_at(&joined, &g.points[..first])?;
            } else {
                blockout::solid_at(&g, &g.points)?;
            }
        }
        for t in &rev.region.as_ref().unwrap().thickness {
            t.check(&g.points, rev.src()?.world(key.node)?)?
        }
        for (id, b) in rev.view.bindings.iter().filter(|(_, b)| b.key == key) {
            blockout::connected(&g, b, rev.view.line(id)?.closed).map_err(|e| e.part(id))?
        }
        let packed = rev.attribute_defects(key, json!({}))?;
        for k in ["invalid_weights", "degenerate_uv"] {
            if !packed[k].as_array().unwrap().is_empty() {
                return Err(bad(format!("{k} after edit")).details(packed));
            }
        }
        let changed: Vec<_> = g
            .points
            .iter()
            .enumerate()
            .filter(|(i, p)| !g.removed.contains(i) && before.points.get(*i) != Some(*p))
            .map(|(i, _)| i)
            .collect();
        if changed.is_empty()
            && before.faces == g.faces
            && before.removed == g.removed
            && prior.src()?.encode(&prior.changes)?.0 == rev.src()?.encode(&rev.changes)?.0
        {
            return Err(bad("edit produced no representable change"));
        }
        out["changed_vertices"] = json!(changed);
        out["removed"] = json!(g.removed);
        out["audit"] = audit;
        out["key"] = json!(key);
        let after = Arc::make_mut(&mut self.current);
        if let Some(patch) = after.changes.get(&key) {
            patch.topology.map_selections(
                key,
                before.points.len(),
                g.points.len(),
                &mut after.selections,
            )?;
        }
        self.history.truncate(height);
        self.history.push(prior);
        Ok(out)
    }
}
