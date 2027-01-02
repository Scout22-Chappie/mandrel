//! Free-boundary least-squares conformal maps. Face labels cut the vertex
//! graph before assembly. Two distant pins remove the similarity nullspace.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::Mesh,
};
use std::collections::BTreeMap;

pub fn unwrap(mesh: &mut Mesh, groups: Vec<u32>) -> Result<()> {
    let mut islands = BTreeMap::<u32, Vec<usize>>::new();
    for (i, g) in groups.into_iter().enumerate() {
        islands.entry(g).or_default().push(i);
    }
    mesh.charts.resize(mesh.triangles.len(), Default::default());
    // A seam separates independent linear systems. Keep per-island arithmetic
    // and error ordering deterministic even for large character cages.
    let jobs: Vec<_> = islands.into_iter().collect();
    let workers = if mesh.triangles.len() >= 2048 {
        std::thread::available_parallelism()
            .expect("CPU count")
            .get()
            .min(jobs.len().max(1))
            .min(8)
    } else {
        1
    };
    let solve = |(id, faces): &(u32, Vec<usize>)| -> Result<Vec<[V2; 3]>> {
        let id = *id;
        let mut indices = BTreeMap::new();
        let mut points = vec![];
        let mut tris = vec![];
        let mut edges = BTreeMap::<(usize, usize), Q>::new();
        let mut boundary = BTreeMap::new();
        for &f in faces {
            let t = mesh.triangles[f].indices.map(|v| {
                *indices.entry(v).or_insert_with(|| {
                    points.push(mesh.positions[v as usize]);
                    points.len() - 1
                })
            });
            tris.push(t);
            for k in 0..3 {
                let [a, b, c] = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
                let x = points[a] - points[c];
                let y = points[b] - points[c];
                let area = x.cross(y).length();
                if !area.is_finite() || area <= ZERO {
                    return Err(Error::new(
                        "degenerate_triangle",
                        format!("chart {id} face {f}"),
                    ));
                }
                *edges.entry((a.min(b), a.max(b))).or_default() += x.dot(y) / area;
                if boundary.remove(&(b, a)).is_none() {
                    boundary.insert((a, b), ());
                }
            }
        }
        let n = points.len();
        let invalid = || {
            Error::new(
                "invalid_seam",
                format!("chart {id} must be a connected disk, check face labels and pins"),
            )
        };
        if n + faces.len() != edges.len() + 1 || boundary.is_empty() {
            return Err(invalid());
        }
        let far = |i: usize| {
            boundary
                .keys()
                .map(|&(a, _)| a)
                .max_by(|&a, &b| {
                    points[a]
                        .distance_squared(points[i])
                        .cmp(&points[b].distance_squared(points[i]))
                })
                .unwrap()
        };
        let a = far(0);
        let b = far(a);
        let mut diagonal = vec![ZERO; n];
        let edges: Vec<_> = edges
            .into_iter()
            .map(|((i, j), w)| {
                diagonal[i] += w;
                diagonal[j] += w;
                (i, j, w)
            })
            .collect();
        // E = Dirichlet energy minus twice the oriented UV area.
        let apply = |x: &[V2], out: &mut [V2]| {
            out.fill(V2::ZERO);
            for &(i, j, w) in &edges {
                let d = (x[i] - x[j]) * w;
                out[i] += d;
                out[j] -= d;
            }
            for &(i, j) in boundary.keys() {
                out[i] += x[j].perp();
                out[j] -= x[i].perp();
            }
            out[a] = V2::ZERO;
            out[b] = V2::ZERO;
        };
        let mut uv = vec![V2::ZERO; n];
        uv[b] = V2::X;
        let mut r = uv.clone();
        apply(&uv, &mut r);
        for x in &mut r {
            *x = -*x;
        }
        let mut p = vec![V2::ZERO; n];
        let mut projected = p.clone();
        let dot = |x: &[V2], y: &[V2]| x.iter().zip(y).map(|(a, b)| a.dot(*b)).sum::<Q>();
        let mut last = ONE;
        for step in 0..=8 * n + 20 {
            let rr = r
                .iter()
                .zip(&diagonal)
                .map(|(x, d)| x.length_squared() / *d)
                .sum::<Q>();
            if !rr.is_finite() {
                return Err(invalid());
            }
            if rr < (q(1) / q(10000000000000000000u128)) {
                break;
            }
            if step == 8 * n + 20 {
                return Err(invalid());
            }
            for i in 0..n {
                p[i] = r[i] / diagonal[i] + p[i] * (rr / last);
            }
            apply(&p, &mut projected);
            let alpha = rr / dot(&p, &projected);
            for i in 0..n {
                uv[i] += alpha * p[i];
                r[i] -= alpha * projected[i];
            }
            last = rr;
        }
        let mut result = Vec::with_capacity(faces.len());
        for (&f, t) in faces.iter().zip(tris) {
            let v = t.map(|i| uv[i]);
            if (v[1] - v[0]).perp_dot(v[2] - v[0]) <= ZERO {
                return Err(Error::new(
                    "uv_flip",
                    format!("LSCM chart {id}, face {f} at {:?}", points[t[0]]),
                ));
            }
            result.push(v);
        }
        Ok(result)
    };
    let run = |k: usize| {
        jobs.iter()
            .skip(k)
            .step_by(workers)
            .map(solve)
            .collect::<Vec<_>>()
            .into_iter()
    };
    let mut results = if workers == 1 {
        vec![run(0)]
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers).map(|k| scope.spawn(move || run(k))).collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("LSCM island"))
                .collect()
        })
    };
    for (i, (id, faces)) in jobs.into_iter().enumerate() {
        for (f, v) in faces.into_iter().zip(results[i % workers].next().unwrap()?) {
            mesh.charts[f] = (id, v);
        }
    }
    Ok(())
}
