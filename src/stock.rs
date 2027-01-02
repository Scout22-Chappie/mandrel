//! Fixed-point surface construction shared by both command front ends.
use crate::{
    error::{Error, Result},
    fixed::*,
};
#[derive(Default)]
pub struct Surface {
    pub positions: Vec<V3>,
    pub triangles: Vec<Face>,
    pub charts: Vec<(u32, [V2; 3])>,
    pub machining_caps: Vec<(u32, u32, Q, Q)>,
}
pub struct Face {
    pub indices: [u32; 3],
    pub normals: [V3; 3],
    pub machined: bool,
}
impl Surface {
    pub fn triangle(&mut self, indices: [u32; 3], normals: [V3; 3]) {
        self.triangles.push(Face {
            indices,
            normals,
            machined: false,
        });
    }

    pub fn mapped(&mut self, indices: [u32; 3], normals: [V3; 3], key: u32, uv: [V2; 3]) {
        self.triangle(indices, normals);
        self.charts.push((key, uv));
    }

    fn quad(&mut self, [a, b, c, d]: [u32; 4], [na, nb, nc, nd]: [V3; 4]) {
        self.triangle([a, b, c], [na, nb, nc]);
        self.triangle([a, c, d], [na, nc, nd]);
    }
}

pub(crate) fn positive(name: &str, x: Q) -> Result<()> {
    if x.is_finite() && x > ZERO {
        Ok(())
    } else {
        Err(Error::new(
            "invalid_dimension",
            format!("{name} must be finite and > 0, got {x}"),
        ))
    }
}

pub(crate) fn count(name: &str, n: u32, min: u32) -> Result<()> {
    if !(min..=1024).contains(&n) {
        return Err(Error::new(
            "invalid_count",
            format!("{name} must be {min}..=1024, got {n}"),
        ));
    }
    Ok(())
}

