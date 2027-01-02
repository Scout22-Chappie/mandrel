//! Surface construction in world millimetres. New rows are taken from live
//! vertices, never from an unedited copy of the source primitive.
use super::*;

impl Surface<'_> {
    pub(super) fn array(&mut self, faces: Vec<usize>, count: usize, delta: V3) -> Result<()> {
        if !(2..=4096).contains(&count) || delta == V3::ZERO {
            return Err(bad("array needs 2..4096 elements and a nonzero delta_mm"));
        }
        let ids = face_set(&self.g, &faces)?;
        let mut vertices = BTreeSet::new();
        for &i in &ids {
            vertices.extend(self.face(i)?);
        }
        if vertices.len().saturating_mul(count - 1) > 1_000_000 {
            return Err(bad("array exceeds one million new vertices"));
        }
        let step = self.world.inverse().transform_vector3(delta);
        let mut copies = Vec::with_capacity(count - 1);
        let mut map = BTreeMap::new();
        for index in 1..count {
            let start = self.g.points.len();
            let first = self.g.faces.len();
            for &v in &vertices {
                let p = self.g.points[v] + step * num(index);
                let id = self.insert_local([v; 3], V3::X, p)?;
                map.insert(v, id);
            }
            for &i in &ids {
                let tri = self.g.faces[i].map(|v| map[&v]);
                self.g.faces.push(tri);
            }
            copies.push(json!({"index":index,"first_vertex":start,"first_face":first}));
        }
        self.report["copies"] = Value::Array(copies);
        Ok(())
    }

    pub(super) fn solidify(
        &mut self,
        faces: Vec<usize>,
        thickness: Q,
        wall_uv: Option<[V2; 2]>,
    ) -> Result<()> {
        if thickness <= ZERO {
            return Err(bad("solidify requires positive thickness_mm"));
        }
        let ids = face_set(&self.g, &faces)?;
        let mut normals = BTreeMap::<usize, V3>::new();
        let mut directed = BTreeSet::new();
        let inv = self.world.inverse();
        for &i in &ids {
            let f = self.face(i)?;
            // Cofactor up to a common positive scale, also for reflected nodes.
            let n = inv.basis.transpose() * normal(&self.g.points, f);
            for (a, b) in edges(f) {
                if !directed.insert((a, b)) {
                    return Err(bad(format!("solidify: inconsistent edge {a}-{b}")));
                }
                *normals.entry(a).or_default() += n;
            }
        }
        let rim: Vec<_> = directed
            .iter()
            .copied()
            .filter(|&(a, b)| !directed.contains(&(b, a)))
            .collect();
        if rim.is_empty()
            || self
                .g
                .faces
                .iter()
                .enumerate()
                .any(|(i, f)| !ids.contains(&i) && f.iter().any(|v| normals.contains_key(v)))
        {
            return Err(bad(
                "solidify requires a complete open sheet, not a partial selection or closed shell",
            ));
        }
        if components(directed.iter().map(|&(a, b)| [a, b])) != 1 {
            return Err(bad("solidify one connected open sheet per operation"));
        }
        let mut positions = BTreeSet::new();
        let mut back = BTreeMap::new();
        for (i, n) in normals {
            if !positions.insert(self.g.points[i]) {
                return Err(bad(format!(
                    "solidify cannot infer the sheet across coincident seam vertex {i}"
                )));
            }
            let dir = n
                .try_normalize()
                .ok_or_else(|| bad(format!("solidify: ambiguous normal at {i}")))?;
            let p = self.g.points[i] - inv.transform_vector3(thickness * dir);
            let id = self.insert_local([i; 3], V3::X, p)?;
            let added = self.patch.topology.added.last_mut().unwrap();
            for (path, row) in &mut added.rows {
                if path.ends_with("/NORMAL") || path == "/attributes/TANGENT" {
                    let stream = &self.attrs[path];
                    let tangent = path == "/attributes/TANGENT";
                    stream.continuous(if tangent { 4 } else { 3 })?;
                    let mut data = stream.values(row)?;
                    for v in &mut data[if tangent { 3 } else { 0 }..] {
                        *v = -*v;
                    }
                    *row = stream.pack(&data);
                }
            }
            back.insert(i, id);
        }
        for i in ids {
            let f = self.g.faces[i];
            let [a, b, c] = f.map(|v| back[&v]);
            if normal(&self.g.points, f).dot(normal(&self.g.points, [a, b, c])) <= ZERO {
                return Err(bad(format!("solidify folds offset face {i}")));
            }
            self.g.faces.push([a, c, b]);
        }
        self.report["offset_mm"] = json!(-thickness);
        self.side_walls(
            rim.into_iter().map(|(a, b)| [b, a, back[&a], back[&b]]),
            wall_uv,
        )
    }

    // A wall cannot share both cap UVs: a duplicate of an endpoint has the
    // same coordinates. Split corners only for authored directions or a
    // requested wall chart. The cap rows, joints and deltas are left intact.
    pub(super) fn side_walls(
        &mut self,
        walls: impl ExactSizeIterator<Item = [usize; 4]>,
        chart: Option<[V2; 2]>,
    ) -> Result<()> {
        let textured = self
            .attrs
            .keys()
            .any(|p| p.starts_with("/attributes/TEXCOORD_"));
        if textured != chart.is_some() {
            return Err(bad(
                "wall_uv rectangle required exactly when the primitive has UV streams",
            ));
        }
        if let Some([lo, hi]) = chart
            && (lo.min_element() < ZERO
                || hi.max_element() > ONE
                || (hi - lo).min_element() <= ZERO)
        {
            return Err(bad(
                "wall_uv requires increasing corners in the unit square",
            ));
        }
        let count = walls.len();
        let split = textured
            || self.attrs.contains_key("/attributes/NORMAL")
            || self.attrs.contains_key("/attributes/TANGENT");
        if !split {
            for q in walls {
                self.wall(q);
            }
            return Ok(());
        }
        if self.attrs.keys().any(|p| {
            p.starts_with("/targets/") && (p.ends_with("/NORMAL") || p.ends_with("/TANGENT"))
        }) {
            return Err(bad("cannot infer morph shading deltas for new wall charts"));
        }
        // On an exposed extruded rim the old slot belongs only to a wall.
        // Keep it for its first corner rather than leaving an orphan.
        let mut used: BTreeSet<_> = self.g.faces.iter().flatten().copied().collect();
        let first = self.g.points.len();
        for (j, q) in walls.enumerate() {
            let [a, b, c, d] = q.map(|i| self.g.points[i]);
            let n = (b - a).cross(c - a) + (c - a).cross(d - a);
            let n = n
                .try_normalize()
                .ok_or_else(|| bad("singular wall normal"))?;
            let t = (b - a)
                .reject_from_normalized(n)
                .try_normalize()
                .ok_or_else(|| bad("singular wall tangent"))?;
            let mut side = q;
            for (k, &v) in q.iter().enumerate() {
                let id = if used.insert(v) {
                    v
                } else {
                    self.insert_local([v; 3], V3::X, self.g.points[v])?
                };
                side[k] = id;
                for (path, s) in &self.attrs {
                    let row = if path.starts_with("/attributes/TEXCOORD_") {
                        if s.components != 2
                            || !(s.is_continuous() || s.normalized && matches!(s.kind, 5121 | 5123))
                        {
                            return Err(bad(format!("unsupported wall UV layout {path}")));
                        }
                        let [lo, hi] = chart.unwrap();
                        let u = num(j + usize::from(k == 1 || k == 2)) / num(count);
                        let uv = [lo.x.lerp(hi.x, u), if k < 2 { lo.y } else { hi.y }];
                        let packed = s.pack(&uv);
                        if s.normalized && s.values(&packed)? != uv {
                            self.patch
                                .topology
                                .rounded
                                .entry(path.clone())
                                .or_default()
                                .insert(id);
                        }
                        packed
                    } else if path == "/attributes/NORMAL" {
                        s.continuous(3)?;
                        s.pack(&n.to_array())
                    } else if path == "/attributes/TANGENT" {
                        s.continuous(4)?;
                        s.pack(&[t.x, t.y, t.z, ONE])
                    } else {
                        continue;
                    };
                    self.patch
                        .rows
                        .entry(path.clone())
                        .or_default()
                        .insert(id, row);
                }
            }
            self.wall(side);
        }
        self.report["wall_charts"] = json!({"quads":count,"first_duplicate":first,"wall_uv":chart,"layout":"one_strip_per_edge","overlap_with_existing_uv":"not_verified"});
        Ok(())
    }

    pub(super) fn bridge(&mut self, a: Vec<usize>, b: Vec<usize>, segments: usize) -> Result<()> {
        if !(1..=256).contains(&segments) || a.len() != b.len() && segments != 1 {
            return Err(bad(
                "bridge accepts 1..256 segments; unequal loops require one segment",
            ));
        }
        self.boundary(&a)?;
        let mut b = b;
        b.reverse();
        self.boundary(&b)?;
        b.reverse();
        let left: BTreeSet<_> = a.iter().copied().collect();
        if b.iter().any(|i| left.contains(i)) {
            return Err(bad("bridge needs disjoint loops"));
        }
        if a.len() != b.len() {
            // March the two closed contours by their rational edge parameters.
            let (m, n) = (a.len(), b.len());
            let (mut i, mut j) = (0, 0);
            while i < m || j < n {
                let [x, y, z, w] = [a[i % m], a[(i + 1) % m], b[(j + 1) % n], b[j % n]];
                match ((i + 1) * n).cmp(&((j + 1) * m)) {
                    std::cmp::Ordering::Less => {
                        self.g.faces.push([x, y, w]);
                        i += 1;
                    }
                    std::cmp::Ordering::Greater => {
                        self.g.faces.push([x, z, w]);
                        j += 1;
                    }
                    std::cmp::Ordering::Equal => {
                        self.wall([x, y, z, w]);
                        i += 1;
                        j += 1;
                    }
                }
            }
            return Ok(());
        }
        if segments == 1 {
            self.join_rings(&a, &b);
            return Ok(());
        }
        let mut prev = a.clone();
        for k in 1..segments {
            let t = num(k) / num(segments);
            let mut next = Vec::with_capacity(a.len());
            for (&x, &y) in a.iter().zip(&b) {
                let p = self.g.points[x].lerp(self.g.points[y], t);
                next.push(self.insert_local([x, y, x], V3::new(ONE - t, t, ZERO), p)?);
            }
            self.join_rings(&prev, &next);
            prev = next;
        }
        self.join_rings(&prev, &b);
        Ok(())
    }
    fn join_rings(&mut self, a: &[usize], b: &[usize]) {
        for i in 0..a.len() {
            let j = (i + 1) % a.len();
            self.wall([a[i], a[j], b[j], b[i]]);
        }
    }

    pub(super) fn grid_fill(&mut self, ring: Vec<usize>, span: usize) -> Result<()> {
        self.boundary(&ring)?;
        let n = ring.len();
        if !n.is_multiple_of(2) || span == 0 || span >= n / 2 {
            return Err(bad(
                "grid_fill needs an even perimeter and 0 < span < perimeter/2",
            ));
        }
        let height = n / 2 - span;
        if span.saturating_mul(height) > 1_000_000 {
            return Err(bad("grid_fill exceeds one million cells"));
        }
        let [bl, br, tr, tl] =
            [ring[0], ring[span], ring[n / 2], ring[n - height]].map(|i| self.g.points[i]);
        let axis = (br - bl).cross(tl - bl) + (tr - br).cross(tl - br);
        let mut row = ring[..=span].to_vec();
        for j in 1..=height {
            let v = num(j) / num(height);
            let left = ring[n - j];
            let right = ring[span + j];
            let mut next = Vec::with_capacity(span + 1);
            next.push(left);
            for i in 1..span {
                let top = ring[n - height - i];
                if j == height {
                    next.push(top);
                    continue;
                }
                // Coons patch: the two ruled surfaces minus the bilinear corners.
                let u = num(i) / num(span);
                let across = self.g.points[left].lerp(self.g.points[right], u);
                let along = self.g.points[ring[i]].lerp(self.g.points[top], v);
                let corners = bl.lerp(br, u).lerp(tl.lerp(tr, u), v);
                next.push(self.insert_local(
                    [left, right, left],
                    V3::new(ONE - u, u, ZERO),
                    across + along - corners,
                )?);
            }
            next.push(right);
            for i in 0..span {
                let [a, b, c, d] = [row[i], row[i + 1], next[i + 1], next[i]];
                if [[a, b, c], [a, c, d]]
                    .iter()
                    .any(|&f| normal(&self.g.points, f).dot(axis) <= ZERO)
                {
                    return Err(bad(format!(
                        "grid_fill folded cell ({i},{j}); choose another span or ring start"
                    )));
                }
                self.wall([a, b, c, d]);
            }
            row = next;
        }
        self.report["grid"] =
            json!({"columns":span,"rows":height,"attributes":"row_interpolation"});
        Ok(())
    }
}
