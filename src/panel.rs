//! Closed laminates on a periodic Catmull-Rom control net. The same
//! last can carry many separate die cuts, each with independent hems.
use crate::fixed::{V3 as V, q as num, *};
#[cfg(test)]
use crate::legacy_numeric::Measure;
use crate::{
    error::{Error, Result},
    mesh::Mesh,
};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
pub struct Surface(Vec<Vec<V>>);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    surface: String,
    // (u, lower v, upper v) with uniform station spacing in pattern space.
    rails: Vec<V>,
    steps: [usize; 2],
    gap_mm: [Q; 2],
    thickness_mm: Q,
    #[serde(default)]
    puff_mm: Q,
    #[serde(default)]
    periodic: bool,
    #[serde(default)]
    stitch: bool,
    // Grid centres & radii. Map the square boundary to an ellipse.
    #[serde(default)]
    punches: Vec<[usize; 3]>,
}
fn bad(s: impl Into<String>) -> Error {
    Error::new("invalid_panel", s)
}
fn cubic(t: Q, [a, b, c, d]: [V; 4]) -> V {
    b + MID
        * t
        * (c - a + t * (TWO * a - num(5) * b + num(4) * c - d + t * (num(3) * (b - c) + d - a)))
}
fn open(t: Q, n: usize, f: impl Fn(usize) -> V) -> V {
    let i = (t.int() as usize).min(n - 2);
    let b = f(i);
    let c = f(i + 1);
    cubic(
        t - num(i),
        [
            if i == 0 { TWO * b - c } else { f(i - 1) },
            b,
            c,
            if i + 2 == n { TWO * c - b } else { f(i + 2) },
        ],
    )
}
impl Surface {
    fn sample(&self, u: Q, v: Q) -> V {
        let i = u.int() as i64;
        open(v, self.0.len(), |k| {
            let row = &self.0[k];
            cubic(
                u - num(i),
                [-1, 0, 1, 2].map(|d| row[(i + d).rem_euclid(row.len() as i64) as usize]),
            )
        })
    }
}
impl Pattern {
    pub fn build(&self, nets: &BTreeMap<String, Surface>) -> Result<Mesh> {
        let net = nets
            .get(&self.surface)
            .ok_or_else(|| bad(format!("missing surface {}", self.surface)))?;
        let [nu, nv] = self.steps;
        let r = &self.rails;
        if net.0.len() < 2
            || net.0[0].len() < 4
            || net.0.iter().any(|row| row.len() != net.0[0].len())
            || nu < 3
            || nv < 2
            || nu > 4096
            || nv > 4096
            || nu * nv > 1000000
            || r.len() < 2
            || r.windows(2).any(|s| s[0].x >= s[1].x)
            || self.thickness_mm <= ZERO
            || self.puff_mm < ZERO
        {
            return Err(bad("invalid grid, rails, or layer thickness"));
        }
        if self.periodic
            && (r[r.len() - 1] - r[0] - V::X * num(net.0[0].len())).length()
                > (num(1) / num(1000000u128))
        {
            return Err(bad("closed band must span one period"));
        }
        for (k, &[a, b, h]) in self.punches.iter().enumerate() {
            if h < 2
                || a >= nu
                || b >= nv
                || h >= a.min(b).min(nu - a).min(nv - b)
                || self.punches[..k]
                    .iter()
                    .any(|&[x, y, z]| a.abs_diff(x).max(b.abs_diff(y)) <= h + z)
            {
                return Err(bad(format!("invalid or touching punch {k}")));
            }
        }
        let mut mesh = crate::stock::Surface::default();
        let mut stitches = Vec::new();
        let idx =
            |i: usize, j: usize| (if self.periodic && i == nu { 0 } else { i }) * (nv + 1) + j;
        let mut grid = vec![None; (nu + 1) * (nv + 1)];
        let mut dist = Vec::new();
        let mut length = ZERO;
        let mut width = ZERO;
        for i in 0..=nu {
            for j in 0..=nv {
                if i == nu && self.periodic {
                    continue;
                }
                let (mut x, mut y) = (num(i), num(j));
                if let Some(&[a, b, h]) = self
                    .punches
                    .iter()
                    .find(|&&[a, b, h]| i.abs_diff(a).max(j.abs_diff(b)) <= h)
                {
                    if i.abs_diff(a).max(j.abs_diff(b)) < h {
                        continue;
                    }
                    let dx = x - num(a);
                    let dy = y - num(b);
                    let s = num(h) / dx.hypot(dy);
                    x = num(a) + s * dx;
                    y = num(b) + s * dy;
                }
                let t = y / num(nv);
                let guide = open(x * num(r.len() - 1) / num(nu), r.len(), |k| r[k]);
                let u = guide.x;
                let v = guide.y * (ONE - t) + guide.z * t;
                if guide.y >= guide.z || v < ZERO || v > num(net.0.len() - 1) {
                    return Err(bad(format!("invalid rail at {u}, {v}")));
                }
                let pos = net.sample(u, v);
                let du =
                    net.sample(u + num(1) / num(10000), v) - net.sample(u - num(1) / num(10000), v);
                let dv =
                    net.sample(u, v + num(1) / num(10000)) - net.sample(u, v - num(1) / num(10000));
                let n = du
                    .cross(dv)
                    .try_normalize()
                    .ok_or_else(|| bad("singular net"))?;
                let off = self.gap_mm[0] * (ONE - t) + self.gap_mm[1] * t;
                let thick = self.thickness_mm + self.puff_mm * (num(4) * t * (ONE - t)).sqrt();
                let id = mesh.positions.len() as u32;
                for d in [off + thick, off] {
                    mesh.positions.push((pos + d * n) * (num(1) / num(1000)));
                }
                grid[idx(i, j)] = Some((id, V2::new(x, y)));
                let w = pos
                    .distance(net.sample(u, guide.y))
                    .min(pos.distance(net.sample(u, guide.z)));
                let end = if self.periodic {
                    w
                } else {
                    w.min(pos.distance(net.sample(r[0].x, v)))
                        .min(pos.distance(net.sample(r.last().unwrap().x, v)))
                };
                dist.extend([end, num(100)]);
            }
        }
        let point = |i, j| grid[idx(i, j)].unwrap().0 as usize;
        for i in 0..nu {
            length += mesh.positions[point(i, 0)].distance(mesh.positions[point(i + 1, 0)])
        }
        for i in 0..nu {
            width += mesh.positions[point(i, 0)].distance(mesh.positions[point(i, nv)])
        }
        let scale = V2::new(length / num(nu), width / num(nu * nv));
        let mut edges = BTreeMap::new();
        // Cut hoop loops at regular stations and each punch centre. This
        // turns annular regions into disks without cuts through a face.
        let nuv = nu.div_ceil(24).max(if self.periodic { 4 } else { 1 });
        let nvv = nv.div_ceil(21);
        let mut groups = vec![];
        for i in 0..nu {
            for j in 0..nv {
                if self
                    .punches
                    .iter()
                    .any(|&[a, b, h]| (a - h..a + h).contains(&i) && (b - h..b + h).contains(&j))
                {
                    continue;
                }
                let q = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(x, y)| {
                    let (a, mut tex) = grid[idx(x, y)].unwrap();
                    if x == nu {
                        tex.x = num(nu)
                    }
                    (a, tex * scale)
                });
                for k in 0..4 {
                    let (a, b) = (q[k].0, q[(k + 1) % 4].0);
                    if edges.remove(&(b, a)).is_none() {
                        edges.insert((a, b), ());
                    }
                }
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let ix = t.map(|k| q[k].0);
                    let uv = t.map(|k| q[k].1);
                    let patch = if self.punches.is_empty() {
                        (i * nuv / nu) * nvv + j * nvv / nv
                    } else {
                        self.punches.iter().filter(|p| i >= p[0]).count()
                    };
                    let id = patch as u32 * 2;
                    groups.extend([id, id + 1]);
                    mesh.mapped(ix, [V3::ZERO; 3], 0, uv);
                    mesh.mapped(
                        [ix[2] + 1, ix[1] + 1, ix[0] + 1],
                        [V3::ZERO; 3],
                        1,
                        [uv[2], uv[1], uv[0]],
                    );
                    if self.stitch {
                        stitches.extend([ix.map(|k| dist[k as usize]), [num(100); 3]])
                    }
                }
            }
        }
        let mut next: BTreeMap<_, _> = edges.into_keys().collect();
        let mut key = 1;
        while let Some((&start, _)) = next.first_key_value() {
            key += 1;
            let mut x = ZERO;
            let mut a = start;
            loop {
                let b = next.remove(&a).ok_or_else(|| bad("branched boundary"))?;
                let y = x + mesh.positions[a as usize].distance(mesh.positions[b as usize]);
                let h = self.thickness_mm * (num(1) / num(1000));
                let corners = [(a, x, ZERO), (a + 1, x, h), (b + 1, y, h), (b, y, ZERO)];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    mesh.mapped(
                        t.map(|k| corners[k].0),
                        [V3::ZERO; 3],
                        key,
                        t.map(|k| V2::new(corners[k].1, corners[k].2)),
                    );
                    if self.stitch {
                        stitches.push([num(100); 3])
                    }
                }
                a = b;
                x = y;
                if a == start {
                    break;
                }
            }
        }
        // Roll the light over the edge, retaining a firm cut on the lining.
        let mut smooth = vec![V3::ZERO; mesh.positions.len()];
        for (f, (key, _)) in mesh.triangles.iter_mut().zip(&mesh.charts) {
            let [a, b, c] = f.indices.map(|i| mesh.positions[i as usize]);
            let n = (b - a).cross(c - a).normalize();
            f.normals = [n; 3];
            for i in f.indices {
                smooth[i as usize] += n * if *key > 1 { num(52) / num(100) } else { ONE }
            }
        }
        for (t, (k, _)) in mesh.triangles.iter_mut().zip(&mesh.charts) {
            let n = t.normals[0];
            t.normals = t.indices.map(|i| {
                n.lerp(
                    smooth[i as usize].normalize(),
                    if *k > 1 {
                        num(53) / num(100)
                    } else {
                        num(91) / num(100)
                    },
                )
                .normalize()
            });
        }
        // The atlas must be conformal. The textile pattern, on the other
        // hand, must continue across seams in the same warp direction.
        let mut mesh = crate::mesh::surface(mesh)?;
        mesh.stitches = stitches;
        mesh.panel_uv = mesh.charts.iter().map(|(_, t)| *t).collect();
        for (k, _) in &mut mesh.charts[groups.len()..] {
            *k += 2 * (nuv * nvv + self.punches.len()) as u32;
        }
        crate::lscm::unwrap(&mut mesh, groups)?;
        Ok(mesh)
    }
}

