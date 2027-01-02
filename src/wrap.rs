//! Closed cloth/plate laminates projected from internal fitting rails,
//! and curved membranes sharing the same double-wall topology.
use crate::fixed::{V3 as V, q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    mesh::Mesh,
};
use serde::Deserialize;

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Rail {
    origin_mm: V,
    across_mm: V,
    outward: V,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Wrap {
    pub base: String,
    rails: Vec<Rail>,
    steps: [usize; 2],
    gap_mm: Q,
    thickness_mm: Q,
    #[serde(default)]
    crown_mm: Q,
}
fn bad(m: impl Into<String>) -> Error {
    Error::new("invalid_panel", m)
}
impl Wrap {
    pub fn build(&self, base: &Mesh) -> Result<Mesh> {
        let Self {
            rails,
            steps: [w, h],
            gap_mm,
            thickness_mm,
            crown_mm,
            ..
        } = self;
        if rails.len() < 2
            || *gap_mm <= ZERO
            || *crown_mm < ZERO
            || rails.iter().any(|r| {
                r.across_mm.length() < (num(1) / num(10)) || r.outward.length() < num(1) / num(10)
            })
        {
            return Err(bad(
                "need at least two nonzero projection rails and positive stand-off",
            ));
        }
        let points = base.positions.to_vec();
        let hull = Solid::surface(&points, base.triangles.iter().enumerate(), ONE);
        let mut mesh = sheet(*w, *h, *thickness_mm, |u, v| {
            let s = v * num(rails.len() - 1);
            let i = (s.int() as usize).min(rails.len() - 2);
            let mix = |key: fn(&Rail) -> V| {
                let a = key(&rails[i]);
                let b = key(&rails[i + 1]);
                let p = if i > 0 {
                    key(&rails[i - 1])
                } else {
                    a * TWO - b
                };
                let q = if i + 2 < rails.len() {
                    key(&rails[i + 2])
                } else {
                    b * TWO - a
                };
                let t = s - num(i);
                a + MID
                    * t
                    * (b - p
                        + t * (TWO * p - num(5) * a + num(4) * b - q
                            + t * (num(3) * (a - b) + q - p)))
            };
            let start = (mix(|r| r.origin_mm) + (TWO * u - ONE) * mix(|r| r.across_mm))
                * (num(1) / num(1000));
            let dir = mix(|r| r.outward).normalize();
            let mut best = Q::MAX;
            let mut normal = V::ZERO;
            hull.layers(start, dir, |idx, bary| {
                let f = &base.triangles[idx];
                let [a, b, c] = f.indices.map(|k| points[k as usize]);
                let [x, y, z] = bary;
                let distance = (a * x + b * y + c * z - start).dot(dir);
                if distance < best {
                    best = distance;
                    normal = (f.normals[0] * x + f.normals[1] * y + f.normals[2] * z).normalize();
                }
            });
            if best == Q::MAX || !best.is_finite() || normal.dot(dir) < (num(18) / num(100)) {
                return Err(bad(format!(
                    "{} rail {s:.2} cross {u:.3}: no outward support",
                    self.base
                )));
            }
            let crown = *crown_mm * (num(4) * u * (ONE - u)) * (num(4) * v * (ONE - v));
            Ok((
                (start + dir * best) + normal * (*gap_mm * num(1) / num(1000)),
                normal,
                crown,
            ))
        })?;
        mesh.support = Some(self.base.clone());
        Ok(mesh)
    }
}
pub fn membrane(center: V, r: Q, open: Q) -> Result<Mesh> {
    if r < num(4) || !((num(920) / num(10))..=num(127)).contains(&open) {
        return Err(bad("membrane needs a globe and 92..127 degrees of travel"));
    }
    let mut m = sheet(40, 44, num(112) / num(100), |u, v| {
        let a = (num(150) * u - num(75)).to_radians();
        let b = (num(150) * v - num(75) + open).to_radians();
        let n = V::new(a.sin(), a.cos() * b.sin(), a.cos() * b.cos());
        Ok((
            (center + n * (r + num(173) / num(100))) * num(1) / num(1000),
            n,
            ZERO,
        ))
    })?;
    m.glide = Some((center / num(1000), open.to_radians()));
    Ok(m)
}
fn sheet(w: usize, h: usize, depth: Q, point: impl Fn(Q, Q) -> Result<(V, V, Q)>) -> Result<Mesh> {
    if !(2..=512).contains(&w) || !(2..=512).contains(&h) || depth <= ZERO {
        return Err(bad("invalid grid or wall"));
    }
    let mut m = crate::stock::Surface::default();
    let ix = |i: usize, j: usize| (2 * (j * (w + 1) + i)) as u32;
    let mut normals = Vec::new();
    for j in 0..=h {
        for i in 0..=w {
            let (p, n, puff) = point(num(i) / num(w), num(j) / num(h))?;
            m.positions
                .extend([p + n * ((depth + puff) * num(1) / num(1000)), p]);
            normals.extend([n, -n]);
        }
    }
    let p = |i, j| m.positions[ix(i, j) as usize];
    let du = (0..w)
        .map(|i| p(i, h / 2).distance(p(i + 1, h / 2)))
        .sum::<Q>()
        / num(w);
    let dv = (0..h)
        .map(|j| p(w / 2, j).distance(p(w / 2, j + 1)))
        .sum::<Q>()
        / num(h);
    let flip = (p(1, 0) - p(0, 0)).cross(p(0, 1) - p(0, 0)).dot(normals[0]) < ZERO;
    let mut rim = vec![];
    let mut groups = vec![];
    for j in 0..h {
        for i in 0..w {
            let mut quad = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            if flip {
                quad.swap(1, 3)
            }
            let ids = quad.map(|(a, b)| ix(a, b));
            let tex = quad.map(|(a, b)| V2::new(num(a) * du, num(b) * dv));
            let group = 2 * ((j / 12) * w.div_ceil(12) + i / 12) as u32;
            for tri in [[0, 1, 2], [0, 2, 3]] {
                for layer in 0..=1 {
                    let mut indices = tri.map(|k| ids[k] + layer);
                    let mut uv = tri.map(|k| tex[k]);
                    if layer == 1 {
                        indices.swap(1, 2);
                        uv.swap(1, 2);
                    }
                    let [a, b, c] = indices.map(|x| m.positions[x as usize]);
                    let n = (b - a).cross(c - a).normalize();
                    let ns = indices
                        .map(|x| normals[x as usize].lerp(n, num(16) / num(100)).normalize());
                    m.mapped(indices, ns, layer, uv);

                    groups.push(group + layer);
                }
            }
            for k in 0..4 {
                let (x, y) = quad[k];
                let (u, v) = quad[(k + 1) % 4];
                if (x == u && (x == 0 || x == w)) || (y == v && (y == 0 || y == h)) {
                    rim.push((ids[k], ids[(k + 1) % 4]));
                }
            }
        }
    }
    let mut next: std::collections::BTreeMap<_, _> = rim.into_iter().collect();
    let mut a = 0;
    let mut length = ZERO;
    while !next.is_empty() {
        let b = next.remove(&a).unwrap();
        let end = length + m.positions[a as usize].distance(m.positions[b as usize]);
        let ids = [a, a + 1, b + 1, b];
        let d = depth * (num(1) / num(1000));
        let tex = [
            V2::new(length, ZERO),
            V2::new(length, d),
            V2::new(end, d),
            V2::new(end, ZERO),
        ];
        for tri in [[0, 1, 2], [0, 2, 3]] {
            let idx = tri.map(|k| ids[k]);
            let [x, y, z] = idx.map(|k| m.positions[k as usize]);
            m.mapped(
                idx,
                [(y - x).cross(z - x).normalize(); 3],
                2 * (w.div_ceil(12) * h.div_ceil(12)) as u32,
                tri.map(|k| tex[k]),
            );
        }
        length = end;
        a = b;
    }
    let mut m = crate::mesh::surface(m)?;
    for (t, (key, _)) in m.triangles.iter_mut().zip(&m.charts).take(groups.len()) {
        t.panel = 1 + *key as u8;
    }
    m.panel_uv = m.charts.iter().map(|(_, t)| *t).collect();
    crate::lscm::unwrap(&mut m, groups)?;
    Ok(m)
}
