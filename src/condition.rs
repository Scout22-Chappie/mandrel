//! Topology-preserving refinement of thin faces and intersection seams.
use crate::fixed::{q as num, *};
use crate::{
    error::{Error, Result},
    mesh::{Mesh, Shape},
};

use std::collections::{BTreeMap, BTreeSet};

pub const MACHINED_LIMIT: i32 = 40;
fn aspect(mesh: &Mesh, i: usize, world: Affine) -> Q {
    aspect_ratio(
        mesh.triangles[i]
            .indices
            .map(|k| world.transform_point3(mesh.positions[k as usize])),
    )
}

pub fn finish(mesh: &mut Mesh, shape: &Shape, world: Affine, limit: Q) -> Result<()> {
    if (0..mesh.triangles.len()).any(|i| aspect(mesh, i, world) > limit) {
        mesh.project_charts(shape);
        let planes: Vec<_> = mesh
            .triangles
            .iter()
            .map(|face| {
                let [a, b, c] = face.indices.map(|i| mesh.positions[i as usize]);
                (b - a).cross(c - a).normalize()
            })
            .collect();
        refine(mesh, &planes, &mut BTreeSet::new(), world, limit)?;
    }
    Ok(())
}

pub fn precision(mesh: &Mesh) -> Q {
    mesh.positions
        .iter()
        .map(|p| (*p).abs().max_element())
        .fold(ZERO, Q::max)
        * (ONE / num(1 << 23))
        * TWO
}

#[derive(Clone, Copy)]
struct Corner {
    i: u32,
    n: V3,
    t: V2,
}

fn corners(mesh: &Mesh, i: usize) -> [Corner; 3] {
    let f = &mesh.triangles[i];
    std::array::from_fn(|k| Corner {
        i: f.indices[k],
        n: f.normals[k],
        t: mesh.charts[i].1[k],
    })
}

type Edges = BTreeMap<(u32, u32), usize>;
fn insert(mesh: &Mesh, i: usize, edges: &mut Edges) -> Result<()> {
    let a = mesh.triangles[i].indices;
    for k in 0..3 {
        if edges.insert((a[k], a[(k + 1) % 3]), i).is_some() {
            return Err(Error::new(
                "invalid_edge",
                "Boolean produced a duplicate directed edge",
            ));
        }
    }
    Ok(())
}

fn remove(mesh: &Mesh, i: usize, edges: &mut Edges) {
    let a = mesh.triangles[i].indices;
    for k in 0..3 {
        edges.remove(&(a[k], a[(k + 1) % 3]));
    }
}

fn replace(mesh: &mut Mesh, i: usize, t: [Corner; 3], edges: &mut Edges) -> Result<()> {
    mesh.triangles[i].indices = t.map(|c| c.i);
    mesh.triangles[i].normals = t.map(|c| c.n);
    mesh.charts[i].1 = t.map(|c| c.t);
    insert(mesh, i, edges)
}

fn append(mesh: &mut Mesh, source: usize, t: [Corner; 3], edges: &mut Edges) -> Result<usize> {
    let i = mesh.triangles.len();
    let src = &mesh.triangles[source];
    mesh.triangles.push(crate::mesh::Triangle {
        indices: t.map(|c| c.i),
        normals: t.map(|c| c.n),
        feature: src.feature,
        panel: src.panel,
        machined: src.machined,
    });
    mesh.charts.push((mesh.charts[source].0, t.map(|c| c.t)));
    insert(mesh, i, edges)?;
    Ok(i)
}