// +Y up. In the x,z plane, CCW triangles point toward -Y.
pub fn extrude(points: &[V2], height: Q, caps: &[[u32; 3]]) -> Result<Surface> {
    let mut mesh = Surface::default();
    let n = points.len() as u32;
    for y in [-height * MID, height * MID] {
        mesh.positions
            .extend(points.iter().map(|p| V3::new(p.x, y, p.y)));
    }
    for &[a, b, c] in caps {
        mesh.triangle([a, b, c], [-V3::Y; 3]);
        mesh.triangle([n + a, n + c, n + b], [V3::Y; 3]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let edge = mesh.positions[j as usize] - mesh.positions[i as usize];
        let normal = V3::Y.cross(edge).normalize();
        mesh.quad([i, n + i, n + j, j], [normal; 4]);
    }
    Ok(mesh)
}

pub(crate) fn triangulate(points: &[V2]) -> Result<Vec<[u32; 3]>> {
    let n = points.len();
    if !(3..=1024).contains(&n) {
        return Err(Error::new(
            "invalid_count",
            format!("points must have 3..=1024 entries, got {n}"),
        ));
    }
    let p = points;
    for i in 0..n {
        let j = (i + 1) % n;
        if !p[i].is_finite()
            || determinant(p[(i + n - 1) % n], p[i], p[j]) == bnum::types::I1024::default()
        {
            return Err(Error::new(
                "invalid_polygon",
                format!("point {i} is non-finite, repeated or collinear"),
            ));
        }
    }
    simple_loop(p)?;

    let mut polygon: Vec<_> = (0..n).collect();
    let mut caps = Vec::with_capacity(n - 2);
    while polygon.len() >= 3 {
        let len = polygon.len();
        let mut ear = None;
        for i in 0..len {
            let a = polygon[(i + len - 1) % len];
            let b = polygon[i];
            let c = polygon[(i + 1) % len];
            if determinant(p[a], p[b], p[c]) <= bnum::types::I1024::default() {
                continue;
            }
            let occupied = polygon.iter().any(|&k| {
                k != a
                    && k != b
                    && k != c
                    && determinant(p[a], p[b], p[k]) >= bnum::types::I1024::default()
                    && determinant(p[b], p[c], p[k]) >= bnum::types::I1024::default()
                    && determinant(p[c], p[a], p[k]) >= bnum::types::I1024::default()
            });
            if !occupied {
                caps.push([a as u32, b as u32, c as u32]);
                ear = Some(i);
                break;
            }
        }
        polygon.remove(ear.ok_or_else(|| Error::new("invalid_polygon", "no non-degenerate ear"))?);
    }
    Ok(caps)
}

// A cylinder is the equal-radius case. A wall adds a concentric inner
// surface and two annuli, while a true cone has exactly one apex.
pub fn frustum(r: Q, t: Q, h: Q, n: u32, wall: Option<Q>) -> Result<Surface> {
    positive("radius", r)?;
    positive("height", h)?;
    count("segments", n, 3)?;
    if !t.is_finite() || t < ZERO {
        return Err(Error::new(
            "invalid_dimension",
            format!("top_radius must be finite and >= 0, got {t}"),
        ));
    }
    if let Some(w) = wall {
        positive("wall", w)?;
        if w >= r.min(t) {
            return Err(Error::new(
                "invalid_dimension",
                format!("wall {w} must be less than both radii {r}, {t}"),
            ));
        }
    }
    let mut mesh = Surface::default();
    let dy = V3::Y * (MID * h);
    let ring = |radius: Q, offset: V3| (0..n).map(move |i| radial(i, n) * radius + offset);
    mesh.positions.extend(ring(r, -dy));
    if t > ZERO {
        mesh.positions.extend(ring(t, dy));
    } else {
        mesh.positions.push(dy);
    }
    if let Some(w) = wall {
        mesh.positions.extend(ring(r - w, -dy));
        mesh.positions.extend(ring(t - w, dy));
    } else {
        mesh.positions.push(-dy);
        if t > ZERO {
            mesh.positions.push(dy);
        }
    }
    let normal = |i| (radial(i, n) * h + V3::Y * (r - t)).normalize();
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b) = (normal(i), normal(j));
        if t == ZERO {
            mesh.triangle([i, n, j], [a, (a + b).normalize(), b]);
            mesh.triangle([n + 1, i, j], [-V3::Y; 3]);
            continue;
        }
        mesh.quad([i, n + i, n + j, j], [a, a, b, b]);
        if wall.is_some() {
            let (u, v) = (2 * n + i, 2 * n + j);
            mesh.quad([u, v, n + v, n + u], [-a, -b, -b, -a]);
            mesh.quad([i, j, v, u], [-V3::Y; 4]);
            mesh.quad([n + i, n + u, n + v, n + j], [V3::Y; 4]);
        } else {
            mesh.triangle([2 * n, i, j], [-V3::Y; 3]);
            mesh.triangle([2 * n + 1, n + j, n + i], [V3::Y; 3]);
        }
    }
    Ok(mesh)
}

pub fn sphere(radius: Q, segments: u32, rings: u32) -> Result<Surface> {
    positive("radius", radius)?;
    count("segments", segments, 3)?;
    count("rings", rings, 2)?;
    let mut mesh = Surface::default();
    let n = segments;
    mesh.positions.push(-V3::Y);
    for j in 1..rings {
        let (r, y) = (PI * q(j) / q(rings)).sin_cos();
        mesh.positions
            .extend((0..n).map(|i| radial(i, n) * r - V3::Y * y));
    }
    let north = mesh.positions.len() as u32;
    mesh.positions.push(V3::Y);
    for i in 0..n {
        let j = (i + 1) % n;
        for indices in [[0, 1 + i, 1 + j], [north, north - n + j, north - n + i]] {
            let normals = indices.map(|k| mesh.positions[k as usize]);
            mesh.triangle(indices, normals);
        }
        for row in 0..rings - 2 {
            let a = 1 + row * n + i;
            let b = 1 + row * n + j;
            let indices = [a, a + n, b + n, b];
            mesh.quad(indices, indices.map(|k| mesh.positions[k as usize]));
        }
    }
    for p in &mut mesh.positions {
        *p *= radius;
    }
    Ok(mesh)
}
