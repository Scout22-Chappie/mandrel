use super::*;
use std::collections::{BTreeSet, VecDeque};
type Tri = [usize; 3];
#[derive(Clone, Copy)]
struct Point {
    p: V,
    n: V,
}
impl Point {
    fn on(f: &Field, q: V) -> Result<Self> {
        let (p, n) = f.project(q)?;
        Ok(Self { p, n })
    }
}
type Edge = (usize, usize);
fn edge(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}
fn quality([a, b, c]: [Point; 3]) -> Q {
    let n = (b.p - a.p).cross(c.p - a.p);
    let s = n.dot(a.n).min(n.dot(b.n)).min(n.dot(c.n));
    s / (b.p - a.p)
        .length_squared()
        .max((b.p - c.p).length_squared())
        .max((c.p - a.p).length_squared())
}
struct Net {
    v: Vec<Point>,
    faces: Vec<Tri>,
}
struct Ring {
    edges: Vec<(Edge, [usize; 2])>,
    adj: Vec<Vec<usize>>,
    faces: Vec<Vec<usize>>,
}
impl Net {
    fn ring(&self) -> Result<Ring> {
        let mut list = Vec::with_capacity(self.faces.len() * 3);
        let mut adj = vec![vec![]; self.v.len()];
        let mut faces = vec![vec![]; self.v.len()];
        for (i, t) in self.faces.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                faces[a].push(i);
                adj[a].push(b);
                list.push((edge(a, b), a > b, i))
            }
        }
        list.sort_unstable();
        let mut edges = Vec::with_capacity(list.len() / 2);
        for q in list.chunks(2) {
            if q.len() != 2 || q[0].0 != q[1].0 || q[0].1 == q[1].1 {
                return Err(Error::new(
                    "non_manifold_sdf",
                    format!(
                        "ambiguous cell link {:?} at {} mm",
                        q[0].0, self.v[q[0].0.0].p
                    ),
                ));
            }
            edges.push((q[0].0, [q[0].2, q[1].2]));
        }
        Ok(Ring { edges, adj, faces })
    }
    fn components(&self, ring: &Ring) -> Result<usize> {
        let mut visited = vec![false; self.v.len()];
        let mut count = 0;
        let mut outward = 0;
        for i in 0..self.v.len() {
            if visited[i] {
                continue;
            }
            count += 1;
            let mut q = vec![i];
            visited[i] = true;
            let mut volume = ZERO;
            while let Some(a) = q.pop() {
                for &f in &ring.faces[a] {
                    if self.faces[f][0] != a {
                        continue;
                    }
                    let [x, y, z] = self.faces[f].map(|j| self.v[j].p - self.v[i].p);
                    volume += x.dot(y.cross(z))
                }
                for &b in &ring.adj[a] {
                    if !visited[b] {
                        visited[b] = true;
                        q.push(b)
                    }
                }
            }
            if volume.abs() < (num(1) / num(1000000000000u128)) {
                return Err(bad(format!("collapsed component at {i}")));
            }
            outward += usize::from(volume > ZERO);
        }
        // A hollow solid has an inward-oriented cavity boundary.
        if outward != 1 {
            return Err(Error::new(
                "disconnected_sdf",
                format!("{outward} disconnected solids in {count} surface components"),
            ));
        }
        Ok(count)
    }
    fn collapse(&mut self, f: &Field, r: &Ring, h: Q) -> Result<usize> {
        let mut candidates = vec![];
        for &((a, b), faces) in &r.edges {
            let d = self.v[a].p.distance_squared(self.v[b].p);
            if d < (h * num(76) / num(100)).powi(2)
                || (d < h * h
                    && faces
                        .iter()
                        .any(|&i| quality(self.faces[i].map(|j| self.v[j])) < num(19) / num(100)))
            {
                candidates.push((d, a, b))
            }
        }
        candidates.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut removed = vec![false; self.v.len()];
        let mut blocked = removed.clone();
        let mut count = 0;
        for (_, a, b) in candidates {
            if blocked[a] || blocked[b] || self.v[a].n.dot(self.v[b].n) < (num(42) / num(100)) {
                continue;
            }
            if r.adj[a].iter().filter(|v| r.adj[b].contains(v)).count() != 2 {
                continue;
            }
            let m = Point::on(f, (self.v[a].p + self.v[b].p) * MID)?;
            let near = || r.faces[a].iter().chain(&r.faces[b]);
            if near().any(|&i| {
                let t = self.faces[i];
                if t.contains(&a) && t.contains(&b) {
                    return false;
                }
                let new = t.map(|v| if v == a || v == b { m } else { self.v[v] });
                quality(new) < (num(145) / num(1000))
            }) {
                continue;
            }
            for &v in r.adj[a].iter().chain(&r.adj[b]) {
                blocked[v] = true
            }
            for &i in &r.faces[b] {
                self.faces[i] = self.faces[i].map(|j| if j == b { a } else { j });
            }
            removed[b] = true;
            self.v[a] = m;
            count += 1
        }
        self.faces.retain(|&[a, b, c]| a != b && a != c && b != c);
        let mut map = vec![0; removed.len()];
        let mut i = 0;
        let mut next = 0;
        self.v.retain(|_| {
            let keep = !removed[i];
            map[i] = next;
            next += usize::from(keep);
            i += 1;
            keep
        });
        for t in &mut self.faces {
            *t = t.map(|v| map[v])
        }
        Ok(count)
    }
    fn split(&mut self, f: &Field, r: &Ring, h: Q) -> Result<usize> {
        let mut used = vec![false; self.faces.len()];
        let mut count = 0;
        for &((a, b), [l, k]) in &r.edges {
            if used[l]
                || used[k]
                || self.v[a].p.distance_squared(self.v[b].p) < ((num(146) / num(100)) * h).powi(2)
            {
                continue;
            }
            let m = Point::on(f, (self.v[a].p + self.v[b].p) * MID)?;
            let c = opposite(self.faces[l], a, b);
            let d = opposite(self.faces[k], a, b);
            let n = self.v.len();
            let q = [[a, n, c], [n, b, c], [b, n, d], [n, a, d]];
            if q.iter().any(|t| {
                quality(t.map(|i| if i == n { m } else { self.v[i] })) < num(15) / num(100)
            }) {
                continue;
            }
            self.v.push(m);
            used[l] = true;
            used[k] = true;
            self.faces[l] = q[0];
            self.faces[k] = q[2];
            self.faces.push(q[1]);
            self.faces.push(q[3]);
            count += 1;
        }
        Ok(count)
    }
    fn flip(&mut self, r: &Ring) -> usize {
        let mut used = vec![false; self.faces.len()];
        let mut count = 0;
        let mut diagonals = BTreeSet::new();
        let mut valence: Vec<_> = r.adj.iter().map(|v| v.len() as i32).collect();
        for &((a, b), [l, k]) in &r.edges {
            if used[l] || used[k] {
                continue;
            }
            let (s, t) = (self.faces[l], self.faces[k]);
            let c = opposite(s, a, b);
            let d = opposite(t, a, b);
            if c == d || r.adj[c].contains(&d) || diagonals.contains(&edge(c, d)) {
                continue;
            }
            let (left, right) = ([c, d, b], [d, c, a]);
            let score = |t: Tri| quality(t.map(|j| self.v[j]));
            let before = score(s).min(score(t));
            let after = score(left).min(score(right));
            let gain = valence[a] + valence[b] - valence[c] - valence[d] - 2;
            if after > (num(12) / num(100))
                && (after > before * (num(108) / num(100))
                    || (gain > 0 && after > before * num(93) / num(100)))
            {
                self.faces[l] = left;
                self.faces[k] = right;
                used[l] = true;
                used[k] = true;
                valence[a] -= 1;
                valence[b] -= 1;
                valence[c] += 1;
                valence[d] += 1;
                diagonals.insert(edge(c, d));
                count += 1;
            }
        }
        count
    }
    fn relax(&mut self, f: &Field, r: &Ring) -> Result<()> {
        for i in 0..self.v.len() {
            let p = self.v[i];
            let d = r.adj[i].iter().map(|&j| self.v[j].p - p.p).sum::<V>() / num(r.adj[i].len());
            let m = Point::on(f, p.p + (num(69) / num(100)) * (d - p.n * p.n.dot(d)))?;
            let worst = |q: Point| {
                r.faces[i]
                    .iter()
                    .map(|&k| quality(self.faces[k].map(|j| if j == i { q } else { self.v[j] })))
                    .fold(ONE, Q::min)
            };
            let before = worst(p);
            if worst(m) > before.min(num(22) / num(100)) {
                self.v[i] = m
            }
        }
        Ok(())
    }
}
fn opposite(t: Tri, a: usize, b: usize) -> usize {
    *t.iter().find(|&&i| i != a && i != b).unwrap()
}
fn extract(field: &Field, low: V, dims: [usize; 3], h: Q) -> Result<Net> {
    // Surface nets: one dual vertex per contour in a mixed cell. No lookup-table
    // triangles on nearly coincident edge crossings. The asymmetric guard
    // layer avoids aligning a planar level set with an entire grid plane.
    let origin = low
        - h * V::new(
            num(427) / num(1000),
            num(531) / num(1000),
            num(469) / num(1000),
        );
    let [nx, ny, nz] = dims.map(|n| n + 3);
    let plane = nx * ny;
    let idx = |x: usize, y: usize, z: usize| x + nx * y + plane * z;
    let pos = |i: usize| origin + h * V::new(num(i % nx), num(i / nx % ny), num(i / plane));
    let mut values = vec![ZERO; plane * nz];
    let batch = nz.div_ceil(4) * plane;
    std::thread::scope(|scope| {
        for (j, chunk) in values.chunks_mut(batch).enumerate() {
            scope.spawn(move || {
                for (k, v) in chunk.iter_mut().enumerate() {
                    *v = field.sample(pos(j * batch + k)).0;
                }
            });
        }
    });
    let mut map = vec![usize::MAX; values.len()];
    let mut loops = Vec::new();
    let mut v = vec![];
    let dirs = [1, nx, plane];
    let cells = [
        0,
        1,
        nx,
        nx + 1,
        plane,
        plane + 1,
        plane + nx,
        plane + nx + 1,
    ];
    let mut faces = vec![];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let i = idx(x, y, z);
                let sign = values[i] < ZERO;
                if cells.iter().all(|&k| (values[i + k] < ZERO) == sign) {
                    continue;
                }
                if x == 0 || y == 0 || z == 0 || x + 2 == nx || y + 2 == ny || z + 2 == nz {
                    return Err(bad(format!(
                        "surface hits grid boundary near {} mm",
                        pos(i)
                    )));
                }
                // Index the twelve grid edges by axis and the two orthogonal bits.
                // Each face connects crossings in pairs. On a saddle, evaluate
                // the common face centre (the same query for both cells).
                // Separate contour loops receive separate dual vertices.
                let base = [1, 2, 4];
                let mut xing = [V::ZERO; 12];
                let mut active = [false; 12];
                let mut parent = std::array::from_fn::<_, 12, _>(|e| e);
                fn root(m: &[usize; 12], mut a: usize) -> usize {
                    while m[a] != a {
                        a = m[a]
                    }
                    a
                }
                let code = |k: usize, a: usize| {
                    4 * k
                        + usize::from(a & base[(k + 1) % 3] != 0)
                        + 2 * usize::from(a & base[(k + 2) % 3] != 0)
                };
                for k in 0..3 {
                    for (c, &offset) in cells.iter().enumerate() {
                        if c & base[k] != 0 {
                            continue;
                        }
                        let j = i + offset;
                        let a = values[j];
                        let b = values[j + dirs[k]];
                        if (a < ZERO) != (b < ZERO) {
                            let id = code(k, c);
                            active[id] = true;
                            xing[id] = pos(j).lerp(pos(j + dirs[k]), a / (a - b));
                        }
                    }
                }
                for k in 0..3 {
                    let (u, w) = ((k + 1) % 3, (k + 2) % 3);
                    for bit in [0, base[k]] {
                        let corners = [bit, bit + base[u], bit + base[u] + base[w], bit + base[w]];
                        let e = [
                            code(u, bit),
                            code(w, bit + base[u]),
                            code(u, bit + base[w]),
                            code(w, bit),
                        ];
                        let mut join = |a, b| {
                            let (a, b) = (root(&parent, a), root(&parent, b));
                            parent[a.max(b)] = a.min(b)
                        };
                        let mut hits = e.into_iter().filter(|&j| active[j]);
                        if let Some(a) = hits.next() {
                            let b = hits.next().unwrap();
                            if hits.next().is_some() {
                                let center =
                                    (pos(i + cells[corners[0]]) + pos(i + cells[corners[2]])) * MID;
                                let inside = field.sample(center).0 < ZERO;
                                for j in 0..4 {
                                    if (values[i + cells[corners[j]]] < ZERO) != inside {
                                        join(e[(j + 3) % 4], e[j])
                                    }
                                }
                            } else {
                                join(a, b)
                            }
                        }
                    }
                }
                let mut ids = [usize::MAX; 12];
                for (a, &crossed) in active.iter().enumerate() {
                    if !crossed || root(&parent, a) != a {
                        continue;
                    }
                    let mut p = V::ZERO;
                    let mut n = ZERO;
                    for b in a..12 {
                        if root(&parent, b) == a {
                            p += xing[b];
                            n += ONE;
                            ids[b] = v.len()
                        }
                    }
                    v.push(Point::on(field, p / n)?)
                }
                map[i] = loops.len();
                loops.push(ids);
                for k in 0..3 {
                    let (a, b, c) = (dirs[k], dirs[(k + 1) % 3], dirs[(k + 2) % 3]);
                    if (values[i + a] < ZERO) == sign {
                        continue;
                    }
                    let e = k * 4;
                    let mut q = [
                        ids[e],
                        loops[map[i - b]][e + 1],
                        loops[map[i - b - c]][e + 3],
                        loops[map[i - c]][e + 2],
                    ];
                    if !sign {
                        q.swap(1, 3)
                    }
                    let [a, b, c, d] = q;
                    let options = [[[a, b, c], [a, c, d]], [[b, c, d], [b, d, a]]];
                    let score = |j: usize| {
                        options[j]
                            .iter()
                            .map(|t| quality(t.map(|vtx| v[vtx])))
                            .fold(ONE, Q::min)
                    };
                    faces.extend(options[usize::from(score(1) > score(0))]);
                }
            }
        }
    }
    if v.is_empty() {
        return Err(bad("no level set in sampling volume"));
    }
    Ok(Net { v, faces })
}