// Re-triangulate the entire supporting facet, including any new midpoints
// on its boundary. No undirected edge is split on just one side.
fn retriangulate(mesh: &mut Mesh, group: &mut Vec<usize>, n: V3, edges: &mut Edges) -> Result<()> {
    let x = n.any_orthonormal_vector();
    let y = n.cross(x);
    let mut map = BTreeMap::new();
    let mut directed = BTreeSet::new();
    let mut points = Vec::new();
    let mut attrs = Vec::new();
    for &i in group.iter() {
        let t = corners(mesh, i);
        for k in 0..3 {
            let a = t[k];
            let b = t[(k + 1) % 3];
            map.entry(a.i).or_insert_with(|| {
                let p = mesh.positions[a.i as usize];
                points.push(V2::new(p.dot(x), p.dot(y)));
                attrs.push(a);
                points.len() - 1
            });
            if !directed.remove(&(b.i, a.i)) {
                directed.insert((a.i, b.i));
            }
        }
        remove(mesh, i, edges);
    }
    let boundary = directed.iter().map(|(a, b)| [map[a], map[b]]).collect();
    let faces = crate::planar::refine(&mut points, &boundary, 6)
        .map_err(|e| Error::new("invalid_csg_patch", format!("facet {}: {e}", group[0])))?;
    let added = points.len() - attrs.len();
    if faces.len() != group.len() + 2 * added {
        return Err(Error::new(
            "invalid_csg_patch",
            format!(
                "facet {} changed topology during constrained refinement",
                group[0]
            ),
        ));
    }
    // Steiner points are strictly inside the patch. Interpolate the
    // original face at each new position before replacing any diagonals.
    for &p in &points[attrs.len()..] {
        let q = x * p.x + y * p.y;
        let corner = group
            .iter()
            .find_map(|&i| {
                let t = corners(mesh, i);
                let [a, b, c] = t.map(|v| mesh.positions[v.i as usize]);
                let inv = (b - a).cross(c - a).dot(n).recip();
                let u = (q - a).cross(c - a).dot(n) * inv;
                let v = (b - a).cross(q - a).dot(n) * inv;
                let w = ONE - u - v;
                if w.min(u).min(v) < -(num(1) / num(10000000u128)) {
                    return None;
                }
                let position = a * w + b * u + c * v;
                let [a, b, c] = t;
                let normal = (a.n * w + b.n * u + c.n * v).normalize();
                let uv = a.t * w + b.t * u + c.t * v;
                Some((normal, uv, position))
            })
            .ok_or_else(|| {
                Error::new(
                    "invalid_csg_patch",
                    format!("Steiner point outside source facet {}", group[0]),
                )
            })?;
        let (normal, uv, position) = corner;
        attrs.push(Corner {
            i: mesh.positions.len() as u32,
            n: normal,
            t: uv,
        });
        mesh.positions.push(position);
    }
    let first = group[0];
    for (k, f) in faces.into_iter().enumerate() {
        let t = f.map(|i| attrs[i]);
        if k < group.len() {
            replace(mesh, group[k], t, edges)?;
        } else {
            group.push(append(mesh, first, t, edges)?);
        }
    }
    Ok(())
}

