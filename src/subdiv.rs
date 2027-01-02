use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::{Mesh, Triangle},
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
type Edge = (usize, usize);
fn edge(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}
type Face = (u32, Vec<usize>);
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cage {
    positions: Vec<V3>,
    faces: Vec<Face>,
    #[serde(default)]
    pub chart_density: Vec<(u32, Q)>,
    levels: u8,
    #[serde(default)]
    mirror_weld: bool,
    #[serde(default)]
    vertex_crease: Vec<(usize, Q)>,
    #[serde(default)]
    crease: Vec<(usize, usize, Q)>,
    #[serde(default)]
    bridges: Vec<(u32, Vec<usize>, Vec<usize>)>,
    #[serde(default)]
    fields: Vec<Field>,
    #[serde(default)]
    pub warps: Vec<crate::morph::Warp>,
    #[serde(default)]
    pub fairing: Vec<crate::morph::Brush>,
}
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Field {
    Sculpt {
        center: V3,
        radii: V3,
        delta: V3,
    },
    ClothFolds {
        center: V3,
        radii: V3,
        wave: V3,
        axis: Option<V3>,
        amplitude: Q,
    },
}
fn bad(msg: impl Into<String>) -> Error {
    Error::new("invalid_cage", msg)
}
impl Cage {
    pub fn generated(
        positions: Vec<V3>,
        faces: Vec<Face>,
        levels: u8,
        crease: Vec<(usize, usize, Q)>,
        chart_density: Vec<(u32, Q)>,
    ) -> Self {
        Self {
            positions,
            faces,
            levels,
            crease,
            vertex_crease: vec![],
            chart_density,
            fields: vec![],
            warps: vec![],
            fairing: vec![],
            mirror_weld: false,
            bridges: vec![],
        }
    }
    pub fn build(&self) -> Result<Mesh> {
        let _perf = crate::perf::span("subdivision_ns");
        self.evaluate(true)
    }
    pub fn evaluate(&self, uv: bool) -> Result<Mesh> {
        let mut points = self.positions.clone();
        let mut faces = self.faces.clone();
        if !(1..=4).contains(&self.levels)
            || points.len() < 3
            || faces.is_empty()
            || points
                .iter()
                .any(|v| !v.is_finite() || (self.mirror_weld && v.x < ZERO))
        {
            return Err(bad(
                "expected finite cage, levels 1..4, mirror_weld uses x >= 0",
            ));
        }
        for (key, a, b) in &self.bridges {
            if a.len() != b.len() || a.len() < 3 {
                return Err(bad("bridge needs equal rings of >=3 vertices"));
            }
            for i in 0..a.len() {
                let j = (i + 1) % a.len();
                faces.push((
                    key.checked_add(u32::from(i >= a.len() / 2))
                        .ok_or_else(|| bad("bridge chart overflow"))?,
                    vec![a[i], a[j], b[j], b[i]],
                ));
            }
        }
        for (i, (_, f)) in faces.iter().enumerate() {
            if f.len() < 3
                || f.iter().any(|&v| v >= points.len())
                || f.iter().collect::<BTreeSet<_>>().len() != f.len()
            {
                return Err(bad(format!("polygon {i}: invalid or repeated vertex")));
            }
        }
        let mut crease = BTreeMap::new();
        for &(a, b, w) in &self.crease {
            if a >= points.len()
                || b >= points.len()
                || !(ZERO..=ONE).contains(&w)
                || crease.insert(edge(a, b), w).is_some()
            {
                return Err(bad(format!("crease {a}-{b} weight {w}")));
            }
        }
        let mut corners = BTreeMap::new();
        for &(v, w) in &self.vertex_crease {
            if v >= points.len() || !(ZERO..=ONE).contains(&w) || corners.insert(v, w).is_some() {
                return Err(bad(format!("vertex crease {v} weight {w}")));
            }
        }
        if self.mirror_weld {
            let mut ids = vec![];
            for (i, &p) in self.positions.iter().enumerate() {
                ids.push(if p.x == ZERO {
                    i
                } else {
                    points.push(V3::new(-p.x, p.y, p.z));
                    points.len() - 1
                });
            }
            for &(v, w) in &self.vertex_crease {
                corners.insert(ids[v], w);
            }
            let n = faces.len();
            for i in 0..n {
                let (key, f) = &faces[i];
                faces.push((
                    key.checked_add(1 << 31)
                        .ok_or_else(|| bad("mirror chart overflow"))?,
                    f.iter().rev().map(|&v| ids[v]).collect(),
                ));
            }
            for &(a, b, w) in &self.crease {
                crease.insert(edge(ids[a], ids[b]), w);
            }
        }
        for level in 0..self.levels {
            let n = points.len();
            let mut next = vec![V3::ZERO; n];
            let mut around = vec![vec![]; n];
            let mut halves = BTreeMap::new();
            for (i, (_, f)) in faces.iter().enumerate() {
                let center = f.iter().map(|&v| points[v]).sum::<V3>() / q(f.len());
                next.push(center);
                for (k, &a) in f.iter().enumerate() {
                    let b = f[(k + 1) % f.len()];
                    if halves.insert((a, b), n + i).is_some() {
                        return Err(bad(format!("duplicate edge {a}->{b} polygon {i}")));
                    }
                    around[a].push((b, n + i));
                }
            }
            if level == 0
                && let Some(e) = crease.keys().find(|e| !halves.contains_key(e))
            {
                return Err(bad(format!("unknown crease {e:?}")));
            }
            let mut mid = BTreeMap::new();
            let mut sharp = BTreeMap::new();
            for (&(a, b), &f) in &halves {
                let &g = halves
                    .get(&(b, a))
                    .ok_or_else(|| bad(format!("open edge {a}->{b}")))?;
                if a > b {
                    continue;
                }
                let v = next.len();
                mid.insert((a, b), v);
                let sum = points[a] + points[b];
                let mut p = (sum + next[f] + next[g]) * (q(25) / q(100));
                if let Some(&w) = crease.get(&(a, b)) {
                    p = p.lerp(sum * MID, w);
                    sharp.insert(edge(a, v), w);
                    sharp.insert(edge(v, b), w);
                }
                next.push(p);
            }
            for (a, list) in around.iter().enumerate() {
                if list.len() < 3 {
                    return Err(bad(format!("vertex {a} has valence {}", list.len())));
                }
                let d = q(list.len());
                let mut sum = V3::ZERO;
                let mut hard = vec![];
                for &(b, f) in list {
                    sum += next[f] + points[b];
                    if let Some(&w) = crease.get(&edge(a, b)) {
                        hard.push((w, points[b]));
                    }
                }
                let mut pos = points[a] * (ONE - TWO / d) + sum / (d * d);
                if hard.len() >= 2 {
                    hard.sort_by_key(|a| std::cmp::Reverse(a.0));
                    pos = pos.lerp((q(6) * points[a] + hard[0].1 + hard[1].1) / q(8), hard[1].0);
                    if hard.len() > 2 {
                        pos = pos.lerp(points[a], hard[2].0);
                    }
                }
                next[a] = corners.get(&a).map_or(pos, |&w| pos.lerp(points[a], w));
            }
            let mut quads = Vec::with_capacity(halves.len());
            for (i, (key, f)) in faces.iter().enumerate() {
                for (k, &a) in f.iter().enumerate() {
                    let m = |j| mid[&edge(a, f[j % f.len()])];
                    quads.push((*key, vec![a, m(k + 1), n + i, m(k + f.len() - 1)]));
                }
            }
            points = next;
            faces = quads;
            crease = sharp;
        }
        let mut mesh = Mesh::default();
        let mut groups = vec![];
        for (key, f) in faces {
            for k in 1..3 {
                mesh.triangles.push(Triangle {
                    indices: [f[0] as u32, f[k] as u32, f[k + 1] as u32],
                    normals: [V3::ZERO; 3],
                    machined: false,
                    feature: 0,
                    panel: 0,
                });
                groups.push(key);
            }
        }
        for warp in &self.warps {
            let f = warp.solve()?;
            for p in &mut points {
                *p += f.offset_q(*p * q(1000)) * (q(1) / q(1000))
            }
        }
        if !self.fairing.is_empty() {
            crate::morph::fair(&mesh.triangles, &mut points, &self.fairing)?;
        }
        if !self.fields.is_empty() {
            let ns = smooth(&mesh, &points)?;
            for field in &self.fields {
                let (center, radii) = match *field {
                    Field::Sculpt { center, radii, .. }
                    | Field::ClothFolds { center, radii, .. } => (center, radii),
                };
                if !center.is_finite() || !radii.is_finite() || radii.min_element() <= ZERO {
                    return Err(bad("invalid field center or radii"));
                }
                if let Field::ClothFolds {
                    axis,
                    wave,
                    amplitude,
                    ..
                } = field
                    && (!amplitude.is_finite()
                        || !wave.is_finite()
                        || axis.is_some_and(|v| v.try_normalize().is_none()))
                {
                    return Err(bad("invalid fold direction or amplitude"));
                }
                for (p, &normal) in points.iter_mut().zip(&ns) {
                    let d = *p - center;
                    let u = d / radii;
                    *p += (-u.length_squared()).exp()
                        * match *field {
                            Field::Sculpt { delta, .. } => delta,
                            Field::ClothFolds {
                                wave,
                                amplitude,
                                axis,
                                ..
                            } => {
                                // Both faces of a shell must travel together.
                                let dir = if let Some(axis) = axis {
                                    let radial = d - d.project_onto(axis);
                                    radial / (radial.length_squared() + (q(1) / q(1000000))).sqrt()
                                } else {
                                    normal
                                };
                                dir * amplitude * (wave.dot(d) + TWO * u.x * u.x + u.z).sin()
                            }
                        };
                }
            }
        }
        let ns = smooth(&mesh, &points)?;
        mesh.positions = points;
        for t in &mut mesh.triangles {
            t.normals = t.indices.map(|i| ns[i as usize]);
        }
        let mut labels = BTreeSet::new();
        for &(key, scale) in &self.chart_density {
            if !((q(25) / q(100))..=q(8)).contains(&scale)
                || !groups.contains(&key)
                || !labels.insert(key)
            {
                return Err(bad(format!(
                    "invalid chart_density {key}: {scale}, expected an existing chart and scale in 0.25..8"
                )));
            }
        }
        if uv {
            crate::lscm::unwrap(&mut mesh, groups)?;
        }
        Ok(mesh)
    }
}
fn smooth(mesh: &Mesh, points: &[V3]) -> Result<Vec<V3>> {
    let mut ns = vec![V3::ZERO; points.len()];
    for (i, t) in mesh.triangles.iter().enumerate() {
        let [a, b, c] = t.indices.map(|v| points[v as usize]);
        let normal = (b - a)
            .cross(c - a)
            .try_normalize()
            .ok_or_else(|| bad(format!("degenerate face {i}")))?;
        for v in t.indices {
            ns[v as usize] += normal;
        }
    }
    Ok(ns.into_iter().map(V3::normalize).collect())
}

