//! Reconstruct in (section, arc) coordinates. A geometric station can have
//! several attribute charts: cache insertions by the actual source edge, not
//! by position. Only the cap retriangulation uses a planar parameterization.
use super::*;
use glb::{rebuild::Vertex, stream};

#[cfg(test)]
mod tests;

type Tri = [usize; 3];
type Sample = (V3, Tri, [Q; 3]);
type Edge = [usize; 2];

fn topology(message: impl Into<String>) -> Error {
    Error::new("fillet_topology_invalid", message)
}
fn conflict(message: impl Into<String>) -> Error {
    Error::new("fillet_attribute_conflict", message)
}

// Preserve face slots outside the patch. When shrinking, only move a live
// tail face if its slot is no longer addressable. Return IDs in input order.
pub(super) fn replace(
    old: &[Tri],
    remove: &BTreeSet<usize>,
    triangles: &[Tri],
) -> (Vec<Tri>, Vec<usize>, BTreeMap<usize, usize>) {
    let len = old.len() - remove.len() + triangles.len();
    let mut faces = Vec::with_capacity(len);
    faces.extend_from_slice(&old[..old.len().min(len)]);
    let mut slots = Vec::with_capacity(triangles.len());
    let mut holes = remove.range(..len).copied();
    for &face in triangles {
        if let Some(id) = holes.next() {
            faces[id] = face;
            slots.push(id);
        } else {
            slots.push(faces.len());
            faces.push(face);
        }
    }
    let mut moved = BTreeMap::new();
    for (hole, tail) in holes.zip((len..old.len()).filter(|i| !remove.contains(i))) {
        faces[hole] = old[tail];
        moved.insert(tail, hole);
    }
    debug_assert_eq!(faces.len(), len);
    (faces, slots, moved)
}

pub(super) fn patch(
    session: &mut Session,
    key: Key,
    g: &Geometry,
    remove: &BTreeSet<usize>,
    added: &[Sample],
    triangles: &[Tri],
) -> Result<Vec<usize>> {
    Ok(apply(
        session,
        key,
        g,
        Cut {
            remove,
            added,
            triangles,
            moved: &BTreeMap::new(),
        },
    )?
    .0)
}

struct Cut<'a> {
    remove: &'a BTreeSet<usize>,
    added: &'a [Sample],
    triangles: &'a [Tri],
    moved: &'a BTreeMap<usize, V3>,
}

#[derive(Default)]
pub(super) struct Plan {
    pub(super) remove: BTreeSet<usize>,
    pub(super) added: Vec<Sample>,
    pub(super) triangles: Vec<Tri>,
    pub(super) moved: BTreeMap<usize, V3>,
    pub(super) strip_count: usize,
}

impl Plan {
    pub(super) fn apply(
        &self,
        session: &mut Session,
        key: Key,
        g: &Geometry,
    ) -> Result<(Vec<usize>, BTreeMap<usize, usize>)> {
        apply(
            session,
            key,
            g,
            Cut {
                remove: &self.remove,
                added: &self.added,
                triangles: &self.triangles,
                moved: &self.moved,
            },
        )
    }
}

