//! Conforming refinement works on a frozen set of edges per round. Distinct
//! seam slots get independent rows, with the same geometric split parameter.
use super::*;

type Marks = BTreeMap<[usize; 2], Q>;
impl Surface<'_> {
    pub(super) fn plane_cut(&mut self, normal: V3, offset: Q) -> Result<()> {
        let n = normal
            .try_normalize()
            .ok_or_else(|| bad("zero cut normal"))?;
        let mut marks = Marks::new();
        let mut distances = BTreeMap::new();
        for &f in &self.g.faces {
            if !f.iter().all(|v| self.r.selected.contains(v)) {
                continue;
            }
            for (x, y) in edges(f) {
                let pair = edge(x, y);
                let [a, b] = pair.map(|i| {
                    *distances
                        .entry(i)
                        .or_insert_with(|| n.dot(self.xyz(i)) - offset)
                });
                if !a.is_finite() || !b.is_finite() {
                    return Err(bad("cut distance outside fixed range"));
                }
                if (a < ZERO && b > ZERO) || (a > ZERO && b < ZERO) {
                    marks.insert(pair, a / (a - b));
                }
            }
        }
        if marks.is_empty() {
            return Err(bad("cut misses editable faces"));
        }
        self.split_round(marks, &mut BTreeSet::new(), usize::MAX)
    }

    pub(super) fn refine(&mut self, faces: Vec<usize>, budget: Option<(Q, usize)>) -> Result<()> {
        if let Some((length, limit)) = budget
            && (length <= ZERO || !(1..=1_000_000).contains(&limit))
        {
            return Err(bad(
                "remesh needs positive max_edge_mm and 1..1000000 max_splits",
            ));
        }
        let mut active = face_set(&self.g, &faces)?;
        let mut rounds = 0usize;
        loop {
            let mut marks = Marks::new();
            let mut longest = ZERO;
            for &i in &active {
                for (a, b) in edges(self.g.faces[i]) {
                    if let Some((length, _)) = budget {
                        let d = self
                            .world
                            .transform_vector3(self.g.points[b] - self.g.points[a])
                            .length();
                        if !d.is_finite() {
                            return Err(bad("edge length outside fixed range"));
                        }
                        longest = longest.max(d);
                        if d <= length {
                            continue;
                        }
                    }
                    marks.insert(edge(a, b), MID);
                }
            }
            if marks.is_empty() {
                self.report["max_edge_mm"] = json!(longest);
                break;
            }
            self.split_round(marks, &mut active, budget.map_or(usize::MAX, |b| b.1))?;
            rounds += 1;
            if budget.is_none() {
                break;
            }
        }
        self.report["rounds"] = json!(rounds);
        self.report["patch_triangles"] = json!(active.len());
        Ok(())
    }

    fn split_round(
        &mut self,
        mut marks: Marks,
        active: &mut BTreeSet<usize>,
        max_splits: usize,
    ) -> Result<()> {
        // Canonicalize positions, not attribute rows. If the other side of a
        // seam is locked out of the selection, reject rather than opening a T.
        let mut geometric = BTreeMap::new();
        for (&[a, b], &t) in &marks {
            let (p, q) = (self.g.points[a], self.g.points[b]);
            geometric.insert((p, q), t);
            geometric.insert((q, p), ONE - t);
        }
        let mut fans = BTreeMap::<[usize; 2], Vec<(usize, [usize; 3])>>::new();
        let mut touched = BTreeSet::new();
        for (i, &f) in self.g.faces.iter().enumerate() {
            for (x, y) in edges(f) {
                let pair @ [a, b] = edge(x, y);
                let Some(&t) = geometric.get(&(self.g.points[a], self.g.points[b])) else {
                    continue;
                };
                if f.iter().any(|v| !self.r.selected.contains(v)) {
                    return Err(bad(format!(
                        "edge {a}-{b} has an unselected incident face {i}; include both sides of seams"
                    )));
                }
                marks.insert(pair, t);
                fans.entry(pair).or_default().push((i, f));
                touched.insert(i);
            }
        }
        if self.cuts.len() + marks.len() > max_splits {
            return Err(bad("remesh exceeds max_splits").details(json!({"completed":self.cuts.len(),"required_next_round":marks.len(),"max_splits":max_splits})));
        }
        let mut inserted = BTreeMap::new();
        let mut splits = Vec::with_capacity(marks.len());
        for (pair @ [a, b], t) in marks {
            let incident = &fans[&pair];
            if !(1..=2).contains(&incident.len()) || !(ZERO < t && t < ONE) {
                return Err(bad(format!("invalid split at edge {a}-{b}")));
            }
            let f = incident[0].1;
            let bary = V3::from_array(f.map(|v| {
                if v == a {
                    ONE - t
                } else if v == b {
                    t
                } else {
                    ZERO
                }
            }));
            let p = self.g.points[a].lerp(self.g.points[b], t);
            let id = self.insert_local(f, bary, p)?;
            inserted.insert(pair, id);
            self.cuts.push((pair, id));
            splits.push(json!({"inserted":id,"edge":pair,"t":t,"source_faces":incident,"barycentric":bary,"discarded_weight":ZERO}));
        }
        for i in touched {
            let mut f = self.g.faces[i];
            let mut cuts = edges(f).map(|(a, b)| inserted.get(&edge(a, b)).copied());
            // Rotate until the one or two cut edges are consecutive at front.
            if let Some(k) = (0..3).find(|&k| cuts[k].is_some() && cuts[(k + 2) % 3].is_none()) {
                f.rotate_left(k);
                cuts.rotate_left(k);
            }
            let [a, b, c] = f;
            let mut triangles = [[0; 3]; 4];
            let count = match cuts {
                [Some(x), None, None] => {
                    triangles[..2].copy_from_slice(&[[a, x, c], [x, b, c]]);
                    2
                }
                [Some(x), Some(y), None] => {
                    let distance = |u: usize, v: usize| {
                        self.world
                            .transform_vector3(self.g.points[u] - self.g.points[v])
                            .length_squared()
                    };
                    let pair = if distance(a, y) <= distance(x, c) {
                        [[a, x, y], [a, y, c]]
                    } else {
                        [[a, x, c], [x, y, c]]
                    };
                    triangles[..3].copy_from_slice(&[[x, b, y], pair[0], pair[1]]);
                    3
                }
                [Some(x), Some(y), Some(z)] => {
                    triangles = [[a, x, z], [b, y, x], [c, z, y], [x, y, z]];
                    4
                }
                _ => unreachable!(),
            };
            let n = normal(&self.g.points, f);
            if triangles[..count]
                .iter()
                .any(|&new| normal(&self.g.points, new).dot(n) <= ZERO)
            {
                return Err(bad(format!(
                    "refinement collapses face {i} at storage precision"
                )));
            }
            let next = self.g.faces.len();
            self.g.faces[i] = triangles[0];
            self.g.faces.extend_from_slice(&triangles[1..count]);
            if active.contains(&i) {
                active.extend(next..self.g.faces.len());
            }
        }
        if let Some(list) = self.report.get_mut("splits") {
            list.as_array_mut().unwrap().append(&mut splits);
        } else {
            self.report["splits"] = Value::Array(splits);
        }
        Ok(())
    }

    // Remove independent interior fans only. Both surfaces are graphs over
    // the same rim, so the width of their shared normal slab bounds geometric
    // error in both directions. No sequential error accumulation is hidden.
    pub(super) fn decimate(&mut self, faces: Vec<usize>, target: usize, limit: Q) -> Result<()> {
        let ids = face_set(&self.g, &faces)?;
        if limit < ZERO
            || target == 0
            || target >= ids.len()
            || !(ids.len() - target).is_multiple_of(2)
        {
            return Err(bad(
                "decimate needs a nonnegative error and a smaller positive target reachable by two-face reductions",
            ));
        }
        let mut fans = BTreeMap::<usize, Vec<usize>>::new();
        let mut blocked = BTreeSet::new();
        let mut existing = BTreeSet::new();
        for (i, &f) in self.g.faces.iter().enumerate() {
            if ids.contains(&i) {
                self.face(i)?;
                for v in f {
                    fans.entry(v).or_default().push(i);
                }
            } else {
                blocked.extend(f);
            }
            for (a, b) in edges(f) {
                existing.insert(edge(a, b));
            }
        }
        for t in &self.r.thickness {
            blocked.extend(t.pair);
        }
        let mut holes = BTreeSet::new();
        let mut errors = Vec::new();
        let mut bound = ZERO;
        for (v, fan) in fans {
            if blocked.contains(&v) || fan.len() < 3 {
                continue;
            }
            let mut links = BTreeMap::new();
            for &i in &fan {
                let f = self.g.faces[i];
                let k = f.iter().position(|&id| id == v).unwrap();
                links.insert(f[(k + 1) % 3], (f[(k + 2) % 3], i));
            }
            if links.len() != fan.len() || links.values().any(|(b, _)| !links.contains_key(b)) {
                continue;
            }
            let p = self.xyz(v);
            let axis = links
                .iter()
                .map(|(&a, &(b, _))| (self.xyz(a) - p).cross(self.xyz(b) - p))
                .sum::<V3>();
            let Some(axis) = axis.try_normalize() else {
                continue;
            };
            let mut lo = ZERO;
            let mut hi = ZERO;
            let mut valid = true;
            for (&a, &(b, _)) in &links {
                let h = (self.xyz(a) - p).dot(axis);
                lo = lo.min(h);
                hi = hi.max(h);
                let n = (self.xyz(a) - p).cross(self.xyz(b) - p);
                if !h.is_finite()
                    || n.dot(axis) <= ZERO
                    || n.dot(axis).powi(2) * num(4) < n.length_squared() * num(3)
                {
                    valid = false;
                    break;
                }
            }
            let error = hi - lo;
            if !valid || error > limit {
                continue;
            }
            let keep = links
                .keys()
                .copied()
                .filter(|&k| {
                    // Conservatively protect discontinuities, including morph and
                    // custom rows: collapsing onto another label is not permitted.
                    self.attrs.iter().all(|(path, s)| {
                        path == POSITION
                            || s.edited(k, path, &self.patch.topology.added, Some(self.patch))
                                == s.edited(v, path, &self.patch.topology.added, Some(self.patch))
                    }) && links.iter().all(|(&a, &(b, _))| {
                        if a == k || b == k {
                            return true;
                        }
                        if links[&k].0 != a && links[&a].0 != k && existing.contains(&edge(k, a)) {
                            return false;
                        }
                        let n = (self.xyz(a) - self.xyz(k)).cross(self.xyz(b) - self.xyz(k));
                        n.dot(axis) > ZERO
                            && n.dot(axis).powi(2) * num(4) >= n.length_squared() * num(3)
                    })
                })
                .min_by_key(|&k| (p.distance_squared(self.xyz(k)), k));
            let Some(keep) = keep else { continue };
            for (&a, &(b, i)) in &links {
                blocked.insert(a);
                if a == keep || b == keep {
                    holes.insert(i);
                } else {
                    self.g.faces[i] = [keep, a, b];
                    existing.insert(edge(keep, a));
                    existing.insert(edge(keep, b));
                }
            }
            self.remove(v)?;
            bound = bound.max(error);
            errors.push(json!({"remove":v,"keep":keep,"error_bound_mm":error}));
            if ids.len() - holes.len() == target {
                break;
            }
        }
        let actual = ids.len() - holes.len();
        if actual != target {
            return Err(bad(
                "decimate target blocked by boundary, feature, attribute or error constraints",
            )
            .details(json!({"reachable_triangles":actual,"target_triangles":target})));
        }
        let mut i = 0;
        self.g.faces.retain(|_| {
            i += 1;
            !holes.contains(&(i - 1))
        });
        self.report = json!({"collapses":errors,"patch_triangles":actual,"error_bound_mm":bound});
        Ok(())
    }
}