pub fn refine(
    mesh: &mut Mesh,
    planes: &[V3],
    exclude: &mut BTreeSet<usize>,
    world: Affine,
    limit: Q,
) -> Result<usize> {
    let eps = precision(mesh);
    let mut edges = Edges::new();
    let mut work = BTreeSet::new();
    for i in 0..mesh.triangles.len() {
        insert(mesh, i, &mut edges)?;
        if aspect(mesh, i, world) > limit {
            work.insert(i);
        }
    }
    let mut membership = vec![usize::MAX; mesh.triangles.len()];
    let mut patches = Vec::new();
    for i in 0..membership.len() {
        if membership[i] != usize::MAX {
            continue;
        }
        let mut group = Vec::new();
        let mut stack = vec![i];
        let origin = mesh.positions[mesh.triangles[i].indices[0] as usize];
        while let Some(j) = stack.pop() {
            if membership[j] != usize::MAX {
                continue;
            }
            membership[j] = patches.len();
            group.push(j);
            let t = corners(mesh, j);
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let &pair = edges.get(&(b.i, a.i)).ok_or_else(|| {
                    Error::new("invalid_edge", "Boolean edge is missing its twin")
                })?;
                if membership[pair] == usize::MAX
                    // Thin strips magnify storage rounding in face normals.
                    // Bound the actual distance to the first plane too, so
                    // no chain of small turns can flatten a curved surface.
                    && planes[i].dot(planes[pair]) > ONE - (num(1)/num(100000u128))
                    && mesh.triangles[pair].indices.iter().all(|&id| {
                        (mesh.positions[id as usize]-origin).dot(planes[i]).abs() <= eps*TWO
                    })
                    && mesh.triangles[i].feature == mesh.triangles[pair].feature
                    && mesh.triangles[i].panel == mesh.triangles[pair].panel
                    && mesh.triangles[i].machined == mesh.triangles[pair].machined
                    && exclude.contains(&i) == exclude.contains(&pair)
                    && mesh.charts[i].0 == mesh.charts[pair].0
                {
                    let q = corners(mesh, pair);
                    if q.iter().any(|c| c.i == a.i && c.t == a.t)
                        && q.iter().any(|c| c.i == b.i && c.t == b.t)
                    {
                        stack.push(pair);
                    }
                }
            }
        }
        patches.push(group);
    }
    let mut pending: BTreeSet<_> = work.into_iter().map(|i| membership[i]).collect();
    let start = mesh.positions.len();
    while !pending.is_empty() {
        let mut split = BTreeSet::new();
        for k in std::mem::take(&mut pending) {
            let group = &mut patches[k];
            if group.len() > 1 {
                let first = group[0];
                let before = mesh.triangles.len();
                retriangulate(mesh, group, planes[first], &mut edges)?;
                membership.resize(mesh.triangles.len(), k);
                if exclude.contains(&first) {
                    exclude.extend(before..mesh.triangles.len());
                }
            }
            let mut boundary = Vec::new();
            for &index in group.iter() {
                let ids = mesh.triangles[index].indices;
                for j in 0..3 {
                    let (a, b) = (ids[j], ids[(j + 1) % 3]);
                    if membership[edges[&(b, a)]] != k {
                        let x = mesh.positions[a as usize];
                        let y = mesh.positions[b as usize];
                        boundary.push((
                            a,
                            b,
                            (x + y) * MID,
                            x.distance_squared(y) * (num(25) / num(100)),
                        ));
                    }
                }
            }
            for &i in group.iter() {
                let t = corners(mesh, i);
                if aspect(mesh, i, world) <= limit {
                    continue;
                }
                // At a corner bounded by two immutable facet edges every
                // possible triangulation has aspect >= 1 / sin(angle).
                // Splitting an already impossible wedge only makes it thinner.
                for j in 0..3 {
                    let [a, b, c] = [j, (j + 1) % 3, (j + 2) % 3].map(|l| t[l].i);
                    if membership[edges[&(b, a)]] == k || membership[edges[&(a, c)]] == k {
                        continue;
                    }
                    let [p, q, r] =
                        [a, b, c].map(|id| world.transform_point3(mesh.positions[id as usize]));
                    let (u, v) = (q - p, r - p);
                    if u.dot(v) > ZERO && u.cross(v).length() * limit < u.length() * v.length() {
                        return Err(Error::new(
                            "sliver",
                            format!(
                                "face {i}: constrained corner {a} at {p} cannot meet edge/altitude limit {limit}"
                            ),
                        ));
                    }
                }
                let lengths = [0, 1, 2].map(|j| {
                    world
                        .transform_vector3(
                            mesh.positions[t[j].i as usize]
                                - mesh.positions[t[(j + 1) % 3].i as usize],
                        )
                        .length_squared()
                });
                let j = (0..3).max_by(|&a, &b| lengths[a].cmp(&lengths[b])).unwrap();
                let (mut a, mut b) = (t[j].i, t[(j + 1) % 3].i);
                // Resolve encroachment first: inserting a midpoint inside
                // a boundary's diametral disk can only make a sharper wedge.
                let mid = (mesh.positions[a as usize] + mesh.positions[b as usize]) * MID;
                if let Some(&(x, y, _, _)) = boundary
                    .iter()
                    .filter(|&&(_, _, centre, r2)| mid.distance_squared(centre) < r2)
                    .max_by(|a, b| a.3.cmp(&b.3))
                {
                    a = x;
                    b = y;
                }
                split.insert((a.min(b), a.max(b)));
            }
        }
        for (a, b) in split {
            let (p, q) = (mesh.positions[a as usize], mesh.positions[b as usize]);
            if p.distance(q) <= num(4) * eps {
                return Err(Error::new(
                    "sliver",
                    format!("unresolvable corner at {p}, {q}"),
                ));
            }
            let mid = mesh.positions.len() as u32;
            mesh.positions.push((p + q) * MID);
            for (x, y) in [(a, b), (b, a)] {
                let i = edges[&(x, y)];
                let mut t = corners(mesh, i);
                t.rotate_left(
                    mesh.triangles[i]
                        .indices
                        .iter()
                        .position(|&v| v == x)
                        .unwrap(),
                );
                let [a, b, c] = t;
                let m = Corner {
                    i: mid,
                    n: (a.n + b.n).normalize(),
                    t: (a.t + b.t) * MID,
                };
                remove(mesh, i, &mut edges);
                let appended = append(mesh, i, [m, b, c], &mut edges)?;
                if exclude.contains(&i) {
                    exclude.insert(appended);
                }
                let k = membership[i];
                patches[k].push(appended);
                membership.push(k);
                pending.insert(k);
                replace(mesh, i, [a, m, c], &mut edges)?;
            }
        }
    }
    Ok(mesh.positions.len() - start)
}
// A seam may run exactly through an original vertex. Coalesce only the
// short intersection edges below the stock's representation precision,
// preserving Euler characteristic. Never weld unrelated positions.
pub fn canonicalize(
    mesh: &mut Mesh,
    feature: u32,
    planes: &mut Vec<V3>,
    exclude: &mut BTreeSet<usize>,
    eps: Q,
) -> Result<usize> {
    let v = mesh.positions.len();
    let mut ids: Vec<_> = (0..v as u32).collect();
    let root = |ids: &[u32], mut i: u32| {
        while ids[i as usize] != i {
            i = ids[i as usize];
        }
        i
    };
    let mut m = 0;
    for t in &mesh.triangles {
        if t.feature != feature {
            continue;
        }
        for k in 0..3 {
            let a = t.indices[k];
            let b = t.indices[(k + 1) % 3];
            if (mesh.positions[a as usize].distance(mesh.positions[b as usize])) <= eps {
                let (a, b) = (root(&ids, a), root(&ids, b));
                if a != b {
                    ids[a.max(b) as usize] = a.min(b);
                    m += 1;
                }
            }
        }
    }
    if m > 0 {
        let mut positions = Vec::new();
        let mut remap = BTreeMap::new();
        let mut next = BTreeSet::new();
        let mut dropped = 0;
        let base = std::mem::take(planes);
        let mut uv = BTreeMap::<(u32, u32), Vec<V2>>::new();
        let charts = std::mem::take(&mut mesh.charts);
        for (i, (mut t, (key, mut chart))) in std::mem::take(&mut mesh.triangles)
            .into_iter()
            .zip(charts)
            .enumerate()
        {
            let [a, b, c] = t.indices.map(|j| root(&ids, j));
            if a == b || b == c || a == c {
                dropped += 1;
                continue;
            }
            for (k, j) in [a, b, c].into_iter().enumerate() {
                t.indices[k] = *remap.entry(j).or_insert_with(|| {
                    positions.push(mesh.positions[j as usize]);
                    positions.len() as u32 - 1
                });
                let values = uv.entry((key, j)).or_default();
                if let Some(&p) = values
                    .iter()
                    .find(|p| (**p).distance(chart[k]) <= num(4) * eps)
                {
                    chart[k] = p;
                } else {
                    values.push(chart[k]);
                }
            }
            if exclude.contains(&i) {
                next.insert(mesh.triangles.len());
            }
            planes.push(base[i]);
            mesh.triangles.push(t);
            mesh.charts.push((key, chart));
        }
        if dropped != 2 * m || positions.len() + m != v {
            return Err(Error::new(
                "invalid_edge",
                "seam contraction would change topology",
            ));
        }
        mesh.positions = positions;
        *exclude = next;
    }
    Ok(m)
}