fn apply(
    session: &mut Session,
    key: Key,
    g: &Geometry,
    Cut {
        remove,
        added,
        triangles,
        moved,
    }: Cut<'_>,
) -> Result<(Vec<usize>, BTreeMap<usize, usize>)> {
    if !g.indexed {
        return Err(topology("fillet reconstruction requires indexed triangles"));
    }
    let rev = &session.current;
    let src = rev.src()?;
    let world = src.world(key.node)?;
    let inverse = world.inverse();
    let local = |p| {
        let q = inverse.transform_point3(p) / num(1000) * num(1000);
        if !q.is_finite() {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "unrepresentable local coordinate",
            ));
        }
        Ok(q)
    };
    let first = g.points.len();
    let mut region = rev.region.clone();
    let active = region.as_mut().filter(|r| r.key == key);
    let mut orphan = BTreeSet::new();
    for &i in remove {
        orphan.extend(g.faces[i]);
    }
    if let Some(r) = &active {
        for &v in orphan
            .iter()
            .chain(moved.keys())
            .chain(triangles.iter().flatten())
        {
            if v < first && !r.free.contains(&v) {
                return Err(topology(format!("locked or unselected vertex {v}"))
                    .details(json!({"key":key,"vertex":v,"stage":"replace_faces"})));
            }
        }
    }
    let mut patch = match rev.changes.get(&key) {
        Some(previous) => previous.clone(),
        None => Patch::default(),
    };
    let streams = src.attributes(key, first - patch.topology.added.len())?;
    let mut positions = BTreeMap::new();
    for (&id, &point) in moved {
        let q = local(point)?;
        positions.insert(id, world.transform_point3(q));
        patch.positions.insert(id, q);
    }
    for (i, &(p, source, weights)) in added.iter().enumerate() {
        let bary = V3::from_array(weights);
        let mut discarded = ZERO;
        let rows = stream::transfer(&streams, &patch, source, bary, &mut discarded)
            .map_err(|e| conflict(e.message).details(json!({"key":key,"source":source,"vertex":first+i,"stage":"attribute_transfer"})))?;
        if discarded > ZERO {
            return Err(conflict("joint palette cannot retain all influences")
                .details(json!({"key":key,"source":source,"discarded_weight":discarded})));
        }
        let point = local(p)?;
        positions.insert(first + i, world.transform_point3(point));
        patch.topology.added.push(Vertex {
            point,
            rows,
            source,
            bary,
        });
    }
    // For replacement (rather than excision), every cut shared with
    // surviving geometry must be stitched back.
    let cut: BTreeMap<_, _> = orphan.iter().map(|&v| (g.points[v], v)).collect();
    let cut_edge = |a: usize, b: usize| {
        let x = cut.get(&g.points[a])?;
        let y = cut.get(&g.points[b])?;
        Some([*x.min(y), *x.max(y)])
    };
    let mut cut_edges = BTreeSet::new();
    if !triangles.is_empty() {
        for &i in remove {
            for (a, b) in edges(g.faces[i]) {
                cut_edges.insert(cut_edge(a, b).unwrap());
            }
        }
    }
    let point = |id: usize| positions.get(&id).copied().unwrap_or_else(|| g.points[id]);
    let cross = |f: Tri| {
        let [a, b, c] = f.map(point);
        (b - a).cross(c - a)
    };
    // Compare seam edges geometrically, but keep compact slot IDs in the
    // incidence tables. No attribute row is merged by this canonicalization.
    let mut canonical = BTreeMap::new();
    let mut directed = BTreeSet::new();
    let mut unique = BTreeSet::new();
    for &face in triangles {
        for v in face {
            orphan.remove(&v);
        }
        let ids = face.map(|v| *canonical.entry(point(v)).or_insert(v));
        let mut sorted = ids;
        sorted.sort_unstable();
        let n = cross(face);
        if !n.is_finite()
            || n == V3::ZERO
            || !unique.insert(sorted)
            || edges(ids).iter().any(|&edge| !directed.insert(edge))
        {
            return Err(
                topology("collapsed, duplicated or inconsistent rebuilt face")
                    .details(json!({"key":key,"vertices":face,"stage":"stitch"})),
            );
        }
    }
    for (i, &f) in g.faces.iter().enumerate() {
        if remove.contains(&i) {
            continue;
        }
        for v in f {
            orphan.remove(&v);
        }
        if f.iter().any(|id| moved.contains_key(id)) && normal(&g.points, f).dot(cross(f)) <= ZERO {
            return Err(
                topology(format!("moving the trim line collapses or flips face {i}"))
                    .details(json!({"key":key,"face":i,"stage":"trim_support"})),
            );
        }
        let ids = f.map(|v| canonical.get(&point(v)).copied());
        for (a, b) in edges([0, 1, 2]) {
            let joined = ids[a].zip(ids[b]);
            let missing = cut_edge(f[a], f[b]).is_some_and(|e| cut_edges.contains(&e))
                && !joined.is_some_and(|(x, y)| directed.contains(&(y, x)));
            if missing || joined.is_some_and(|e| directed.contains(&e)) {
                return Err(topology(format!("reconstruction conflicts with retained face {i}"))
                    .details(json!({"key":key,"face":i,"edge":[f[a],f[b]],"stage":"stitch","detached":missing})));
            }
        }
    }
    // The assembly index checks all material seams against the completed
    // candidate, never an intermediate state with only one chart applied.
    for (path, s) in streams
        .iter()
        .filter(|(path, _)| path.starts_with("/attributes/TEXCOORD_"))
    {
        let mut uv = BTreeMap::new();
        for &face in triangles {
            for v in face {
                if let std::collections::btree_map::Entry::Vacant(entry) = uv.entry(v) {
                    let row = s.edited(v, path, &patch.topology.added, Some(&patch));
                    let values = s.values(row)?;
                    if values.len() != 2 {
                        return Err(conflict(format!("expected UV pair at {path} vertex {v}")));
                    }
                    entry.insert(V2::from_slice(&values));
                }
            }
            let [a, b, c] = face.map(|v| uv[&v]);
            if determinant(a, b, c) == bnum::types::I1024::default() {
                return Err(conflict("degenerate UV after attribute transfer")
                    .details(json!({"key":key,"stream":path,"vertices":face})));
            }
        }
    }
    for &v in &orphan {
        patch.topology.removed.insert(v);
        patch.positions.remove(&v);
    }
    if let Some(r) = active {
        for t in &r.thickness {
            if t.pair.iter().any(|v| orphan.contains(v)) {
                return Err(
                    topology("cannot delete thickness station").details(json!({"pair":t.pair}))
                );
            }
            let [a, b] = t.pair.map(point);
            let distance = a.distance(b);
            if !(t.range_mm[0]..=t.range_mm[1]).contains(&distance) {
                return Err(topology("trim violates thickness constraint")
                    .details(json!({"pair":t.pair,"measured_mm":distance,"range_mm":t.range_mm})));
            }
        }
        r.selected.retain(|v| !orphan.contains(v));
        r.free.retain(|v| !orphan.contains(v));
        r.selected.extend(first..first + added.len());
        r.free.extend(first..first + added.len());
    }
    let (faces, slots, relocated) = replace(&g.faces, remove, triangles);
    let compiled = Geometry {
        faces,
        indexed: true,
        points: Vec::new(),
        removed: BTreeSet::new(),
    };
    for (name, binding) in rev.view.bindings.iter().filter(|(_, b)| b.key == key) {
        blockout::connected(&compiled, binding, rev.view.line(name)?.closed)
            .map_err(|e| e.part(name))?;
    }
    patch.faces.clear();
    patch.topology.faces = Some(Arc::new(compiled.faces));
    let mut selections = rev.selections.clone();
    patch
        .topology
        .map_selections(key, first, first + added.len(), &mut selections)?;
    let next = session.revise();
    next.region = region;
    next.selections = selections;
    next.changes.insert(key, patch);
    Ok((slots, relocated))
}

