//! Bind-space evidence. Vertex samples and support lines are not a silhouette
//! certificate; keep the conservative triangle covering bound separate.
use super::*;
use serde_json::{Value, json};

pub(super) struct Baseline {
    pub tree: Solid,
    world: Vec<V3>,
    summary: Summary,
}

struct Summary {
    triangles: usize,
    volume: Q,
    sharp_length: Q,
    seam_length: Q,
    max_edge: Q,
    low: V3,
    high: V3,
}

pub(super) fn seam(m: &Mesh, i: usize, j: usize, e: Edge) -> bool {
    let at = |face: usize, v| {
        let (key, uv) = m.charts[face];
        (
            key,
            uv[m.triangles[face]
                .indices
                .iter()
                .position(|&x| x == v)
                .unwrap()],
        )
    };
    e.iter().any(|&v| at(i, v) != at(j, v))
}

fn summary(m: &Mesh, points: &[V3], parity: Q, volume: Option<Q>) -> Result<Summary> {
    let origin = points[0];
    let mut volume6 = ZERO;
    let ns: Vec<_> = m
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.indices.map(|v| points[v as usize] - origin);
            let cross = (b - a).cross(c - a);
            if volume.is_none() {
                volume6 += a.dot(cross);
            }
            cross.normalize()
        })
        .collect();
    let mut sharp_length = ZERO;
    let mut seam_length = ZERO;
    let mut longest = ZERO;
    let h = halves(m);
    let threshold = MID.sqrt();
    for (&[a, b], &(i, _)) in &h {
        if a >= b {
            continue;
        }
        let &(j, _) = h
            .get(&[b, a])
            .ok_or_else(|| bad("open edge in edit source"))?;
        let d = points[a as usize].distance_squared(points[b as usize]);
        if !d.is_finite() {
            return Err(bad("edge length overflow"));
        }
        longest = longest.max(d);
        if ns[i].dot(ns[j]) < threshold {
            sharp_length += d.sqrt();
        }
        if seam(m, i, j, [a, b]) {
            seam_length += d.sqrt();
        }
    }
    let volume = volume.unwrap_or_else(|| parity * volume6 / num(6));
    if !volume.is_finite() || !sharp_length.is_finite() || !seam_length.is_finite() {
        return Err(bad("edit metric overflow"));
    }
    Ok(Summary {
        triangles: m.triangles.len(),
        volume,
        sharp_length,
        seam_length,
        max_edge: longest.sqrt(),
        low: points.iter().copied().fold(origin, V3::min),
        high: points.iter().copied().fold(origin, V3::max),
    })
}

impl Baseline {
    pub fn capture(m: &Mesh, w: Affine) -> Result<Self> {
        let world: Vec<_> = m.positions.iter().map(|&v| w.transform_point3(v)).collect();
        let parity = w.basis.determinant().signum();
        Ok(Self {
            summary: summary(m, &world, parity, None)?,
            tree: Solid::surface(&world, m.triangles.iter().enumerate(), parity),
            world,
        })
    }
    pub fn finish(
        self,
        m: &Mesh,
        w: Affine,
        volume: Q,
        unwrapped: bool,
        mut out: Value,
    ) -> Result<Value> {
        let now: Vec<_> = m.positions.iter().map(|&v| w.transform_point3(v)).collect();
        let parity = w.basis.determinant().signum();
        let after = summary(m, &now, parity, Some(volume))?;
        let before = self.summary;
        // All current connectivity-changing local edits change the counts.
        let topology = self.world.len() != now.len() || before.triangles != after.triangles;
        let mut sample = ZERO;
        let mut displacement = ZERO;
        let mut changed = 0;
        let mut reverse = None;
        for (i, &v) in now.iter().enumerate() {
            let old = self.world.get(i).copied();
            if old == Some(v) {
                continue;
            }
            changed += 1;
            if !topology {
                displacement = displacement.max(v.distance(old.unwrap()));
            }
            let d = self.tree.closest_surface(v).distance(v);
            if !d.is_finite() {
                return Err(bad("forward surface sample overflow"));
            }
            sample = sample.max(d);
        }
        for (i, &v) in self.world.iter().enumerate() {
            if now.get(i) == Some(&v) {
                continue;
            }
            let tree = reverse.get_or_insert_with(|| {
                Solid::surface(&now, m.triangles.iter().enumerate(), parity)
            });
            let d = tree.closest_surface(v).distance(v);
            if !d.is_finite() {
                return Err(bad("reverse surface sample overflow"));
            }
            sample = sample.max(d);
        }
        // Matching connectivity gives a pointwise affine correspondence. For
        // general edits the nearest-point distance is 1-Lipschitz on a face.
        let bound = if topology {
            sample + before.max_edge.max(after.max_edge)
        } else {
            displacement
        };
        let outline = (before.low - after.low)
            .abs()
            .max((before.high - after.high).abs())
            .max_element();
        if !bound.is_finite() || !outline.is_finite() {
            return Err(bad("surface bound overflow"));
        }
        out["vertices"] = json!([self.world.len(), now.len()]);
        out["triangles"] = json!([before.triangles, after.triangles]);
        out["topology_changed"] = json!(topology);
        if !topology {
            out["moved_vertices"] = json!(changed);
        }
        out["surface_vertex_sample_max_m"] = json!(sample);
        out["surface_cover_bound_m"] = json!(bound);
        out["axis_support_error_m"] = json!(outline);
        out["volume_delta_m3"] = json!(after.volume - before.volume);
        out["sharp_length_45deg_m"] = json!([before.sharp_length, after.sharp_length]);
        out["seam_length_m"] = json!([before.seam_length, after.seam_length]);
        out["uv"] = json!(if unwrapped {
            "reconstructed"
        } else if topology {
            "interpolated"
        } else {
            "preserved"
        });
        out["material"] = json!("preserved");
        out["skin"] = json!("not_evaluated_before_binding");
        out["morph"] = json!("not_evaluated_before_binding");
        Ok(out)
    }
}
