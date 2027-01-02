use super::*;
use crate::fit::Projection;

// Project once per view. The same depth convention is used by the classic
// lasso and the composable screen selector, including perspective correction.
struct Projected {
    key: Key,
    face: usize,
    indices: [usize; 3],
    min: V2,
    max: V2,
}
struct Tile {
    min: V2,
    max: V2,
    range: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}
pub(super) struct Coverage {
    points: Vec<(V2, Q)>,
    triangles: Vec<Projected>,
    tiles: Vec<Tile>,
    perspective: bool,
}
impl Coverage {
    pub(super) fn new(rev: &Revision, c: &Projection) -> Result<Self> {
        let src = rev.src()?;
        let mut triangles = vec![];
        let mut points = vec![];
        for key in blockout::keys(src)? {
            let g = src.geometry(key, &rev.changes)?;
            let m = src.world(key.node)?;
            let first = points.len();
            points.reserve(g.points.len());
            for q in g.points {
                let w = m.transform_point3(q);
                let xy = c.project(w)?.0;
                let z = c.back.dot(c.origin - w);
                if !xy.is_finite() || !z.is_finite() {
                    return Err(bad("screen projection overflow"));
                }
                points.push((xy, z));
            }
            triangles.reserve(g.faces.len());
            for (face, f) in g.faces.into_iter().enumerate() {
                let indices = f.map(|i| first + i);
                let [a, b, d] = indices.map(|i| points[i].0);
                triangles.push(Projected {
                    key,
                    face,
                    indices,
                    min: a.min(b).min(d),
                    max: a.max(b).max(d),
                });
            }
        }
        let mut coverage = Self {
            points,
            triangles,
            tiles: vec![],
            perspective: c.perspective,
        };
        if !coverage.triangles.is_empty() {
            coverage.split(0..coverage.triangles.len());
        }
        Ok(coverage)
    }
    fn split(&mut self, range: std::ops::Range<usize>) -> usize {
        let i = self.tiles.len();
        let slice = &mut self.triangles[range.clone()];
        let mut min = slice[0].min;
        let mut max = slice[0].max;
        for t in &*slice {
            min = min.min(t.min);
            max = max.max(t.max);
        }
        self.tiles.push(Tile {
            min,
            max,
            range: range.clone(),
            children: None,
        });
        if slice.len() > 8 {
            let span = max - min;
            let axis = usize::from(span.y > span.x);
            let half = slice.len() / 2;
            slice.select_nth_unstable_by_key(half, |t| (t.min[axis], t.key, t.face));
            let mid = range.start + half;
            let children = [self.split(range.start..mid), self.split(mid..range.end)];
            self.tiles[i].children = Some(children);
        }
        i
    }
    pub(super) fn hits(&self, q: V2, mut emit: impl FnMut(Key, usize, Q)) -> Result<()> {
        if !self.tiles.is_empty() {
            self.visit(0, q, &mut emit)?;
        }
        Ok(())
    }
    fn visit(&self, i: usize, q: V2, emit: &mut impl FnMut(Key, usize, Q)) -> Result<()> {
        let tile = &self.tiles[i];
        if q.x < tile.min.x || q.x > tile.max.x || q.y < tile.min.y || q.y > tile.max.y {
            return Ok(());
        }
        if let Some([a, b]) = tile.children {
            self.visit(a, q, emit)?;
            return self.visit(b, q, emit);
        }
        for tri in &self.triangles[tile.range.clone()] {
            if q.x < tri.min.x || q.x > tri.max.x || q.y < tri.min.y || q.y > tri.max.y {
                continue;
            }
            let [(a, x), (b, y), (d, z)] = tri.indices.map(|i| self.points[i]);
            let det = (b - a).perp_dot(d - a);
            if det == ZERO {
                continue;
            }
            let v = (q - a).perp_dot(d - a) / det;
            let t = (b - a).perp_dot(q - a) / det;
            let u = ONE - v - t;
            if !u.is_finite() || !v.is_finite() || !t.is_finite() {
                return Err(bad("screen barycentric overflow"));
            }
            if u < ZERO || v < ZERO || t < ZERO {
                continue;
            }
            let depth = if self.perspective {
                ONE / (u / x + v / y + t / z)
            } else {
                u * x + v * y + t * z
            };
            if !depth.is_finite() {
                return Err(bad("screen depth overflow"));
            }
            emit(tri.key, tri.face, depth);
        }
        Ok(())
    }
    pub(super) fn occluded(&self, q: V2, depth: Q) -> Result<bool> {
        let limit = depth - depth_tolerance();
        if !limit.is_finite() {
            return Err(bad("screen depth overflow"));
        }
        let mut hidden = false;
        self.hits(q, |_, _, d| hidden |= d < limit)?;
        Ok(hidden)
    }
}
pub(super) fn depth_tolerance() -> Q {
    ONE / num(100000000u128)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Select {
    key: Key,
    mode: String,
    operation: Option<String>,
    vertices: Option<Vec<usize>>,
    faces: Option<Vec<usize>>,
    points_px: Option<Vec<V2>>,
    radius_px: Option<Q>,
    name: Option<String>,
    #[serde(default)]
    fixed: Vec<usize>,
    #[serde(default)]
    through: bool,
}
impl Session {
    pub(super) fn select_region(&mut self, s: Select) -> Result<Value> {
        let rev = &self.current;
        let src = rev.src()?;
        let g = src.geometry(s.key, &rev.changes)?;
        let all: BTreeSet<_> = (0..g.points.len())
            .filter(|i| !g.removed.contains(i))
            .collect();
        let old = rev.region.as_ref().filter(|r| r.key == s.key);
        let current = || {
            old.map(|r| r.selected.clone())
                .ok_or_else(|| bad("need existing region"))
        };
        let mut links = vec![BTreeSet::new(); g.points.len()];
        for &f in &g.faces {
            for (a, b) in edges(f) {
                links[a].insert(b);
                links[b].insert(a);
            }
        }
        let mut set = match s.mode.as_str() {
            "part" => all.clone(),
            "binding" => {
                let name = s.name.as_ref().ok_or_else(|| bad("need binding name"))?;
                let b = rev
                    .view
                    .bindings
                    .get(name)
                    .filter(|b| b.key == s.key)
                    .ok_or_else(|| bad("unknown binding"))?;
                b.vertices.iter().chain(&b.back).copied().collect()
            }
            "face_loop" => {
                let f = s.faces.ok_or_else(|| bad("need ordered face loop"))?;
                if f.len() < 3
                    || f.iter().collect::<BTreeSet<_>>().len() != f.len()
                    || f.iter().any(|&i| i >= g.faces.len())
                {
                    return Err(bad("expected distinct face loop IDs"));
                }
                for i in 0..f.len() {
                    let b = g.faces[f[(i + 1) % f.len()]];
                    if g.faces[f[i]].iter().filter(|x| b.contains(x)).count() != 2 {
                        return Err(bad("broken face loop"));
                    }
                }
                f.iter().flat_map(|&i| g.faces[i]).collect()
            }
            "named" => rev
                .selections
                .get(s.name.as_deref().ok_or_else(|| bad("missing name"))?)
                .filter(|r| r.key == s.key)
                .ok_or_else(|| bad("unknown selection"))?
                .selected
                .clone(),
            "face" => {
                let mut ids = BTreeSet::new();
                for i in s.faces.ok_or_else(|| bad("need faces"))? {
                    ids.extend(*g.faces.get(i).ok_or_else(|| bad("unknown face"))?)
                }
                ids
            }
            "vertex" | "edge" | "loop" | "connected" => {
                let ids = s.vertices.ok_or_else(|| bad("need vertices"))?;
                if ids.is_empty() || ids.iter().any(|i| !all.contains(i)) {
                    return Err(bad("invalid vertices"));
                }
                if matches!(s.mode.as_str(), "edge" | "loop")
                    && (ids.len() < 2
                        || ids.windows(2).any(|w| !links[w[0]].contains(&w[1]))
                        || s.mode == "loop" && !links[ids[0]].contains(ids.last().unwrap()))
                {
                    return Err(bad("invalid edge chain"));
                }
                let mut set: BTreeSet<_> = ids.iter().copied().collect();
                if s.mode == "connected" {
                    let mut todo = ids;
                    while let Some(i) = todo.pop() {
                        for &j in &links[i] {
                            if set.insert(j) {
                                todo.push(j)
                            }
                        }
                    }
                }
                set
            }
            "grow" | "shrink" | "invert" => {
                let a = current()?;
                match s.mode.as_str() {
                    "grow" => a
                        .iter()
                        .copied()
                        .chain(a.iter().flat_map(|&i| links[i].iter().copied()))
                        .collect(),
                    "shrink" => a
                        .iter()
                        .filter(|&&i| links[i].is_subset(&a))
                        .copied()
                        .collect(),
                    _ => &all - &a,
                }
            }
            "box" | "lasso" | "brush" => {
                let p = s.points_px.ok_or_else(|| bad("need points_px"))?;
                let c = rev.view.camera()?.projection()?;
                let world = src.world(s.key.node)?;
                let mut set = BTreeSet::new();
                if s.mode == "lasso" {
                    redline::simple(&p, true)?
                }
                let coverage = (!s.through).then(|| Coverage::new(rev, &c)).transpose()?;
                for &i in &all {
                    let w = world.transform_point3(g.points[i]);
                    let q = c.project(w)?.0;
                    let hit = match s.mode.as_str() {
                        "box" if p.len() == 2 => {
                            (q - p[0].min(p[1])).min_element() >= ZERO
                                && (p[0].max(p[1]) - q).min_element() >= ZERO
                        }
                        "brush" if p.len() == 1 && s.radius_px.is_some_and(|r| r > ZERO) => {
                            q.distance(p[0]) <= s.radius_px.unwrap()
                        }
                        "lasso" => redline::inside(q, &p),
                        _ => {
                            return Err(bad(
                                "box needs two corners, brush needs center and positive radius_px",
                            ));
                        }
                    };
                    if hit {
                        if let Some(scene) = &coverage
                            && scene.occluded(q, c.back.dot(c.origin - w))?
                        {
                            continue;
                        }
                        set.insert(i);
                    }
                }
                set
            }
            _ => return Err(bad("unknown selection mode")),
        };
        set = match s.operation.as_deref().unwrap_or("replace") {
            "replace" => set,
            "add" => &current()? | &set,
            "subtract" => &current()? - &set,
            "intersect" => &current()? & &set,
            _ => return Err(bad("unknown set operation")),
        };
        let mut r = g.select(s.key, set.iter().copied().collect(), s.fixed, false)?;
        if s.mode == "named" {
            let saved = &rev.selections[s.name.as_deref().unwrap()];
            r.free
                .retain(|i| !saved.selected.contains(i) || saved.free.contains(i));
            r.thickness = saved.thickness.clone();
        }
        if let Some(old) = old {
            if s.mode != "named" {
                r.thickness = old.thickness.clone();
            }
            r.free
                .retain(|i| !old.selected.contains(i) || old.free.contains(i))
        }
        let out = json!({"key":s.key,"selected":set,"editable":r.free});
        let rev = self.revise();
        if let Some(name) = s.name
            && !matches!(s.mode.as_str(), "named" | "binding")
        {
            rev.selections.insert(name, r.clone());
        }
        rev.region = Some(r);
        Ok(out)
    }
    pub(super) fn split(&mut self, edge: [usize; 2], t: Q) -> Result<Value> {
        let rev = self.revise();
        let src = rev.source.as_ref().ok_or_else(|| bad("need MGB"))?;
        let r = rev.region.as_mut().ok_or_else(|| bad("need region"))?;
        let g = src.geometry(r.key, &rev.changes)?;
        let id = g.points.len();
        let result = src.split(g, r, rev.changes.entry(r.key).or_default(), edge, t)?;
        for named in rev
            .selections
            .values_mut()
            .filter(|named| named.key == r.key)
        {
            if edge.iter().all(|i| named.selected.contains(i)) {
                named.selected.insert(id);
                if edge.iter().all(|i| named.free.contains(i)) {
                    named.free.insert(id);
                }
            }
        }
        for (name, b) in rev.view.bindings.iter_mut().filter(|(_, b)| b.key == r.key) {
            for chain in [&mut b.vertices, &mut b.back] {
                let closed = rev.view.lines[name].closed;
                let count = if closed {
                    chain.len()
                } else {
                    chain.len().saturating_sub(1)
                };
                if let Some(j) = (0..count).find(|&j| {
                    let pair = [chain[j], chain[(j + 1) % chain.len()]];
                    pair == edge || pair == [edge[1], edge[0]]
                }) {
                    chain.insert(j + 1, id)
                }
            }
        }
        Ok(result)
    }
    pub(super) fn split_witness(&self, id: &str) -> Result<Option<subpixel::Bound>> {
        let rev = &self.current;
        let v = &rev.view;
        let b = &v.bindings[id];
        let l = v.line(id)?;
        let src = rev.src()?;
        let c = v.camera()?.projection()?;
        let world = src.world(b.key.node)?;
        let g = src.geometry(b.key, &rev.changes)?;
        let px = b
            .vertices
            .iter()
            .map(|&i| Ok(c.project(world.transform_point3(g.points[i]))?.0))
            .collect::<Result<Vec<_>>>()?;
        let limit = v.contract()?.limit_px;
        let d = subpixel::directed(&l.points_px, &px, l.closed, limit, 4096)?;
        let j = d.target_segment;
        let (_, t) = subpixel::nearest(d.worst_px, px[j], px[(j + 1) % px.len()]);
        Ok((d.lower_px + l.approximation_px > limit
            && t > crate::fixed::ZERO
            && t < crate::fixed::ONE)
            .then_some(d))
    }
    pub(super) fn refine_worst(&mut self) -> Result<Value> {
        let rev = &self.current;
        let r = rev.region.as_ref().ok_or_else(|| bad("need region"))?;
        let v = &rev.view;
        let c = v.camera()?.projection()?;
        let src = rev.src()?;
        let world = src.world(r.key.node)?;
        let g = src.geometry(r.key, &rev.changes)?;
        let mut worst = None;
        for (id, b) in &v.bindings {
            let l = v.line(id)?;
            if b.key != r.key || !l.required || b.vertices.len() >= l.points_px.len() {
                continue;
            }
            if let Some(d) = self.split_witness(id)?
                && worst
                    .as_ref()
                    .is_none_or(|(_, old): &(&alignment::Binding, subpixel::Bound)| {
                        old.lower_px < d.lower_px
                    })
            {
                worst = Some((b, d))
            }
        }
        if let Some((b, d)) = worst {
            let px = b
                .vertices
                .iter()
                .map(|&i| Ok(c.project(world.transform_point3(g.points[i]))?.0))
                .collect::<Result<Vec<_>>>()?;
            let j = d.target_segment;
            let k = (j + 1) % px.len();
            let mut t = subpixel::nearest(d.worst_px, px[j], px[k]).1;
            if c.perspective {
                let depth = |i: usize| {
                    c.back
                        .dot(c.origin - world.transform_point3(g.points[b.vertices[i]]))
                };
                t = t * depth(j) / ((ONE - t) * depth(k) + t * depth(j));
            }
            if !(ZERO < t && t < ONE) {
                return Err(Error::new(
                    "insufficient_topology",
                    "no interior split witness",
                ));
            }
            let front = [b.vertices[j], b.vertices[k]];
            let back = (!b.back.is_empty()).then(|| [b.back[j], b.back[k]]);
            let key = r.key;
            let m = g.points.len();
            let a = self.split(front, t)?;
            let b = back.map(|e| self.split(e, t)).transpose()?;
            if let Some(rear) = back {
                // A split on each rim leaves the old wall diagonal spanning
                // the new station. Flip it to the new thickness edge.
                let patch = Arc::make_mut(&mut self.current)
                    .changes
                    .get_mut(&key)
                    .unwrap();
                let faces = Arc::make_mut(patch.topology.faces.as_mut().unwrap());
                let wall = [front[0], front[1], rear[0], rear[1], m, m + 1];
                let pair = faces
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.contains(&m) && f.iter().all(|i| wall.contains(i)))
                    .find_map(|(i, &f)| {
                        let j = f.iter().position(|&p| p == m).unwrap();
                        let x = f[(j + 1) % 3];
                        let y = f[(j + 2) % 3];
                        faces
                            .iter()
                            .position(|&g| g.contains(&(m + 1)) && edges(g).contains(&(y, x)))
                            .map(|k| (i, k, x, y))
                    })
                    .ok_or_else(|| {
                        Error::new("binding_invalid", "no shared wall diagonal at split")
                    })?;
                let (i, k, x, y) = pair;
                faces[i] = [x, m + 1, m];
                faces[k] = [m + 1, y, m];
            }
            return Ok(json!({"front":a,"back":b,"witness_px":d.worst_px,"error_px":d.lower_px}));
        }
        Err(Error::new("insufficient_topology", "no eligible edge"))
    }
}