// Preserve existing slots in order, even for nonintegral sampling ratios.
// A denser result subdivides each source interval; a coarser one may not
// erase a discontinuity between two intervals.
fn anchors(old: usize, new: usize) -> Vec<(usize, usize)> {
    let count = old.min(new);
    (0..=count)
        .map(|i| ((i * old + count / 2) / count, (i * new + count / 2) / count))
        .collect()
}

#[derive(Default)]
struct Grid {
    added: Vec<Sample>,
    moved: BTreeMap<usize, V3>,
    splits: BTreeMap<(Edge, usize), usize>,
    faces: Vec<Tri>,
}
impl Grid {
    fn place(&mut self, g: &Geometry, id: usize, p: V3) -> Result<()> {
        if p != g.points[id] && self.moved.insert(id, p).is_some_and(|prev| prev != p) {
            return Err(topology(format!(
                "conflicting station targets for vertex {id}"
            )));
        }
        Ok(())
    }
    fn row(&mut self, g: &Geometry, source: &[Edge], target: &[V3]) -> Result<Vec<Edge>> {
        let mut output = Vec::with_capacity(target.len() - 1);
        for pair in anchors(source.len(), target.len() - 1).windows(2) {
            let [(a, x), (b, y)] = [pair[0], pair[1]];
            if source[a..b].windows(2).any(|w| w[0][1] != w[1][0]) {
                return Err(conflict("coarsening would remove a chart boundary")
                    .details(json!({"source_edges":&source[a..b]})));
            }
            let edge = [source[a][0], source[b - 1][1]];
            let [start, end] = edge;
            self.place(g, start, target[x])?;
            self.place(g, end, target[y])?;
            let mut prev = start;
            for (j, &p) in target.iter().enumerate().take(y).skip(x + 1) {
                let id = *self.splits.entry((edge, j)).or_insert_with(|| {
                    let id = g.points.len() + self.added.len();
                    let t = num(j - x) / num(y - x);
                    self.added.push((p, [start, end, end], [ONE - t, t, ZERO]));
                    id
                });
                output.push([prev, id]);
                prev = id;
            }
            output.push([prev, end]);
        }
        Ok(output)
    }
    fn point(&self, g: &Geometry, v: usize) -> V3 {
        if v < g.points.len() {
            self.moved.get(&v).copied().unwrap_or(g.points[v])
        } else {
            self.added[v - g.points.len()].0
        }
    }
    fn quad(&mut self, g: &Geometry, [a, b]: Edge, [d, c]: Edge, reverse: bool) {
        let [p, q, r, s] = [a, b, c, d].map(|v| self.point(g, v));
        let mut pair = if p.distance_squared(r) <= q.distance_squared(s) {
            [[a, b, c], [a, c, d]]
        } else {
            [[a, b, d], [b, c, d]]
        };
        if reverse {
            for f in &mut pair {
                f.swap(1, 2)
            }
        }
        self.faces.extend(pair);
    }
}