#[cfg(test)]
#[test]
fn padded_and_perforated_bands_are_independent_closed_laminates() {
    use crate::scene::Scene;
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/sdf_01_athletic_sneaker/sneaker.json"
    ))
    .unwrap();
    let design: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let panels = design["templates"]["trainer"].as_array().unwrap();
    let sample =
        |name: &str| panels.iter().find(|p| p["part_id"] == name).unwrap()["shape"].clone();
    let spec = serde_json::json!({"surfaces":design["surfaces"],"materials":[{"id":"plain","color":[30,30,30]}],"parts":[
        {"part_id":"stay","material":"plain","shape":sample("stayOuter")},
        {"part_id":"cuff","material":"plain","shape":sample("roll")}
    ]});
    let scene = Scene::parse(&serde_json::to_vec(&spec).unwrap()).unwrap();
    let audit = crate::quality_gate::sculpt(&scene).unwrap();
    assert_eq!(audit["pair_checks"], 1);
    let report = scene.report();
    for i in 0..2 {
        let p = &report["parts"][i];
        assert_eq!(p["euler_characteristic"], [-12, 2][i]);
        assert!(
            p["uv"]["stretch_mean"].fixed_value().unwrap()
                < (crate::fixed::q(115) / crate::fixed::q(100)),
            "{}",
            p["uv"]["stretch_mean"]
        );
        assert_eq!(p["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    }
    let mut invalid = spec;
    invalid["parts"][0]["shape"]["punches"][0] = serde_json::json!([0, 2, 3]);
    assert_eq!(
        Scene::parse(&serde_json::to_vec(&invalid).unwrap())
            .err()
            .unwrap()
            .code,
        "invalid_panel"
    );
}
