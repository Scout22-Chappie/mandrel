use super::*;
use crate::fixed::{q as num, *};

// Preview lens resampling is deliberately separate from the frozen camera.
// Distortion is radial about the optical centre, in units of the image diagonal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mapping {
    crop_px: V2,
    scale: V2,
    dpi: Q,
    supersample: u32,
    center_px: V2,
    radial: Q,
}
impl Mapping {
    pub(super) fn map(&self, size: [usize; 2], points: Vec<V2>, inverse: bool) -> Result<Value> {
        let extent = V2::new(num(size[0]), num(size[1]));
        let c = self.center_px;
        let norm = extent.length();
        let scale = self.scale * (self.dpi * num(self.supersample) / num(96));
        if points.is_empty()
            || self.scale.min_element() <= ZERO
            || self.dpi <= ZERO
            || self.supersample == 0
            || !scale.is_finite()
            || scale.min_element() <= ZERO
            || c.min_element() < ZERO
            || (c - extent).max_element() > ZERO
            || self.radial <= -ONE / num(3)
        {
            return Err(Error::new(
                "invalid_reference",
                "preview mapping is not invertible on the image disk",
            ));
        }
        let warp = |r: Q| r * (ONE + self.radial * r * r);
        let mut original = vec![];
        let mut display = vec![];
        for p in points {
            let q = if inverse {
                let d = (p / scale + self.crop_px - c) / norm;
                let radius = d.length();
                if !radius.is_finite() || radius > warp(ONE) {
                    return Err(bad("outside radial domain"));
                }
                if radius == ZERO {
                    c
                } else {
                    let (mut a, mut b) = (ZERO, ONE);
                    for _ in 0..64 {
                        let m = (a + b) * MID;
                        if warp(m) < radius { a = m } else { b = m }
                    }
                    c + d * (norm * (a + b) * MID / radius)
                }
            } else {
                p
            };
            let d = (q - c) / norm;
            let screen =
                (c + d * norm * (ONE + self.radial * d.length_squared()) - self.crop_px) * scale;
            if !screen.is_finite()
                || d.length() > ONE
                || q.min_element() < -(num(1) / num(1000000000u128))
                || (q - extent).max_element() > (num(1) / num(1000000000u128))
            {
                return Err(bad("outside original image"));
            }
            original.push(q);
            display.push(screen);
        }
        Ok(json!({"original_px":original,"display_px":display,"metric":"original_px"}))
    }
}

pub(super) fn pick(
    rev: &Revision,
    pixel: V2,
    through: bool,
    pose: Option<glb::Pose>,
) -> Result<Value> {
    let src = rev.src()?;
    let c = rev.view.camera()?.projection()?;
    let [w, h] = rev.view.reference()?.size;
    if pixel.min_element() < ZERO || pixel.x >= num(w) || pixel.y >= num(h) {
        return Err(bad("pick outside reference"));
    }
    let mut hits = vec![];
    for key in blockout::keys(src)? {
        let g = if let Some(pose) = &pose {
            pose.evaluate(src, &rev.changes, key)?
        } else {
            let mut g = src.geometry(key, &rev.changes)?;
            let world = src.world(key.node)?;
            for p in &mut g.points {
                *p = world.transform_point3(*p)
            }
            g
        };
        for (id, &f) in g.faces.iter().enumerate() {
            let [a, b, d] = f.map(|i| g.points[i]);
            let u = c.project(a)?.0;
            let v = c.project(b)?.0 - u;
            let w = c.project(d)?.0 - u;
            let depth = |p| c.back.dot(c.origin - p);
            let det = v.perp_dot(w);
            if det == ZERO {
                continue;
            }
            let x = (pixel - u).perp_dot(w) / det;
            let y = v.perp_dot(pixel - u) / det;
            let mut weights = V3::new(ONE - x - y, x, y);
            if weights.min_element() < -(num(1) / num(1000000000000u128)) {
                continue;
            }
            if c.perspective {
                weights = weights / V3::from_array([a, b, d].map(depth));
                weights /= weights.element_sum();
            }
            let p = a * weights.x + b * weights.y + d * weights.z;
            let z = depth(p);
            let closest = f
                .into_iter()
                .min_by(|&i, &j| {
                    g.points[i]
                        .distance_squared(p)
                        .cmp(&g.points[j].distance_squared(p))
                })
                .unwrap();
            hits.push((z,json!({"key":key,"face":id,"vertices":f,"nearest_vertex":closest,"world_mm":p,"depth_mm":z,"barycentric":weights})));
        }
    }
    hits.sort_by_key(|a| a.0);
    if !through {
        hits.truncate(1)
    }
    Ok(json!({"pixel":pixel,"hits":hits.into_iter().map(|v|v.1).collect::<Vec<_>>()}))
}