#[derive(Default)]
struct Chart {
    intervals: BTreeMap<usize, Edge>,
    corners: BTreeMap<usize, BTreeSet<usize>>,
}
impl Chart {
    fn record(&mut self, i: usize, edge: Edge) -> Result<()> {
        if self
            .intervals
            .insert(i, edge)
            .is_some_and(|prev| prev != edge)
        {
            return Err(conflict(format!(
                "multiple attribute charts for arc edge {edge:?}"
            )));
        }
        Ok(())
    }
    fn source(&self, ids: &[usize]) -> Result<Vec<Edge>> {
        let endpoint = |i: usize| match self.corners.get(&i) {
            Some(set) if set.len() > 1 => {
                Err(conflict("missing triangle touches an ambiguous seam")
                    .details(json!({"vertices":set})))
            }
            Some(set) => Ok(*set.first().unwrap()),
            None => Ok(ids[i]),
        };
        let edges = (0..ids.len() - 1)
            .map(|i| match self.intervals.get(&i) {
                Some(&edge) => Ok(edge),
                None => Ok([endpoint(i)?, endpoint(i + 1)?]),
            })
            .collect::<Result<Vec<_>>>()?;
        for (&i, slots) in &self.corners {
            if slots.iter().any(|&id| {
                (i == 0 || edges[i - 1][1] != id) && (i == edges.len() || edges[i][0] != id)
            }) {
                return Err(
                    conflict("diagonal seam is not aligned to a station or arc interval")
                        .details(json!({"vertices":slots})),
                );
            }
        }
        Ok(edges)
    }
}

type Stations = BTreeMap<V3, (usize, usize)>;