// Grow disks across nearly tangent edges. Adding a triangle at a single
// vertex elsewhere on the rim would create a pinched chart.
fn charts(net: &Net, r: &Ring) -> (Vec<u32>, usize) {
    let count = net.faces.len();
    let mut neighbor = vec![[0; 3]; count];
    for &((a, b), [l, h]) in &r.edges {
        for (f, k, start) in [(l, h, a), (h, l, b)] {
            neighbor[f][net.faces[f].iter().position(|&p| p == start).unwrap()] = k;
        }
    }
    let normal: Vec<_> = net
        .faces
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| net.v[i].p);
            (b - a).cross(c - a).normalize()
        })
        .collect();
    let mut ids = vec![u32::MAX; count];
    let mut seen = vec![u32::MAX; net.v.len()];
    let mut id = 0;
    for seed in 0..count {
        if ids[seed] != u32::MAX {
            continue;
        }
        let axis = normal[seed];
        let mut queue = VecDeque::from([(seed, 0)]);
        let mut size = 0;
        while let Some((i, depth)) = queue.pop_front() {
            if ids[i] != u32::MAX || normal[i].dot(axis) < (num(83) / num(100)) {
                continue;
            }
            let common = neighbor[i].iter().filter(|&&j| ids[j] == id).count();
            let used = net.faces[i].iter().filter(|&&v| seen[v] == id).count();
            if i != seed && (common == 3 || used != common + 1) {
                continue;
            }
            ids[i] = id;
            size += 1;
            for j in net.faces[i] {
                seen[j] = id
            }
            if depth < 21 && size < 800 {
                for j in neighbor[i] {
                    if ids[j] == u32::MAX {
                        queue.push_back((j, depth + 1))
                    }
                }
            }
        }
        id += 1;
    }
    // Unify small disks left between advancing fronts. Two chart
    // boundaries must meet along exactly one open chain (including its
    // vertices), never just at a point or on two disjoint arcs.
    let mut disks = vec![Vec::new(); id as usize];
    for (i, &k) in ids.iter().enumerate() {
        disks[k as usize].push(i)
    }
    let mut order: Vec<_> = (0..disks.len()).collect();
    order.sort_by_key(|&i| (disks[i].len(), i));
    let mut marks = vec![usize::MAX; net.v.len()];
    for a in order {
        if disks[a].is_empty() || disks[a].len() > 42 {
            continue;
        }
        let mut borders = std::collections::BTreeMap::new();
        for &i in &disks[a] {
            for p in net.faces[i] {
                marks[p] = a
            }
            for j in neighbor[i] {
                let b = ids[j] as usize;
                if b != a {
                    *borders.entry(b).or_insert(0usize) += 1;
                }
            }
        }
        let mut choices: Vec<_> = borders.into_iter().collect();
        choices.sort_by_key(|&(b, length)| (std::cmp::Reverse(length), b));
        for (b, shared) in choices {
            if disks[b].len() > 800 {
                continue;
            }
            let axis = normal[disks[b][0]];
            if disks[a]
                .iter()
                .any(|&i| normal[i].dot(axis) < num(81) / num(100))
            {
                continue;
            }
            let mut common = BTreeSet::new();
            for &i in &disks[b] {
                common.extend(net.faces[i].into_iter().filter(|&v| marks[v] == a))
            }
            if common.len() != shared + 1 {
                continue;
            }
            for i in std::mem::take(&mut disks[a]) {
                ids[i] = b as u32;
                disks[b].push(i);
            }
            break;
        }
    }
    let mut charts = 0;
    for disk in disks.into_iter().filter(|d| !d.is_empty()) {
        for i in disk {
            ids[i] = charts
        }
        charts += 1
    }
    (ids, charts as usize)
}
pub(super) fn build(f: &Field, lo: V, dims: [usize; 3], h: Q, target: Q) -> Result<Mesh> {
    let mut net = extract(f, lo, dims, h)?;
    let components = net.components(&net.ring()?)?;
    let (mut splits, mut collapses, mut flips) = (0, 0, 0);
    for k in 0..6 {
        let mut ring = net.ring()?;
        if k < 4 {
            let n = net.collapse(f, &ring, target)?;
            collapses += n;
            if n > 0 {
                ring = net.ring()?
            }
            let n = net.split(f, &ring, target)?;
            splits += n;
            if n > 0 {
                ring = net.ring()?
            }
        }
        let n = net.flip(&ring);
        flips += n;
        if n > 0 {
            ring = net.ring()?
        }
        net.relax(f, &ring)?;
        net.relax(f, &ring)?;
    }
    let ring = net.ring()?;
    if net.components(&ring)? != components {
        return Err(bad("remeshing changed component count"));
    }
    let mut mesh = Mesh::default();
    let mut residual = ZERO;
    let mut alignment = ONE;
    for v in &mut net.v {
        let p = v.p / num(1000);
        v.p = p * num(1000);
        let Sample(d, n) = f.sample(v.p);
        residual = residual.max(d.abs());
        v.n = unit(n)?;
        mesh.positions.push(p);
    }
    let mut aspects = vec![];
    for (k, &t) in net.faces.iter().enumerate() {
        let [a, b, c] = t.map(|i| net.v[i].p);
        let face = (b - a).cross(c - a).normalize();
        let dot = t.iter().map(|&i| net.v[i].n.dot(face)).fold(ONE, Q::min);
        let ratio = aspect_ratio([a, b, c]);
        if !(dot > ZERO && ratio.is_finite() && ratio <= num(8)) {
            return Err(Error::new(
                "sdf_quality",
                format!("face {k} at {a} mm, edge/altitude {ratio}, normal dot {dot}"),
            )
            .details(serde_json::json!({"points":[a,b,c]})));
        }
        alignment = alignment.min(dot);
        aspects.push(ratio);
        mesh.triangle(t.map(|i| i as u32), t.map(|i| net.v[i].n));
    }
    if residual > (num(1) / num(10000)) {
        return Err(Error::new(
            "sdf_projection",
            format!("stored mesh surface error {residual} mm"),
        ));
    }
    aspects.sort_unstable_by(Q::cmp);
    let mut sum = ZERO;
    let mut squared = ZERO;
    for &((a, b), _) in &ring.edges {
        let d = net.v[a].p.distance(net.v[b].p);
        sum += d;
        squared += d * d;
    }
    let mean = sum / num(ring.edges.len());
    let cv = (squared / num(ring.edges.len()) - mean * mean)
        .max(ZERO)
        .sqrt()
        / mean;
    let (ids, charts) = charts(&net, &ring);
    crate::lscm::unwrap(&mut mesh, ids)?;
    mesh.sdf = Some(Metrics {
        max_residual_mm: residual,
        min_normal_alignment: alignment,
        edge_cv: cv,
        mean_edge_mm: mean,
        p99_edge_altitude_ratio: aspects[99 * aspects.len() / 100],
        cell_mm: h,
        target_edge_mm: target,
        splits,
        collapses,
        flips,
        charts,
        connected_solids: 1,
        boundary_components: components,
    });
    Ok(mesh)
}
