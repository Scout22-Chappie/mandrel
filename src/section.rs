//! Cut the exact positioned triangles submitted to D3D. Edge identities
//! stitch the intersection loops. Crossing any constraint toggles the
//! interior, so annular piston bores and nested voids stay open.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    scene::Part,
};
use serde::Serialize;

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Serialize)]
pub struct Plane {
    pub normal: V3,
    pub offset: Q,
}

impl Plane {
    pub fn parse(text: &str) -> Result<Self> {
        let invalid = || {
            Error::new(
                "invalid_clip",
                "expected four finite nx,ny,nz,offset values with nonzero normal",
            )
        };
        let numbers: Vec<_> = text
            .split(',')
            .map(|v| v.trim().parse::<Q>().map_err(|_| invalid()))
            .collect::<Result<_>>()?;
        let [x, y, z, d]: [Q; 4] = numbers.try_into().map_err(|_| invalid())?;
        let n = V3::new(x, y, z);
        let offset = d / n.length();
        let normal = n.normalize();
        if !normal.is_normalized() || !offset.is_finite() {
            return Err(invalid());
        }
        Ok(Self { normal, offset })
    }
}

pub struct Cap {
    pub xyz: [V3; 3],
    pub uv: [[Q; 2]; 3],
    pub boundary: u32,
}

#[derive(Default)]
pub struct Slice {
    pub segments: Vec<[V3; 2]>,
    pub distance: Vec<Q>,
    pub faces: Vec<Cap>,
    pub area: Q,
    pub loops: usize,
    pub perimeter: Q,
}

pub fn cut(part: &Part, plane: Plane) -> Result<Slice> {
    let n = plane.normal;
    let p: Vec<_> = part.positions().collect();
    // Resolve on-plane vertices at the input storage precision once. Both
    // the GPU clip distance and edge interpolation use this same value.
    let eps = part.bounds.extent().max_element() * (ONE / q(1 << 23));
    let value: Vec<_> = p
        .iter()
        .map(|v| {
            let d = plane.offset - n.dot(*v);
            if d.abs() <= eps { ZERO } else { d }
        })
        .collect();
    let mut slice = Slice {
        distance: value,
        ..Slice::default()
    };
    let d = &slice.distance;
    if !d.iter().any(|&v| v < ZERO) || !d.iter().any(|&v| v > ZERO) {
        return Ok(slice);
    }
    let u = if n.x.abs() < (q(8) / q(10)) {
        V3::X
    } else {
        V3::Y
    };
    let v = n.cross(u).normalize();
    let u = v.cross(n).normalize();
    let mut ids = BTreeMap::new();
    let mut points = Vec::new();
    let mut lines = BTreeSet::new();
    for t in &part.mesh.triangles {
        let mut edge = [0usize; 2];
        let mut crossings = 0;
        for k in 0..3 {
            let mut a = t.indices[k] as usize;
            let mut b = t.indices[(k + 1) % 3] as usize;
            if (d[a] < ZERO) == (d[b] < ZERO) {
                continue;
            }
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            let ab = if d[a] == ZERO {
                (a, a)
            } else if d[b] == ZERO {
                (b, b)
            } else {
                (a, b)
            };
            edge[crossings] = *ids.entry(ab).or_insert_with(|| {
                let q = if ab.0 == ab.1 {
                    p[ab.0]
                } else {
                    let t = d[a] / (d[a] - d[b]);
                    p[a].lerp(p[b], t)
                };
                points.push(V2::new(q.dot(u), q.dot(v)));
                points.len() - 1
            });
            crossings += 1;
        }
        if crossings == 2 && edge[0] != edge[1] {
            edge.sort_unstable();
            // A tangent edge produces two opposite segments with no area.
            if !lines.insert(edge) {
                lines.remove(&edge);
            }
        }
    }
    let error = |s: String| Error::new("invalid_section", s).part(&part.id);
    let mut graph = vec![vec![]; points.len()];
    for &[a, b] in &lines {
        graph[a].push(b);
        graph[b].push(a);
        let (x, y) = (points[a], points[b]);
        slice
            .segments
            .push([x, y].map(|q| u * q.x + v * q.y + n * plane.offset));
        slice.perimeter += (x.x - y.x).hypot(x.y - y.y);
    }
    let mut seen = vec![false; points.len()];
    for i in 0..graph.len() {
        if graph[i].len() % 2 != 0 {
            return Err(error(format!("open contour at intersection {i}")));
        }
        if seen[i] || graph[i].is_empty() {
            continue;
        }
        let mut stack = vec![i];
        while let Some(j) = stack.pop() {
            if !seen[j] {
                seen[j] = true;
                stack.extend(graph[j].iter().copied());
            }
        }
        slice.loops += 1;
    }
    for (tri, boundary) in crate::planar::triangulate(&points, &lines).map_err(error)? {
        let corners = tri.map(|i| points[i]);
        let xyz = corners.map(|p| u * p.x + v * p.y + n * plane.offset);
        let uv = corners.map(V2::to_array);
        let [a, b, c] = corners;
        slice.area += (b - a).perp_dot(c - a) * MID;
        slice.faces.push(Cap { xyz, uv, boundary });
    }
    if !slice.area.is_finite() || !slice.perimeter.is_finite() {
        return Err(error("section exceeds fixed-point range".into()));
    }
    if slice.faces.is_empty() {
        return Err(error("plane crosses stock without a closed area".into()));
    }
    Ok(slice)
}
