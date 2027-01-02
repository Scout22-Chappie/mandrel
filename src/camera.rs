use crate::fixed::*;
use crate::{
    cli::{Options, View},
    error::{Error, Result},
    scene::Scene,
};
use serde::Serialize;

#[derive(Serialize)]
pub struct Camera {
    pub name: &'static str,
    pub tile: [u32; 4],
    pub eye: V3,
    pub target: V3,
    pub up: V3,
    pub near: Q,
    pub far: Q,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ortho_span: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fov_y_deg: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lens_mm: Option<Q>,
    pub view_projection: Matrix4,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
}

pub fn layout(scene: &Scene, opts: &Options) -> Result<(u32, u32, Vec<Camera>)> {
    let size = opts.size;
    let focus = &opts.focus;
    let selected = if let Some(id) = &focus.part {
        Some(
            scene
                .parts
                .iter()
                .find(|p| p.id == *id)
                .ok_or_else(|| Error::new("missing_part", "unknown macro target").part(id))?,
        )
    } else {
        None
    };
    if let Some(fov) = focus.fov {
        let height = focus.height.unwrap_or(size);
        let (origin, back, right) = if let Some([x, y, z, yaw, pitch]) = focus.camera {
            let (s, c) = yaw.to_radians().sin_cos();
            let (a, b) = pitch.to_radians().sin_cos();
            (
                V3::new(x, y, z),
                V3::new(s * b, a, c * b),
                V3::new(c, ZERO, -s),
            )
        } else {
            let part = selected.unwrap();
            let name = focus.anchor.as_ref().unwrap();
            let frame = part
                .anchors
                .get(name)
                .ok_or_else(|| {
                    Error::new("missing_anchor", format!("unknown camera anchor '{name}'"))
                        .part(&part.id)
                })?
                .world(part.world, part.normal_matrix);
            (frame.origin, frame.normal, frame.tangent)
        };
        let eye = origin + focus.eye_offset.unwrap_or(V3::ZERO);
        let target = eye - back;
        let up = back.cross(right);
        let near = ONE / q(40);
        let far = (eye - scene.bounds.min).length()
            + (scene.bounds.max - scene.bounds.min).length()
            + near;
        let scale = ONE / (MID * fov.to_radians()).tan();
        let w = (-back).extend(back.dot(eye));
        let view_projection = Matrix4::from_rows(
            right.extend(-right.dot(eye)) * (scale * (q(height) / q(size))),
            up.extend(-up.dot(eye)) * scale,
            (w - V3::ZERO.extend(ONE) * near) * (far / (far - near)),
            w,
        );
        return Ok((
            size,
            height,
            vec![Camera {
                name: "perspective",
                tile: [0, 0, size, height],
                eye,
                target,
                up,
                near,
                far,
                ortho_span: None,
                fov_y_deg: Some(fov),
                lens_mm: None,
                view_projection,
                part_id: focus.part.clone(),
                anchor: focus.anchor.clone(),
                face: None,
            }],
        ));
    }
    let view = if opts.view == View::Macro {
        focus.from.unwrap_or(View::Iso)
    } else {
        opts.view
    };
    let front = ("front", V3::Z, V3::Y);
    let right = ("right", V3::X, V3::Y);
    let top = ("top", V3::Y, -V3::Z);
    let iso = ("iso", V3::splat(ONE), V3::Y);
    let mut presets = match view {
        View::Macro => unreachable!(),
        View::Front => vec![front],
        View::Right => vec![right],
        View::Top => vec![top],
        View::Back => vec![("back", -V3::Z, V3::Y)],
        View::Left => vec![("left", -V3::X, V3::Y)],
        View::Bottom => vec![("bottom", -V3::Y, V3::Z)],
        View::Iso => vec![iso],
        View::Multiview => vec![front, right, top, iso],
        View::Orbit => vec![
            ("orbit_045", V3::new(ONE, q(6) / q(10), ONE), V3::Y),
            ("orbit_135", V3::new(ONE, q(6) / q(10), -ONE), V3::Y),
            ("orbit_225", V3::new(-ONE, q(6) / q(10), -ONE), V3::Y),
            ("orbit_315", V3::new(-ONE, q(6) / q(10), ONE), V3::Y),
        ],
    };
    let mut anchor = None;
    if let Some([x, y, z, yaw, pitch]) = focus.camera {
        let (s, c) = yaw.to_radians().sin_cos();
        let (a, b) = pitch.to_radians().sin_cos();
        anchor = Some(V3::new(x, y, z));
        presets = vec![("world", V3::new(b * s, a, b * c), V3::Y)];
    }
    if let (Some(part), Some(name)) = (selected, &focus.anchor) {
        let a = part
            .anchors
            .get(name)
            .ok_or_else(|| {
                Error::new("missing_anchor", format!("unknown camera anchor '{name}'"))
                    .part(&part.id)
            })?
            .world(part.world, part.normal_matrix);
        anchor = Some(a.origin);
        if focus.from.is_none() {
            presets = vec![("anchor", a.normal, a.normal.cross(a.tangent))];
        }
    }
    if let (Some(part), Some(f)) = (selected, focus.face) {
        let tri = part.mesh.triangles.get(f).ok_or_else(|| {
            Error::new(
                "invalid_face",
                format!("face {f} is outside 0..{}", part.mesh.triangles.len()),
            )
            .part(&part.id)
        })?;
        let [a, b, c] = tri
            .indices
            .map(|i| part.world.transform_point3(part.mesh.positions[i as usize]));
        let n = (b - a).cross(c - a).normalize() * part.parity;
        let up = if n.y.abs() > (q(99) / q(100)) {
            -V3::Z
        } else {
            V3::Y
        };
        anchor = Some((a + b + c) / q(3));
        presets = vec![("surface", n, up)];
    }
    let columns = if presets.len() == 1 { 1 } else { 2 };
    // Fit projected vertices, not corners of the world AABB. Keep one
    // world-units/pixel scale across the sheet for direct measurements.
    let mut span = ZERO;
    let mut fitted = Vec::new();
    for (name, direction, up) in presets {
        let back = direction.normalize();
        let right = up.cross(back).normalize();
        let up = back.cross(right);
        let project = |p| V3::new(right.dot(p), up.dot(p), back.dot(p));
        let bounds =
            Bounds::from_points(scene.parts.iter().flat_map(|p| p.positions()).map(project));
        let fit = match selected {
            Some(p) => Bounds::from_points(p.positions().map(project)),
            None => bounds,
        };
        let target =
            anchor.unwrap_or_else(|| Matrix3([right, up, back]) * ((fit.min + fit.max) * MID));
        let extent = fit.extent();
        span = span.max(extent.x).max(extent.y);
        fitted.push((
            name,
            back,
            up,
            target,
            bounds.extent().z,
            bounds.max.z - back.dot(target),
        ));
    }
    span = focus.span.unwrap_or(span * q(116) / q(100));
    let radius = MID * span;
    let cameras = fitted
        .into_iter()
        .enumerate()
        .map(|(i, (name, back, up, target, depth, front_offset))| {
            // Use the same eye and frustum for before/after measurements.
            let (front_offset, depth) = if focus.camera.is_some() {
                (q(4), q(8))
            } else {
                (front_offset, depth)
            };
            let eye = target
                + back
                    * focus
                        .lens_mm
                        .map_or(front_offset + span * q(1) / q(10), |mm| mm * span / q(36));
            let near = span * (q(5) / q(100));
            let far = depth + span * (q(15) / q(100));
            // Right-handed world, D3D clip depth in [0,1]. Rows act on column vectors.
            let right = up.cross(back);
            let view_projection = if let Some(mm) = focus.lens_mm {
                let f = mm / q(18);
                let w = (-back).extend(back.dot(eye));
                let zfar = far + (eye - target).length();
                Matrix4::from_rows(
                    right.extend(-right.dot(eye)) * f,
                    up.extend(-up.dot(eye)) * f,
                    (w - V3::ZERO.extend(ONE) * near) * (zfar / (zfar - near)),
                    w,
                )
            } else {
                Matrix4::from_rows(
                    right.extend(-right.dot(eye)) / radius,
                    up.extend(-up.dot(eye)) / radius,
                    (-back).extend(back.dot(eye) - near) / (far - near),
                    V3::ZERO.extend(ONE),
                )
            };
            Camera {
                name,
                part_id: focus.part.clone(),
                face: focus.face,
                anchor: focus.anchor.clone(),
                tile: [
                    (i as u32 % columns) * size,
                    (i as u32 / columns) * size,
                    size,
                    size,
                ],
                eye,
                target,
                up,
                near,
                far,
                ortho_span: Some(span),
                fov_y_deg: None,
                lens_mm: focus.lens_mm,
                view_projection,
            }
        })
        .collect();
    Ok((columns * size, columns * size, cameras))
}

use crate::scene::Bounds;
#[derive(Clone, Copy)]
pub struct Matrix4([V4; 4]);
impl Matrix4 {
    pub(crate) fn from_rows(a: V4, b: V4, c: V4, d: V4) -> Self {
        Self([a, b, c, d])
    }
    pub fn to_cols_array(self) -> [Q; 16] {
        std::array::from_fn(|k| self.0[k % 4].to_array()[k / 4])
    }
    pub fn unproject(self, p: V3) -> Result<V3> {
        let [x, y, z, w] = self.0;
        let [a, b, c] = [x - w * p.x, y - w * p.y, z - w * p.z];
        let m = Matrix3([
            V3::new(a.x, b.x, c.x),
            V3::new(a.y, b.y, c.y),
            V3::new(a.z, b.z, c.z),
        ]);
        let v = m.solve(-V3::new(a.w, b.w, c.w));
        if !v.is_finite() {
            return Err(Error::new("invalid_camera", "singular view projection"));
        }
        Ok(v)
    }
}
impl Serialize for Matrix4 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.to_cols_array().serialize(s)
    }
}