pub(crate) fn normals(mesh: &Mesh) -> Result<Vec<V3>> {
    smooth(mesh, &mesh.positions)
}
#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn welded_mirror_bridge_and_weighted_edges() {
        let mut spec = json!({
            "levels":2,"mirror_weld":true,
            "positions":[[0,-1,1],[1,-1,1],[1,1,1],[0,1,1],
                         [0,-1,-1],[1,-1,-1],[1,1,-1],[0,1,-1]],
            "faces":[[0,[0,1,2,3]],[1,[7,6,5,4]],[2,[1,5,6,2]],[3,[4,5,1,0]],[4,[3,2,6,7]]],
            "crease":[[1,2,crate::exact::decimal(72,2)],[2,6,crate::exact::decimal(72,2)]]
        });
        let build = |v: serde_json::Value| serde_json::from_value::<Cage>(v).unwrap().build();
        let mesh = build(spec.clone()).unwrap();
        assert_eq!(mesh.positions.len(), 162);
        mesh.inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )
        .unwrap();
        spec["crease"] = json!([]);
        assert_ne!(build(spec.clone()).unwrap().positions[2], mesh.positions[2]);
        spec["faces"][0][1][1] = json!(42);
        assert_eq!(build(spec).unwrap_err().code, "invalid_cage");
        let joined = build(json!({"levels":2,
            "positions":[[-1,-1,1],[1,-1,1],[1,1,1],[-1,1,1],
                         [-1,-1,-1],[1,-1,-1],[1,1,-1],[-1,1,-1]],
            "faces":[[0,[0,1,2,3]],[1,[7,6,5,4]]],
            "bridges":[[2,[4,5,6,7],[0,1,2,3]]]
        }))
        .unwrap();
        joined
            .inspect(
                crate::fixed::Affine::IDENTITY,
                crate::fixed::Matrix3::IDENTITY,
            )
            .unwrap();
        assert_eq!(joined.charts.len(), joined.triangles.len());
    }
}