fn strips(g: &Geometry, band: &Band, index: &Stations) -> Result<(Vec<[Chart; 2]>, bool)> {
    let n = band.sections.len();
    if band.kind == "recovered_plane_plane" {
        // No dependable station topology survives in the cut. Generate
        // from the support slots, never from a diagonal through debris.
        let f = g.faces[*band.supports[0].first().unwrap()];
        let reverse = normal(&g.points, f).dot(band.sections[0].normals[0]) < ZERO;
        return Ok(((1..n).map(|_| Default::default()).collect(), reverse));
    }
    let mut strips: Vec<[Chart; 2]> = (0..n).map(|_| Default::default()).collect();
    let mut closed = false;
    let mut votes = 0i64;
    let mut seen = BTreeSet::new();
    for &id in &band.faces {
        let face = g.faces[id];
        let pos = face.map(|v| index.get(&g.points[v]).copied());
        let first = pos.iter().flatten().map(|p| p.0).min();
        let last = pos.iter().flatten().map(|p| p.0).max();
        let (Some(a), Some(b)) = (first, last) else {
            continue;
        };
        if pos.iter().flatten().any(|p| p.0 != a && p.0 != b) {
            continue;
        }
        let k = if a + 1 == b {
            a
        } else if n > 2 && a == 0 && b == n - 1 {
            closed = true;
            n - 1
        } else {
            // Fragment without a complete station pair has no winding vote.
            continue;
        };
        for (v, p) in face.into_iter().zip(pos) {
            if let Some((s, i)) = p {
                strips[k][usize::from(s != k)]
                    .corners
                    .entry(i)
                    .or_default()
                    .insert(v);
            }
        }
        for (x, y) in edges([0, 1, 2]) {
            if let (Some((s, i)), Some((t, j))) = (pos[x], pos[y])
                && s == t
                && i.abs_diff(j) == 1
            {
                let side = usize::from(s != k);
                let pair = if i < j {
                    [face[x], face[y]]
                } else {
                    [face[y], face[x]]
                };
                strips[k][side].record(i.min(j), pair)?;
                if seen.insert((k, side, i, j)) {
                    votes += if (i < j) == (side == 0) { 1 } else { -1 };
                }
            }
        }
    }
    // The retained trim edges take precedence over votes from a damaged
    // strip. This also resolves a missing or wholly reversed panel.
    let mut support_votes = BTreeSet::new();
    for (side, faces) in band.supports.iter().enumerate() {
        for &f in faces {
            for (a, b) in edges(g.faces[f]) {
                let (Some(&(s, i)), Some(&(t, j))) =
                    (index.get(&g.points[a]), index.get(&g.points[b]))
                else {
                    continue;
                };
                if s == t
                    || i != side * (band.sections[s].ids.len() - 1)
                    || j != side * (band.sections[t].ids.len() - 1)
                {
                    continue;
                }
                let wrap = n > 2 && s.abs_diff(t) == n - 1;
                if !wrap && s.abs_diff(t) != 1 {
                    continue;
                }
                closed |= wrap;
                support_votes.insert(((s < t) != wrap) == (side == 0));
            }
        }
    }
    if support_votes.len() > 1 {
        return Err(topology(
            "the retained support edges have inconsistent winding",
        ));
    }
    if let Some(&forward) = support_votes.first() {
        votes = if forward { 1 } else { -1 };
    } else if votes == 0 {
        return Err(topology("no unambiguous winding across the damaged band"));
    }
    if !closed {
        strips.pop();
    }
    Ok((strips, votes < 0))
}

// End caps can use a different UV/normal chart. Replace only the one-ring
// incident to interior arc samples, keeping its other boundary edges fixed.
fn cap(
    grid: &mut Grid,
    g: &Geometry,
    faces: &BTreeSet<usize>,
    section: &Section,
    row: &[V3],
    index: &Stations,
) -> Result<()> {
    let mut rim = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    let mut axis = V3::ZERO;
    for &id in faces {
        let f = g.faces[id];
        vertices.extend(f);
        axis += normal(&g.points, f);
        for (a, b) in edges(f) {
            if !rim.remove(&(b, a)) && !rim.insert((a, b)) {
                return Err(topology(format!("branched end cap at face {id}")));
            }
        }
    }
    let mut chart = Chart::default();
    let mut trim = Vec::new();
    for &(a, b) in &rim {
        if let (Some(&(s, i)), Some(&(t, j))) = (index.get(&g.points[a]), index.get(&g.points[b]))
            && s == t
            && i.abs_diff(j) == 1
        {
            chart.record(i.min(j), if i < j { [a, b] } else { [b, a] })?;
            trim.push((a, b));
        }
    }
    if chart.intervals.len() != section.ids.len() - 1 {
        return Err(topology(
            "incomplete arc on attached end cap; protect the cap or extend the selection",
        ));
    }
    let source = chart.source(&section.ids)?;
    if source.windows(2).any(|w| w[0][1] != w[1][0]) {
        return Err(conflict("cannot resample an end cap across a split chart"));
    }
    for e in trim {
        rim.remove(&e);
    }
    for pair in source.windows(2) {
        vertices.remove(&pair[0][1]);
    }
    for [a, b] in grid.row(g, &source, row)? {
        rim.insert((a, b));
        vertices.extend([a, b]);
    }
    if !rim
        .iter()
        .all(|(a, b)| vertices.contains(a) && vertices.contains(b))
    {
        return Err(topology(
            "cap subdivision would detach a protected boundary",
        ));
    }
    let axis = axis
        .try_normalize()
        .ok_or_else(|| topology("end cap has no stable chart"))?;
    let u = axis.any_orthonormal_vector();
    let v = axis.cross(u);
    let ids: Vec<_> = vertices.into_iter().collect();
    let origin = grid.point(g, ids[0]);
    let coords: Vec<_> = ids
        .iter()
        .map(|&id| {
            let p = grid.point(g, id) - origin;
            V2::new(p.dot(u), p.dot(v))
        })
        .collect();
    let lines = rim
        .into_iter()
        .map(|(a, b)| [a, b].map(|i| ids.binary_search(&i).unwrap()))
        .collect();
    let mut boundary = BTreeSet::new();
    let mut unused: BTreeSet<_> = (0..ids.len()).collect();
    for (f, _) in crate::planar::triangulate(&coords, &lines).map_err(topology)? {
        for (a, b) in edges(f) {
            unused.remove(&a);
            let edge = [a.min(b), a.max(b)];
            if !boundary.remove(&edge) {
                boundary.insert(edge);
            }
        }
        grid.faces.push(f.map(|i| ids[i]));
    }
    if !unused.is_empty() || boundary != lines.iter().map(|&[a, b]| [a.min(b), a.max(b)]).collect()
    {
        return Err(topology(
            "cap chart changed a protected rim edge or lost an interior vertex",
        ));
    }
    Ok(())
}

