//! Rebuild a disk in a local chart. Boundary vertices never move.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Insert {
    face: usize,
    barycentric: crate::fixed::V3,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rebuild {
    faces: Vec<usize>,
    #[serde(default)]
    insert: Vec<Insert>,
    #[serde(default)]
    remove: Vec<usize>,
}
#[derive(Clone)]
pub(crate) struct Vertex {
    pub point: V3,
    pub rows: BTreeMap<String, Vec<u8>>,
    pub source: [usize; 3],
    pub bary: V3,
}
#[derive(Default, Clone)]
pub(crate) struct Topology {
    pub added: Vec<Vertex>,
    pub removed: BTreeSet<usize>,
    pub faces: Option<Arc<Vec<[usize; 3]>>>,
    pub rounded: BTreeMap<String, BTreeSet<usize>>,
}
impl Topology {
    pub(in crate::studio) fn map_selections(
        &self,
        key: Key,
        old_len: usize,
        new_len: usize,
        named: &mut BTreeMap<String, Region>,
    ) -> Result<()> {
        let first = new_len - self.added.len();
        for r in named.values_mut().filter(|r| r.key == key) {
            if r.thickness
                .iter()
                .any(|t| t.pair.iter().any(|id| self.removed.contains(id)))
            {
                return Err(bad("cannot remove a named thickness station"));
            }
            for (i, v) in self.added.iter().enumerate().skip(old_len - first) {
                let inherits = |ids: &BTreeSet<usize>| {
                    v.source
                        .iter()
                        .zip(v.bary.to_array())
                        .all(|(j, w)| w == ZERO || ids.contains(j))
                };
                if inherits(&r.selected) {
                    r.selected.insert(first + i);
                }
                if inherits(&r.free) {
                    r.free.insert(first + i);
                }
            }
            r.selected.retain(|i| !self.removed.contains(i));
            r.free.retain(|i| !self.removed.contains(i));
        }
        Ok(())
    }
    pub(in crate::studio) fn remap(&self, slots: usize) -> BTreeMap<usize, usize> {
        let active = slots - self.removed.len();
        (active..slots)
            .filter(|i| !self.removed.contains(i))
            .zip(self.removed.range(..active).copied())
            .collect()
    }
}
fn boundary(faces: &[[usize; 3]]) -> Result<BTreeSet<(usize, usize)>> {
    let mut set = BTreeSet::new();
    for &f in faces {
        for e in edges(f) {
            if !set.insert(e) {
                return Err(bad("nonmanifold or inconsistently oriented patch"));
            }
        }
    }
    Ok(set
        .iter()
        .filter(|&&(a, b)| !set.contains(&(b, a)))
        .copied()
        .collect())
}
impl Rebuild {
    pub(crate) fn apply(
        self,
        src: &Source,
        mut g: Geometry,
        r: &mut Region,
        c: &mut Patch,
        named: &mut BTreeMap<String, Region>,
    ) -> Result<Value> {
        let old_len = g.points.len();
        let ids: BTreeSet<_> = self.faces.iter().copied().collect();
        if !g.indexed || ids.is_empty() || ids.len() != self.faces.len() {
            return Err(bad("rebuild needs distinct indexed faces"));
        }
        let old = ids
            .iter()
            .map(|&i| {
                g.faces
                    .get(i)
                    .copied()
                    .ok_or_else(|| bad(format!("unknown face {i}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut vertices: BTreeSet<_> = old.iter().flatten().copied().collect();
        if !vertices.is_subset(&r.selected) {
            return Err(bad("patch extends outside selected region"));
        }
        let rim = boundary(&old)?;
        let links: BTreeMap<_, _> = rim.iter().copied().collect();
        if links.len() != rim.len()
            || rim.len() < 3
            || vertices.len() + old.len() != 1 + (rim.len() + old.len() * 3) / 2
        {
            return Err(bad("rebuild requires a manifold disk"));
        }
        let first = rim.first().unwrap().0;
        let mut path = vec![];
        let mut v = first;
        loop {
            path.push(v);
            v = *links.get(&v).ok_or_else(|| bad("broken patch boundary"))?;
            if v == first {
                break;
            }
            if path.len() >= rim.len() {
                return Err(bad("non-simple boundary"));
            }
        }
        if path.len() != rim.len() {
            return Err(bad("multiple boundary loops"));
        }
        use crate::fixed::{ONE, V2, V3, ZERO, q};
        let normal = |points: &[V3], f: [usize; 3]| {
            let [a, b, c] = f.map(|i| points[i]);
            (b - a).cross(c - a)
        };
        let axis = old
            .iter()
            .map(|&f| normal(&g.points, f))
            .sum::<V3>()
            .try_normalize()
            .ok_or_else(|| bad("no stable patch normal"))?;
        if old.iter().any(|&f| normal(&g.points, f).dot(axis) <= ZERO) {
            return Err(bad("folded patch: split into smaller charts"));
        }
        for &i in &vertices {
            if !links.contains_key(&i) && !r.free.contains(&i) {
                return Err(bad(format!("locked interior vertex {i}")));
            }
        }
        let streams = src.attributes(r.key, g.points.len() - c.topology.added.len())?;
        let mut inserted = vec![];
        let mut transfers = vec![];
        for input in self.insert {
            let b = input.barycentric;
            if !ids.contains(&input.face)
                || b.min_element() < ZERO
                || (b.element_sum() - ONE).abs() > ONE / q(10_000_000)
            {
                return Err(bad(
                    "insert requires a selected face and nonnegative barycentric coordinates summing to 1",
                ));
            }
            let b = b / b.element_sum();
            let f = g.faces[input.face];
            for k in 0..3 {
                if b[k] == ZERO && rim.contains(&(f[(k + 1) % 3], f[(k + 2) % 3])) {
                    return Err(bad("cannot split a boundary edge"));
                }
            }
            let mut discarded = ZERO;
            let rows = stream::transfer(&streams, c, f, b, &mut discarded)?;
            if discarded > ZERO {
                return Err(bad("rebuild exceeds joint influence budget")
                    .details(json!({"face":input.face,"discarded_weight":discarded})));
            }
            transfers.push(json!({"vertex":g.points.len(),"source_face":input.face,"source_vertices":f,"barycentric":b,"discarded_weight":discarded}));
            let p = f
                .into_iter()
                .zip(b.to_array())
                .map(|(i, w)| g.points[i] * w)
                .sum::<V3>();
            let point = (p / q(1000)) * q(1000);
            let id = g.points.len();
            g.points.push(point);
            c.topology.added.push(Vertex {
                point,
                rows,
                source: f,
                bary: b,
            });
            vertices.insert(id);
            inserted.push(id);
        }
        let topo = &mut c.topology;
        for &i in &self.remove {
            if links.contains_key(&i)
                || !r.free.contains(&i)
                || !vertices.remove(&i)
                || r.thickness.iter().any(|t| t.pair.contains(&i))
            {
                return Err(bad(format!(
                    "cannot delete boundary, locked, constrained or absent vertex {i}"
                )));
            }
            topo.removed.insert(i);
            c.positions.remove(&i);
            r.free.remove(&i);
            r.selected.remove(&i);
        }
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let project = |i: usize| {
            let p = g.points[i] - g.points[first];
            V2::new(p.dot(u), p.dot(v))
        };
        let ordered: Vec<_> = vertices.iter().copied().collect();
        let coords = ordered.iter().map(|&i| project(i)).collect::<Vec<_>>();
        let constraints = rim
            .iter()
            .map(|&(a, b)| {
                [
                    ordered.binary_search(&a).unwrap(),
                    ordered.binary_search(&b).unwrap(),
                ]
            })
            .collect();
        let mut new = vec![];
        for (t, _) in crate::planar::triangulate(&coords, &constraints).map_err(bad)? {
            let f = t.map(|i| ordered[i]);
            if normal(&g.points, f).dot(axis) <= ZERO {
                return Err(bad("degenerate or flipped rebuilt triangle"));
            }
            new.push(f);
        }
        if boundary(&new)? != rim
            || new.iter().flatten().copied().collect::<BTreeSet<_>>() != vertices
        {
            return Err(bad(
                "rebuild changed oriented boundary or orphaned vertices",
            ));
        }
        let directed: BTreeSet<_> = new.iter().flat_map(|&f| edges(f)).collect();
        for (id, &f) in g.faces.iter().enumerate() {
            if !ids.contains(&id)
                && (edges(f).iter().any(|e| directed.contains(e))
                    || f.iter().any(|i| topo.removed.contains(i)))
            {
                return Err(bad(format!("conflict with unselected face {id}")));
            }
        }
        r.free.extend(&inserted);
        r.selected.extend(&inserted);
        // Keep unaffected slots. On shrink only tail faces fill vacant slots.
        let mut slots: Vec<_> = ids.iter().copied().collect();
        let prior = g.faces.len();
        for (&id, &f) in slots.iter().zip(&new) {
            g.faces[id] = f
        }
        let mut moved = BTreeMap::new();
        if slots.len() > new.len() {
            let len = prior + new.len() - slots.len();
            let holes: BTreeSet<_> = slots.drain(new.len()..).collect();
            for (&hole, tail) in holes
                .range(..len)
                .zip((len..prior).filter(|i| !holes.contains(i)))
            {
                g.faces[hole] = g.faces[tail];
                moved.insert(tail, hole);
                if let Some(s) = slots.iter_mut().find(|s| **s == tail) {
                    *s = hole
                }
            }
            g.faces.truncate(len)
        } else {
            g.faces.extend(&new[slots.len()..]);
            slots.extend(prior..g.faces.len());
        }
        c.faces.clear();
        let report = json!({"inserted":inserted,"transfer":transfers,"removed":self.remove,"rebuilt_faces":slots,"moved_faces":moved,
        "count":g.points.len()-topo.removed.len(),"triangles":g.faces.len(),"boundary_edges":rim.len()});
        topo.map_selections(r.key, old_len, g.points.len(), named)?;
        topo.faces = Some(Arc::new(g.faces));
        Ok(report)
    }
}
