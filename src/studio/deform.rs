//! Geometry in the selected frame; surface queries in physical world space.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    pub(super) space: Option<String>,
    center_mm: V3,
    axis: V3,
    falloff: Option<Vec<[Q; 2]>>,
    action: Action,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Bend { radius_mm: Q, toward: V3 },
    Twist { degrees_per_mm: Q },
    Taper { slope: Q },
    Stretch { factor: Q },
    Shear { direction: V3, slope: Q },
    ProportionalEdit { delta_mm: V3 },
    Shrinkwrap { target: Key },
    SurfaceProject { target: Key },
    CurveDeform { path_mm: Vec<V3>, up: V3 },
}

impl Spec {
    pub(super) fn apply(
        &self,
        points: &mut [V3],
        free: &BTreeSet<usize>,
        weights: &BTreeMap<usize, Q>,
        frame: Affine,
        rev: &Revision,
    ) -> Result<()> {
        let axis = self
            .axis
            .try_normalize()
            .ok_or_else(|| bad("nonzero deformation axis required"))?;
        let inverse = frame.inverse();
        if let Some(f) = &self.falloff
            && (f.len() < 2
                || f[0][0] != ZERO
                || f.windows(2).any(|p| p[0][0] >= p[1][0])
                || f.iter().any(|p| !(ZERO..=ONE).contains(&p[1])))
        {
            return Err(bad(
                "falloff requires ascending [radius_mm,weight] pairs from radius 0 with weights in [0,1]",
            ));
        }
        let weight = |p: V3| {
            let Some(f) = &self.falloff else { return ONE };
            let r = p.length();
            let i = f.partition_point(|x| x[0] <= r);
            let [a, x] = f[i - 1];
            if i == f.len() {
                return x;
            }
            let [b, y] = f[i];
            x + (y - x) * ((r - a) / (b - a))
        };
        let perpendicular = |v: V3, axis: V3| {
            (v - axis * v.dot(axis))
                .try_normalize()
                .ok_or_else(|| bad("parallel or zero reference vector"))
        };
        let mut path = vec![];
        let mut surface = None;
        let mut side = V3::ZERO;
        match &self.action {
            Action::Stretch { factor } if *factor <= ZERO => {
                return Err(bad("stretch factor must be positive"));
            }
            Action::Bend { radius_mm, toward } => {
                if *radius_mm <= ZERO {
                    return Err(bad("bend radius must be positive"));
                }
                side = perpendicular(*toward, axis)?;
            }
            Action::Shear { direction, .. } => side = perpendicular(*direction, axis)?,
            Action::Shrinkwrap { target } | Action::SurfaceProject { target } => {
                let g = overview::world_geometry(rev, *target)?;
                surface = Some((overview::tree(&g)?, g));
            }
            Action::CurveDeform { path_mm, up } => {
                if path_mm.len() < 2 {
                    return Err(bad("curve requires two or more stations"));
                }
                side = perpendicular(*up, axis)?;
                let mut n = side;
                let mut start = ZERO;
                for pair in path_mm.windows(2) {
                    let d = pair[1] - pair[0];
                    let t = d
                        .try_normalize()
                        .ok_or_else(|| bad("repeated curve station"))?;
                    n = perpendicular(n, t)?;
                    let end = start + d.length();
                    path.push((start, end, pair[0], t, n));
                    start = end;
                }
            }
            _ => (),
        }
        let ray = frame.transform_vector3(axis);
        for &i in free {
            let source = points[i];
            let p = inverse.transform_point3(source) - self.center_mm;
            if !p.length_squared().is_finite() {
                return Err(bad("deformation radius overflow"));
            }
            let w = weights.get(&i).copied().unwrap_or(ONE) * weight(p);
            if w == ZERO {
                continue;
            }
            let h = axis.dot(p);
            let radial = p - axis * h;
            let result = match &self.action {
                Action::Twist { degrees_per_mm } => {
                    Affine::from_axis_angle(axis, (h * *degrees_per_mm).to_radians())
                        .transform_vector3(p)
                }
                Action::Taper { slope } => {
                    let factor = ONE + h * *slope;
                    if factor <= ZERO {
                        return Err(bad(format!("taper crosses axis at vertex {i}")));
                    }
                    axis * h + radial * factor
                }
                Action::Stretch { factor } => radial + axis * (h * *factor),
                Action::Shear { slope, .. } => p + side * (h * *slope),
                Action::Bend { radius_mm, .. } => {
                    let r = *radius_mm - radial.dot(side);
                    if r <= ZERO {
                        return Err(bad(format!("vertex {i} crosses bend center")));
                    }
                    let (sin, cos) = (h / *radius_mm).sin_cos();
                    radial + axis * (r * sin) + side * (r * (ONE - cos))
                }
                Action::ProportionalEdit { delta_mm } => p + *delta_mm,
                Action::CurveDeform { .. } => {
                    let &(start, _, base, t, n) = path
                        .get(path.partition_point(|x| x.1 < h))
                        .filter(|_| h >= ZERO)
                        .ok_or_else(|| bad(format!("vertex {i} is outside the curve span")))?;
                    base + t * (h - start)
                        + n * radial.dot(side)
                        + t.cross(n) * radial.dot(axis.cross(side))
                        - self.center_mm
                }
                Action::Shrinkwrap { .. } | Action::SurfaceProject { .. } => {
                    let (tree, g) = surface.as_ref().unwrap();
                    let hit = if matches!(&self.action, Action::Shrinkwrap { .. }) {
                        tree.closest_surface(source)
                    } else {
                        let mut nearest = None;
                        tree.layers(source, ray, |id, b| {
                            let [a, c, d] = g.faces[id].map(|k| g.points[k]);
                            let hit = a * b[0] + c * b[1] + d * b[2];
                            let dist = hit.distance_squared(source);
                            if nearest.is_none_or(|(best, _)| dist < best) {
                                nearest = Some((dist, hit));
                            }
                        });
                        nearest
                            .ok_or_else(|| bad(format!("projection missed at vertex {i}")))?
                            .1
                    };
                    points[i] = source.lerp(hit, w);
                    continue;
                }
            };
            points[i] = source + frame.transform_vector3(result - p) * w;
        }
        Ok(())
    }
}
