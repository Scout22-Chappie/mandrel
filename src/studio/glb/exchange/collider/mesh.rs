use super::*;

impl Surface {
    pub(super) fn compact(vertices: &[V3], faces: impl Iterator<Item = Triangle>) -> Result<Self> {
        let mut map = vec![usize::MAX; vertices.len()];
        let mut out = Self::default();
        for f in faces {
            let [a, b, c] = f.map(|i| vertices[i]);
            if (b - a).cross(c - a).length_squared() <= ZERO {
                return Err(error(
                    "collision triangle below metric resolution or outside range",
                ));
            }
            let face = f.map(|i| {
                if map[i] == usize::MAX {
                    map[i] = out.vertices.len();
                    out.vertices.push(vertices[i]);
                }
                map[i]
            });
            out.faces.push(face);
        }
        Ok(out)
    }

    fn welded(&self) -> Self {
        let mut unique = BTreeMap::new();
        let mut vertices = Vec::new();
        let remap: Vec<_> = self
            .vertices
            .iter()
            .map(|&p| {
                *unique.entry(p).or_insert_with(|| {
                    vertices.push(p);
                    vertices.len() - 1
                })
            })
            .collect();
        let faces = self.faces.iter().map(|f| f.map(|i| remap[i])).collect();
        Self { vertices, faces }
    }
}

// A legal contraction identifies only the two vertices of the edge. The
// intersection of their links must be precisely the opposite vertices of
// the incident faces (and must contain no edge, e.g. a tetrahedron cap).
struct Ring {
    neighbors: BTreeMap<usize, usize>,
    opposite: BTreeSet<[usize; 2]>,
}
impl Ring {
    fn new(vertex: usize, incident: &[usize], faces: &[Triangle]) -> Self {
        let mut neighbors = BTreeMap::new();
        let mut opposite = BTreeSet::new();
        for &i in incident {
            let face = faces[i];
            let k = face.iter().position(|&v| v == vertex).unwrap();
            let a = face[(k + 1) % 3];
            let b = face[(k + 2) % 3];
            *neighbors.entry(a).or_insert(0) += 1;
            *neighbors.entry(b).or_insert(0) += 1;
            opposite.insert([a.min(b), a.max(b)]);
        }
        Self {
            neighbors,
            opposite,
        }
    }
    fn valid(&self, boundary: bool) -> bool {
        let edges = self.neighbors.values();
        edges.clone().all(|&n| n <= 2)
            && edges.filter(|&&n| n == 1).count() == if boundary { 2 } else { 0 }
    }
}

fn can_move(s: &Surface, incident: &[usize], from: usize, to: usize) -> bool {
    incident.iter().all(|&id| {
        let f = s.faces[id];
        if f.contains(&to) {
            return true;
        }
        let normal = |f: Triangle| {
            let [a, b, c] = f.map(|i| s.vertices[i]);
            (b - a).cross(c - a)
        };
        let before = normal(f);
        let after = normal(f.map(|i| if i == from { to } else { i }));
        after.length_squared() > ZERO && before.dot(after) > ZERO
    })
}

fn contract(s: &mut Surface, active: &mut usize, max_v: usize, max_t: usize) -> bool {
    let mut incident = vec![Vec::new(); s.vertices.len()];
    let mut edges = Vec::with_capacity(s.faces.len() * 3);
    for (id, &[a, b, c]) in s.faces.iter().enumerate() {
        for [i, j] in [[a, b], [b, c], [c, a]] {
            incident[i].push(id);
            edges.push((
                s.vertices[i].distance_squared(s.vertices[j]),
                i.min(j),
                i.max(j),
            ));
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut locked = vec![false; incident.len()];
    let mut remaining = s.faces.len();
    for (_, a, b) in edges {
        if locked[a] || locked[b] {
            continue;
        }
        let u = Ring::new(a, &incident[a], &s.faces);
        let v = Ring::new(b, &incident[b], &s.faces);
        let shared = u.neighbors[&b];
        if !u.valid(shared == 1)
            || !v.valid(shared == 1)
            || incident[a].len() + incident[b].len() == 2 * shared
            || u.neighbors
                .keys()
                .filter(|i| v.neighbors.contains_key(*i))
                .count()
                != shared
            || !u.opposite.is_disjoint(&v.opposite)
        {
            continue;
        }
        let (from, to) = if can_move(s, &incident[b], b, a) {
            (b, a)
        } else if can_move(s, &incident[a], a, b) {
            (a, b)
        } else {
            continue;
        };
        // The pass reuses adjacency only for untouched neighborhoods.
        for &i in u.neighbors.keys().chain(v.neighbors.keys()) {
            locked[i] = true;
        }
        for &id in &incident[from] {
            let f = &mut s.faces[id];
            if f.contains(&to) {
                *f = [usize::MAX; 3];
            } else {
                for i in f {
                    if *i == from {
                        *i = to;
                    }
                }
            }
        }
        *active -= 1;
        remaining -= shared;
        if *active <= max_v && remaining <= max_t {
            break;
        }
    }
    if remaining == s.faces.len() {
        return false;
    }
    s.faces.retain(|f| f[0] != usize::MAX);
    true
}

pub(super) fn generate(s: &Surface, o: &Options) -> Result<(Value, Q)> {
    let max_v = o.max_vertices.unwrap_or(usize::MAX);
    let max_t = o.max_triangles.unwrap_or(usize::MAX);
    if s.vertices.len() <= max_v && s.faces.len() <= max_t {
        return Ok((s.mesh_json(false), ZERO));
    }
    let mut work = s.welded();
    let mut active = work.vertices.len();
    while active > max_v || work.faces.len() > max_t {
        if !contract(&mut work, &mut active, max_v, max_t) {
            return Err(error("static_triangle_mesh cannot meet budget without invalid contractions")
                .details(json!({"vertices":active,"triangles":work.faces.len(),"max_vertices":o.max_vertices,"max_triangles":o.max_triangles})));
        }
    }
    if work.faces.len() == s.faces.len() {
        return Ok((work.mesh_json(true), ZERO));
    }
    let result = Surface::compact(&work.vertices, work.faces.into_iter())?;
    s.mesh_collider(&result, true)
}