fn connect(
    grid: &mut Grid,
    g: &Geometry,
    band: &Band,
    rows: &[Vec<V3>],
    index: &Stations,
    closed: bool,
) -> Result<BTreeSet<usize>> {
    let n = rows.len();
    let mut caps = [BTreeSet::new(), BTreeSet::new()];
    for (id, &f) in g.faces.iter().enumerate() {
        if band.faces.contains(&id) {
            continue;
        }
        for (a, b) in edges(f) {
            let (Some(&(s, i)), Some(&(t, j))) = (index.get(&g.points[a]), index.get(&g.points[b]))
            else {
                continue;
            };
            let end = |k: usize, x: usize| x == 0 || x + 1 == band.sections[k].ids.len();
            if s == t && i.abs_diff(j) == 1 && rows[s].len() == band.sections[s].ids.len() {
                grid.place(g, a, rows[s][i])?;
                grid.place(g, b, rows[t][j])?;
            }
            if s != t
                && end(s, i)
                && end(t, j)
                && (i == 0) == (j == 0)
                && (s.abs_diff(t) == 1 || closed && s.abs_diff(t) == n - 1)
            {
                for (v, k) in [(a, s), (b, t)] {
                    grid.place(g, v, rows[k][if i == 0 { 0 } else { rows[k].len() - 1 }])?;
                }
            }
        }
        for v in f {
            if let Some(&(s, i)) = index.get(&g.points[v])
                && i > 0
                && i + 1 < band.sections[s].ids.len()
            {
                if closed || (s != 0 && s != n - 1) {
                    return Err(topology(format!(
                        "unselected face {id} interrupts station {s}"
                    )));
                }
                if rows[s].len() == band.sections[s].ids.len() {
                    grid.place(g, v, rows[s][i])?;
                } else {
                    caps[usize::from(s != 0)].insert(id);
                }
            }
        }
    }
    let mut remove = band.faces.clone();
    for (s, faces) in [0, n - 1].into_iter().zip(caps) {
        if !faces.is_empty() {
            cap(grid, g, &faces, &band.sections[s], &rows[s], index)?;
            remove.extend(faces);
        }
    }
    Ok(remove)
}

