//! Incremental three-dimensional Quickhull. Use exact signs on Q numerators,
//! not rounded plane distances or scale-dependent coplanarity tolerances.
use super::*;
use bnum::{
    cast::As,
    types::{I512, I1024},
};

// The input span was checked for a representable squared diagonal. Thus the
// raw differences fit 192 bits, cross products 385, triple products 579.
fn normal(a: V3, b: V3, c: V3) -> [I512; 3] {
    let [x, y, z] = (b - a).to_array().map(|x| x.0.as_::<I512>());
    let [u, v, w] = (c - a).to_array().map(|x| x.0.as_::<I512>());
    [y * w - z * v, z * u - x * w, x * v - y * u]
}
fn volume(n: [I512; 3], v: V3) -> I1024 {
    let d = |i: usize| n[i].as_::<I1024>() * v[i].0.as_::<I1024>();
    d(0) + d(1) + d(2)
}

fn seed(points: &[V3]) -> Result<[Triangle; 4]> {
    let ids = 0..points.len();
    let a = ids.clone().min_by_key(|&i| points[i]).unwrap();
    let b = ids.clone().max_by_key(|&i| points[i]).unwrap();
    let c = ids
        .clone()
        .max_by_key(|&i| {
            let area = normal(points[a], points[b], points[i]);
            (area.into_iter().map(|x| x.abs()).max().unwrap(), points[i])
        })
        .unwrap();
    let n = normal(points[a], points[b], points[c]);
    let depth = |i: usize| volume(n, points[i] - points[a]);
    let d = ids.max_by_key(|&i| (depth(i).abs(), points[i])).unwrap();
    let sign = depth(d);
    if sign == I1024::default() {
        return Err(error("convex_hull requires four non-coplanar points"));
    }
    let mut faces = [[a, b, c], [b, a, d], [c, b, d], [a, c, d]];
    if sign > I1024::default() {
        for face in &mut faces {
            face.swap(1, 2);
        }
    }
    Ok(faces)
}

struct Facet {
    face: Triangle,
    normal: [I512; 3],
    outside: Vec<usize>,
    farthest: (I1024, usize),
}
impl Facet {
    fn edges(&self) -> [[usize; 2]; 3] {
        let [a, b, c] = self.face;
        [[a, b], [b, c], [c, a]]
    }
    fn depth(&self, p: &[V3], i: usize) -> I1024 {
        volume(self.normal, p[i] - p[self.face[0]])
    }
}

#[derive(Default)]
struct Hull {
    next: usize,
    facets: BTreeMap<usize, Facet>,
    edges: BTreeMap<[usize; 2], usize>,
    queue: BTreeSet<(I1024, usize)>,
}

impl Hull {
    fn add(
        &mut self,
        p: &[V3],
        faces: impl IntoIterator<Item = Triangle>,
        points: impl IntoIterator<Item = usize>,
    ) {
        let mut facets: Vec<_> = faces
            .into_iter()
            .map(|face| {
                let [a, b, c] = face.map(|i| p[i]);
                Facet {
                    face,
                    normal: normal(a, b, c),
                    outside: Vec::new(),
                    farthest: (I1024::default(), 0),
                }
            })
            .collect();
        for i in points {
            for f in &mut facets {
                let depth = f.depth(p, i);
                if depth > I1024::default() {
                    f.outside.push(i);
                    f.farthest = f.farthest.max((depth, i));
                    break;
                }
            }
        }
        for f in facets {
            let id = self.next;
            self.next += 1;
            for e in f.edges() {
                self.edges.insert(e, id);
            }
            if !f.outside.is_empty() {
                self.queue.insert((f.farthest.0, id));
            }
            self.facets.insert(id, f);
        }
    }

    fn expand(&mut self, p: &[V3], start: usize) {
        let apex = self.facets[&start].farthest.1;
        let mut visible = BTreeSet::from([start]);
        let mut visit = vec![start];
        let mut horizon = Vec::new();
        while let Some(id) = visit.pop() {
            for [a, b] in self.facets[&id].edges() {
                let other = self.edges[&[b, a]];
                if visible.contains(&other) {
                    continue;
                }
                if self.facets[&other].depth(p, apex) > I1024::default() {
                    visible.insert(other);
                    visit.push(other);
                } else {
                    horizon.push([a, b, apex]);
                }
            }
        }
        let mut orphans = Vec::new();
        for id in visible {
            let f = self.facets.remove(&id).unwrap();
            self.queue.remove(&(f.farthest.0, id));
            for edge in f.edges() {
                self.edges.remove(&edge);
            }
            orphans.extend(f.outside);
        }
        self.add(p, horizon, orphans);
    }
}

pub(super) fn generate(s: &Surface, o: &Options) -> Result<(Value, Q)> {
    // A closed triangular convex polyhedron has F=2V-4. Each insertion
    // adds at most one vertex; budgeted hulls may exclude source points.
    let limit = o
        .max_vertices
        .unwrap_or(usize::MAX)
        .min(o.max_triangles.map_or(usize::MAX, |n| n / 2 + 2));
    let p = &s.vertices;
    let mut hull = Hull::default();
    hull.add(p, seed(p)?, 0..p.len());
    let mut count = 4;
    while let Some(&(_, start)) = hull.queue.last() {
        if count == limit {
            break;
        }
        hull.expand(p, start);
        count += 1;
    }
    let simplified = !hull.queue.is_empty();
    let result = Surface::compact(p, hull.facets.into_values().map(|f| f.face))?;
    s.mesh_collider(&result, simplified)
}
