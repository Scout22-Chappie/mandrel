use super::*;

type Tri = [usize; 3];

impl Solution {
    // Keep directed boundary order. A boundary edge that has been replaced
    // must disappear from both meshes; the old endpoints are not moved.
    pub(in crate::studio::fillet) fn rim(&self, d: &Disk<'_>) -> BTreeSet<(usize, usize)> {
        let mut rim: BTreeSet<_> = perimeter(&d.ids).collect();
        for &[a, b, m] in &self.splits {
            let (x, y) = if rim.remove(&(a, b)) {
                (a, b)
            } else if rim.remove(&(b, a)) {
                (b, a)
            } else {
                continue;
            };
            rim.insert((x, m));
            rim.insert((m, y));
        }
        rim
    }
    // Return original face and children in solver index space. Retriangulate
    // only immediate incident faces, including ones touching two cut edges.
    pub(in crate::studio::fillet) fn neighbours(
        &self,
        g: &Geometry,
        d: &Disk<'_>,
    ) -> Result<Vec<(usize, Vec<Tri>)>> {
        if self.splits.is_empty() {
            return Ok(Vec::new());
        }
        let mut split = BTreeMap::new();
        let mut rim: BTreeSet<_> = perimeter(&d.ids).map(|(a, b)| pair(a, b)).collect();
        for &[a, b, m] in &self.splits {
            if rim.remove(&pair(a, b)) {
                split.insert(pair(a, b), m);
                rim.insert(pair(a, m));
                rim.insert(pair(m, b));
            }
        }
        if split.is_empty() {
            return Ok(Vec::new());
        }
        let mut result = vec![];
        let mut seen = BTreeSet::new();
        let cut = |f: Tri| {
            edges([0, 1, 2])
                .into_iter()
                .filter_map(|(i, j)| split.get(&pair(f[i], f[j])).map(|&m| (m, i, j)))
                .min()
        };
        for (id, &face) in g.faces.iter().enumerate() {
            if d.remove.contains(&id) || cut(face).is_none() {
                continue;
            }
            let [a, b, c] = face.map(|v| g.points[v]);
            let normal = (b - a).cross(c - a);
            let mut pending = vec![face];
            let mut children = vec![];
            while let Some(f) = pending.pop() {
                if let Some((m, i, j)) = cut(f) {
                    if !seen.insert(m) {
                        return Err(unsolved("non-manifold incident rim"));
                    }
                    let k = 3 - i - j;
                    pending.push([m, f[j], f[k]]);
                    pending.push([f[i], m, f[k]]);
                } else {
                    let [x, y, z] = f.map(|v| self.patch.point(g, v));
                    if (y - x).cross(z - x).dot(normal) <= ZERO {
                        return Err(Error::new(
                            "fillet_topology_invalid",
                            "projected rim split folds adjacent support",
                        )
                        .details(json!({"face":id,"vertices":f})));
                    }
                    children.push(f);
                }
            }
            result.push((id, children));
        }
        if seen.len() != split.len() {
            return Err(unsolved("missing incident face at refined rim"));
        }
        Ok(result)
    }
}