// A boolean cut may have split one support rim more often than the other.
// Keep each extra support slot, trimming it in its own axial plane. Replace
// the adjacent strip triangle with a fan, not an edge over a hanging vertex.
fn trim_recovered(grid: &mut Grid, g: &Geometry, b: &Band, rows: &[Vec<V3>]) -> Result<()> {
    let rails = recovery::rails(g, b).ok_or_else(|| topology("invalid recovered trim chains"))?;
    let mut splits = BTreeMap::new();
    for (side, rail) in rails.iter().enumerate() {
        let mut begin = 0;
        for k in 0..b.sections.len() - 1 {
            let s = &b.sections[k];
            let a = s.ids[side];
            let z = b.sections[k + 1].ids[side];
            let end = begin
                + 1
                + rail[begin + 1..]
                    .iter()
                    .position(|&id| id == z)
                    .ok_or_else(|| topology("incomplete trim chain"))?;
            if end > begin + 1 {
                let contact = rows[k][side * (rows[k].len() - 1)];
                for &id in &rail[begin + 1..end] {
                    grid.place(
                        g,
                        id,
                        contact + s.axis * (g.points[id] - contact).dot(s.axis),
                    )?;
                }
                splits.insert([a.min(z), a.max(z)], &rail[begin..=end]);
            }
            begin = end;
        }
    }
    if splits.is_empty() {
        return Ok(());
    }
    for i in 0..grid.faces.len() {
        let f = grid.faces[i];
        for j in 0..3 {
            let [a, z, c] = [f[j], f[(j + 1) % 3], f[(j + 2) % 3]];
            if let Some(chain) = splits.remove(&[a.min(z), a.max(z)]) {
                for (k, w) in chain.windows(2).enumerate() {
                    let tri = if a == chain[0] {
                        [w[0], w[1], c]
                    } else {
                        [w[1], w[0], c]
                    };
                    if k == 0 {
                        grid.faces[i] = tri;
                    } else {
                        grid.faces.push(tri);
                    }
                }
                break;
            }
        }
    }
    if !splits.is_empty() {
        return Err(topology("reconstruction missed a split support edge"));
    }
    Ok(())
}

pub(super) fn rebuild(
    session: &mut Session,
    key: Key,
    g: &Geometry,
    band: &Band,
    rows: &[Vec<V3>],
) -> Result<Band> {
    let attributes = &session.current.src()?.binding(key)?.1["attributes"];
    let sharp = band.kind == "sharp"
        && (attributes.get("NORMAL").is_some() || attributes.get("TANGENT").is_some());
    let (mut result, plan) = plan(g, band, rows, sharp)?;
    let (slots, relocated) = plan.apply(session, key, g)?;
    result.faces = slots.into_iter().take(plan.strip_count).collect();
    for ids in &mut result.supports {
        *ids = ids
            .difference(&plan.remove)
            .map(|&i| relocated.get(&i).copied().unwrap_or(i))
            .collect();
    }
    Ok(result)
}

pub(super) fn plan(
    g: &Geometry,
    band: &Band,
    rows: &[Vec<V3>],
    sharp: bool,
) -> Result<(Band, Plan)> {
    let mut index = Stations::new();
    for (s, section) in band.sections.iter().enumerate() {
        for (i, &v) in section.ids.iter().enumerate() {
            if index.insert(g.points[v], (s, i)).is_some() {
                return Err(topology(format!("overlapping arc samples at vertex {v}")));
            }
        }
    }
    let (strips, reverse) = strips(g, band, &index)?;
    let closed = strips.len() == rows.len();
    let mut grid = Grid::default();
    let mut result = band.clone();
    let mut hard = BTreeMap::new();
    for (k, charts) in strips.into_iter().enumerate() {
        let mut sides = [Vec::new(), Vec::new()];
        for (side, chart) in charts.into_iter().enumerate() {
            let s = (k + side) % rows.len();
            let source = chart.source(&band.sections[s].ids)?;
            let mut row = grid.row(g, &source, &rows[s])?;
            if sharp && row[0][1] == row[1][0] {
                let id = row[0][1];
                row[1][0] = *hard.entry(id).or_insert_with(|| {
                    let slot = g.points.len() + grid.added.len();
                    grid.added.push((rows[s][1], [id; 3], [ONE, ZERO, ZERO]));
                    slot
                });
            }
            if side == 0 || (!closed && s + 1 == rows.len()) {
                result.sections[s].ids = std::iter::once(row[0][0])
                    .chain(row.iter().map(|p| p[1]))
                    .collect();
            }
            sides[side] = row;
        }
        let [a, b] = sides;
        for (x, y) in a.into_iter().zip(b) {
            grid.quad(g, x, y, reverse);
        }
    }
    if band.kind == "recovered_plane_plane" {
        trim_recovered(&mut grid, g, band, rows)?;
    }
    let count = grid.faces.len();
    let remove = connect(&mut grid, g, band, rows, &index, closed)?;
    Ok((
        result,
        Plan {
            remove,
            added: grid.added,
            triangles: grid.faces,
            moved: grid.moved,
            strip_count: count,
        },
    ))
}
