use super::*;
use topology::{contour, crease, uv_orientation};

#[derive(Clone, Default)]
pub(super) struct Feature {
    pub lock: Option<&'static str>,
    pub contour: u8,
    pub twin: Option<usize>,
    pub component: usize,
    pub radius2: I512,
    pub planes: Matrix3,
}

pub(super) struct Component {
    pub remaining: usize,
    pub floor: usize,
}

pub(super) fn span_limit(span2: I512, count: usize) -> I512 {
    span2 >> if count > 16 { 4u32 } else { 2u32 }
}

pub(super) fn protect_materials(mesh: &mut [Surface<'_>]) {
    if mesh.len() < 2 {
        return;
    }
    let mut owner = BTreeMap::new();
    for s in mesh.iter() {
        for (v, ring) in s.incident.iter().enumerate() {
            if !ring.is_empty() {
                let first = owner.entry(s.points[v]).or_insert(s.primitive);
                if *first != s.primitive {
                    *first = usize::MAX;
                }
            }
        }
    }
    for s in mesh {
        for (v, f) in s.features.iter_mut().enumerate() {
            if !s.incident[v].is_empty()
                && owner[&s.points[v]] == usize::MAX
                && f.lock != Some("non_manifold")
            {
                f.lock = Some("material_boundary");
            }
        }
    }
}

impl Surface<'_> {
    // Separate index islands have independent scale and survival budgets. In
    // particular a large body must not buy permission to erase a small fitting.
    fn components(&mut self) -> Result<()> {
        let mut visited = vec![false; self.points.len()];
        let mut island = vec![];
        for first in 0..self.points.len() {
            if visited[first] || self.incident[first].is_empty() {
                continue;
            }
            island.clear();
            island.push(first);
            visited[first] = true;
            let mut lo = self.points[first];
            let mut hi = lo;
            let mut extrema = [first; 6];
            let mut corners = 0;
            let mut i = 0;
            while i < island.len() {
                let a = island[i];
                i += 1;
                let p = self.points[a];
                for axis in 0..3 {
                    if p[axis] < lo[axis] {
                        extrema[axis] = a;
                    }
                    if p[axis] > hi[axis] {
                        extrema[axis + 3] = a;
                    }
                }
                lo = lo.min(p);
                hi = hi.max(p);
                corners += self.incident[a].len();
                for &t in &self.incident[a] {
                    for b in self.faces[t] {
                        if !visited[b] {
                            visited[b] = true;
                            island.push(b);
                        }
                    }
                }
            }
            let count = corners / 3;
            let span2 = distance_squared(lo, hi)?;
            // At most two local sample spacings, and at most a quarter of
            // the island diagonal (half for coarse patches). This secondary
            // bound is independent of an optional absolute metre budget.
            let cap = span_limit(span2, count);
            for &a in &island {
                let mut nearest = span2;
                for &t in &self.incident[a] {
                    let f = self.faces[t];
                    let b = f[(f.iter().position(|&v| v == a).unwrap() + 1) % 3];
                    nearest = nearest.min(distance_squared(self.points[a], self.points[b])?);
                }
                let feature = &mut self.features[a];
                feature.component = self.components.len();
                feature.radius2 = if nearest < (cap >> 2u32) {
                    nearest << 2u32
                } else {
                    cap
                };
            }
            for v in extrema {
                self.features[v].lock.get_or_insert("component_extremum");
            }
            self.components.push(Component {
                remaining: count,
                floor: count.min(6).max(count.div_ceil(4)),
            });
        }
        Ok(())
    }

    pub(super) fn protect(&mut self, normals: &[V3]) -> Result<()> {
        let mut ends = vec![None; self.points.len()];
        let mut borders = BTreeMap::<V3, Vec<usize>>::new();
        let mut links = vec![];
        for (a, ring) in self.incident.iter().enumerate() {
            if ring.is_empty() {
                continue;
            }
            links.clear();
            let feature = &mut self.features[a];
            for &t in ring {
                let f = self.faces[t];
                let k = f.iter().position(|&v| v == a).unwrap();
                links.push((f[(k + 1) % 3], f[(k + 2) % 3], t));
                let n = normals[t];
                // Sum of squared distances to the original incident planes,
                // evaluated about the source vertex rather than world zero.
                feature.planes +=
                    Matrix3::from_cols(n * n.x, n * n.y, n * n.z) * (ONE / n.length_squared());
            }
            // Exactly one directed cycle or open chain. Repeated in/out
            // edges, bow ties and disconnected fans cannot be either endpoint.
            let mut head = None;
            let mut tail = None;
            for &(x, y, t) in &links {
                if links.iter().filter(|l| l.0 == x || l.1 == y).count() != 1 {
                    feature.lock = Some("non_manifold");
                    break;
                }
                if let Some(&(_, _, u)) = links.iter().find(|l| l.1 == x) {
                    feature.contour |= contour(normals[t], normals[u]);
                    if crease(normals[t], normals[u]) {
                        feature.lock = Some("feature_edge");
                    }
                    if self.uv.iter().any(|uv| {
                        uv_orientation(uv, self.faces[t]) != uv_orientation(uv, self.faces[u])
                    }) {
                        feature.lock = Some("uv_seam");
                    }
                } else if head.replace(x).is_some() {
                    feature.lock = Some("non_manifold");
                    break;
                }
                if !links.iter().any(|l| l.0 == y) {
                    tail = Some(y);
                }
            }
            if feature.lock == Some("non_manifold") {
                continue;
            }
            let start = head.unwrap_or(links[0].0);
            let mut next = start;
            let mut length = 0;
            while let Some(link) = links.iter().find(|l| l.0 == next) {
                next = link.1;
                length += 1;
                if next == start {
                    break;
                }
            }
            if length != links.len() || (head.is_none() && length < 3) {
                feature.lock = Some("non_manifold");
            } else if let (Some(x), Some(y)) = (head, tail) {
                feature.contour = 7;
                ends[a] = Some([x, y]);
                borders.entry(self.points[a]).or_default().push(a);
                feature.lock.get_or_insert("open_or_material_boundary");
            }
        }
        // Only simplify a split seam synchronously on BOTH charts. Rows are
        // never welded. Ambiguous junctions and unmatched/material edges stay.
        for pair in borders.values() {
            let &[a, b] = pair.as_slice() else { continue };
            let ([x, y], [u, v]) = (ends[a].unwrap(), ends[b].unwrap());
            if self.points[x] != self.points[v]
                || self.points[y] != self.points[u]
                || self.deformation.iter().any(|&i| {
                    let s = &self.attributes[i].stream;
                    s.row(a) != s.row(b)
                })
            {
                continue;
            }
            for (i, j) in [(a, b), (b, a)] {
                let feature = &mut self.features[i];
                feature.twin = Some(j);
                if feature.lock == Some("open_or_material_boundary") {
                    feature.lock = None;
                }
            }
        }
        self.components()
    }
}
