use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::{Mesh, Shape, Triangle},
    scene::Part,
};

use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone)]
pub struct Face {
    pub uv: [V2; 3],
    pub tangent: [V4; 3],
    pub island: u32,
}

#[derive(Clone)]
pub struct Set {
    pub id: String,
    pub size: u32,
    pub padding: u32,
}
impl Set {
    pub fn file(&self, name: &str) -> String {
        if self.id == "main" {
            format!("{name}.png")
        } else {
            format!("{}.{name}.png", self.id)
        }
    }
}

#[derive(Clone)]
pub struct Atlas {
    pub sets: Vec<Set>,
    pub parts: Vec<Vec<Face>>,
    pub metrics: Vec<Value>,
    pub total: Value,
}

#[derive(Serialize)]
struct Island {
    id: String,
    rect_px: [u32; 4],
    #[serde(skip)]
    part: usize,
    #[serde(skip)]
    key: u32,
    #[serde(skip)]
    min: V2,
    #[serde(skip)]
    extent: V2,
    #[serde(skip)]
    density_scale: Q,
    #[serde(skip)]
    min_scale: Q,
    #[serde(skip)]
    rotate: bool,
    #[serde(skip)]
    faces: Vec<usize>,
}

fn planar(p: V3, axis: usize) -> V2 {
    match axis {
        0 => V2::new(p.z, -p.y),
        1 => V2::new(p.x, p.z),
        2 => V2::new(p.x, -p.y),
        _ => unreachable!(),
    }
}

pub(crate) fn project(shape: &Shape, mesh: &Mesh, tri: &Triangle) -> (u32, [V2; 3]) {
    let p = tri.indices.map(|i| mesh.positions[i as usize]);
    let axis = tri.normals[0];
    let cap = axis.abs() == V3::Y;
    match *shape {
        Shape::Import { .. }
        | Shape::Heightfield { .. }
        | Shape::VoxelField { .. }
        | Shape::BmeshSkeleton { .. }
        | Shape::ControlCage { .. }
        | Shape::ParametricSurface { .. }
        | Shape::GeneralizedSweep { .. }
        | Shape::Helix { .. }
        | Shape::Ffd { .. }
        | Shape::Csg { .. }
        | Shape::PlasterCast { .. }
        | Shape::Membrane { .. }
        | Shape::Fitted { .. }
        | Shape::Panel { .. }
        | Shape::Sdf { .. }
        | Shape::Subdiv { .. }
        | Shape::Lathe { .. }
        | Shape::Sweep { .. }
        | Shape::Loft { .. } => {
            unreachable!("parametric charts")
        }
        Shape::Sphere { .. } => {
            // Six orthographic charts of the convex surface. No pole singularity.
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let a = n.abs().max_position();
            (
                a as u32 * 2 + u32::from(n[a] < ZERO),
                p.map(|v| planar(v, a)),
            )
        }
        Shape::Box { .. } | Shape::Extrude { .. } => {
            if cap {
                (u32::from(axis.y > ZERO), p.map(|v| planar(v, 1)))
            } else {
                let u = V3::Y.cross(-axis);
                (2 + tri.indices[0], p.map(|v| V2::new(v.dot(u), -v.y)))
            }
        }
        Shape::Cylinder {
            radius,
            height,
            segments,
            wall,
            ..
        }
        | Shape::Cone {
            radius,
            height,
            segments,
            wall,
            ..
        } => {
            if cap && wall.is_none() {
                return (u32::from(axis.y > ZERO), p.map(|v| planar(v, 1)));
            }
            let top = match *shape {
                Shape::Cone { top_radius, .. } => top_radius,
                _ => radius,
            };
            let n = segments;
            let i = tri.indices[0] % n;
            let cuts = if n >= 12 { 4 } else { 1 };
            let sector = i * cuts / n;
            let first = (sector * n).div_ceil(cuts);
            let last = ((sector + 1) * n).div_ceil(cuts);
            let kind = if cap {
                u32::from(axis.y > ZERO)
            } else {
                2 + u32::from(tri.indices[0] >= 2 * n)
            };
            let key = kind * 4 + sector;
            let half_angle = PI / q(n);
            let delta = radius - top;
            let uv = tri.indices.map(|index| {
                let point = mesh.positions[index as usize];
                let column = if index % n == i { i } else { i + 1 };
                let u = q(column) - MID * q(first + last);
                let outer = if point.y > ZERO { top } else { radius };
                let r = if top == ZERO && index == n {
                    ZERO
                } else if index >= 2 * n {
                    outer - wall.expect("inner wall")
                } else {
                    outer
                };
                if cap {
                    // Lay narrow annuli flat as four strips rather than wasting their holes.
                    let middle = outer - wall.expect("annulus") * MID;
                    return V2::new(TWO * middle * half_angle.sin() * u, r);
                }
                if delta == ZERO {
                    return V2::new(TWO * r * half_angle.sin() * u, -point.y);
                }
                // A regular conical mesh unrolls to an annular sector. Use the
                // chord of each actual facet, not a continuous circle's arc.
                let k = height.hypot(delta) / delta.abs();
                let angle = TWO * (half_angle.sin() / k).asin() * u;

                V2::new(
                    r * k * angle.sin(),
                    (r * angle.cos() - top) * k * delta.signum(),
                )
            });
            (key, uv)
        }
    }
}

// Parting a drilled annular land into arc-length strips saves the unused
// centre. Every triangle crossing the atan2 cut belongs to one continuous
// branch, including the Steiner vertices of the constrained triangulation.
pub fn annular_land(mesh: &mut Mesh, start: usize, key: u32) -> u32 {
    let point = |i: u32| {
        let v = mesh.positions[i as usize];
        V2::new(v.x, v.z)
    };
    let (min, max) = mesh.triangles[start..]
        .iter()
        .flat_map(|f| f.indices)
        .map(|i| point(i).length())
        .fold((Q::MAX, ZERO), |(a, b), r| (a.min(r), b.max(r)));
    if min < (q(50) / q(100)) * max {
        return 1;
    }
    let middle = MID * (min + max);
    for (face, chart) in mesh.triangles[start..]
        .iter()
        .zip(&mut mesh.charts[start..])
    {
        let [a, b, c] = face.indices.map(point);
        let centre = a + b + c;
        let k = (centre.y.atan2(centre.x) / (PI * MID)).round().int() as i32;
        let axis = V2::from_angle(q(k) * PI * MID);
        chart.0 = key + k.rem_euclid(4) as u32;
        chart.1 =
            [a, b, c].map(|p| V2::new(middle * axis.perp_dot(p).atan2(axis.dot(p)), p.length()));
    }
    4
}

fn pack(charts: &mut [Island], size: u32, pad: u32, scale: Q) -> bool {
    let mut shelves: Vec<(u32, u32, u32)> = Vec::new(); // top, height, next x
    let mut bottom = 0;
    for chart in charts {
        let dims = chart.extent * (chart.density_scale * scale).max(chart.min_scale);
        let dims = V2::from_array(dims.to_array().map(Q::ceil));
        if !dims.is_finite() || dims.min_element() <= ZERO || dims.max_element() > q(size - 2 * pad)
        {
            return false;
        }
        let [w, h] = dims.to_array().map(|x| x.int() as u32 + 2 * pad);
        if let Some(s) = shelves.iter_mut().find(|s| h <= s.1 && s.2 + w <= size) {
            chart.rect_px = [s.2, s.0, w, h];
            s.2 += w;
        } else {
            if bottom + h > size {
                return false;
            }
            chart.rect_px = [0, bottom, w, h];
            shelves.push((bottom, h, w));
            bottom += h;
        }
    }
    true
}

fn det(p: [V2; 3]) -> Q {
    let [a, b, c] = p;
    (b - a).perp_dot(c - a)
}

fn world_area(part: &Part, tri: &Triangle) -> Q {
    let [a, b, c] = tri
        .indices
        .map(|i| part.world.transform_point3(part.mesh.positions[i as usize]));
    (b - a).cross(c - a).length() * MID
}

fn islands(parts: &[Part], projected: &[Vec<(u32, [V2; 3])>], local: bool) -> Result<Vec<Island>> {
    let mut charts = Vec::new();
    for (part, (p, uv)) in parts.iter().zip(projected).enumerate() {
        if p.owner != part {
            continue;
        }
        let mut groups = BTreeMap::<u32, Vec<usize>>::new();
        for (f, (key, _)) in uv.iter().enumerate() {
            groups.entry(*key).or_default().push(f);
        }
        for (key, faces) in groups {
            let mut min = V2::splat(Q::MAX);
            let mut max = V2::splat(-Q::MAX);
            let (mut area, mut projected_area) = (ZERO, ZERO);
            for &f in &faces {
                let points = uv[f].1;
                for point in points {
                    min = min.min(point);
                    max = max.max(point);
                }
                let twice = det(points).abs();
                if !twice.is_finite() || twice == ZERO {
                    return Err(Error::new(
                        "degenerate_uv",
                        format!("projection of face {f} has zero or invalid area"),
                    )
                    .part(&p.id));
                }
                projected_area += twice * MID;
                area += if local {
                    let [a, b, c] = p.mesh.triangles[f]
                        .indices
                        .map(|i| p.world.transform_vector3(p.mesh.positions[i as usize]));
                    (b - a).cross(c - a).length() * MID
                } else {
                    world_area(p, &p.mesh.triangles[f])
                };
            }
            let ext = max - min;
            let rotate = ext.y > ext.x;
            let extent = if rotate { V2::new(ext.y, ext.x) } else { ext };
            charts.push(Island {
                id: format!("{}/uv0/{key}", p.id),
                part,
                key,
                min,
                extent,
                rotate,
                rect_px: [0; 4],
                min_scale: ZERO,
                density_scale: if p.cloth.is_some() || p.mesh.hair.is_some() {
                    ONE
                } else {
                    (area / projected_area).sqrt()
                },
                faces,
            });
        }
    }
    charts.sort_by(|a, b| {
        (b.extent.y * b.density_scale)
            .cmp(&(a.extent.y * a.density_scale))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(charts)
}

impl Atlas {
    pub fn build(
        parts: &mut [Part],
        shapes: &[Shape],
        domains: Vec<String>,
        config: Option<&crate::material::Bake>,
        local: bool,
    ) -> Result<Self> {
        let _perf = crate::perf::span("uv_ns");
        let mut projected: Vec<Vec<_>> = parts
            .iter_mut()
            .enumerate()
            .map(|(index, p)| {
                if !p.mesh.charts.is_empty() {
                    debug_assert_eq!(p.mesh.charts.len(), p.mesh.triangles.len());
                    return std::mem::take(&mut p.mesh.charts);
                }
                p.mesh
                    .triangles
                    .iter()
                    .map(|tri| project(&shapes[index], &p.mesh, tri))
                    .collect()
            })
            .collect();
        if let Some(b) = config {
            for (id, splits) in &b.split_uv {
                let i = parts
                    .iter()
                    .position(|p| p.id == *id)
                    .ok_or_else(|| Error::new("invalid_uv", format!("unknown part {id}")))?;
                if parts[i].owner != i {
                    return Err(Error::new("invalid_uv", "split UVs on mesh owner").part(id));
                }
                let chart = &mut projected[i];
                let mut seen = std::collections::BTreeSet::new();
                for group in splits {
                    let next = chart
                        .iter()
                        .map(|p| p.0)
                        .max()
                        .unwrap()
                        .checked_add(1)
                        .ok_or_else(|| Error::new("invalid_uv", "chart key overflow"))?;
                    let mut original = None;
                    if group.faces.is_empty() {
                        return Err(Error::new("invalid_uv", "empty split").part(id));
                    }
                    for &face in &group.faces {
                        let (k, uv) = chart.get_mut(face).ok_or_else(|| {
                            Error::new("invalid_uv", format!("unknown face {face}")).part(id)
                        })?;
                        if !seen.insert(face) || original.replace(*k).is_some_and(|v| v != *k) {
                            return Err(Error::new(
                                "invalid_uv",
                                "split expects distinct faces from one chart",
                            )
                            .part(id));
                        }
                        *k = next;
                        if group.mirror_u {
                            for p in uv {
                                p.x = -p.x
                            }
                        }
                    }
                }
            }
            for id in b.atlas_resolutions.keys().chain(b.atlas_ao_radius.keys()) {
                if !domains.contains(id) {
                    return Err(Error::new(
                        "missing_atlas",
                        format!("no parts reference atlas '{id}'"),
                    ));
                }
            }
        }
        let mut sets = Vec::new();
        for id in domains {
            if sets.iter().any(|s: &Set| s.id.eq_ignore_ascii_case(&id)) {
                return Err(Error::new(
                    "duplicate_atlas",
                    format!("atlas '{id}' clashes with a Windows filename"),
                ));
            }
            let size = if let Some(b) = config {
                match b.atlas_resolutions.get(&id).copied().or(b.resolution) {
                    Some(size) => size,
                    None if b.target_px_per_mm.is_some() => 4096,
                    None => {
                        return Err(Error::new(
                            "missing_resolution",
                            format!(
                                "no atlas_resolutions entry for '{id}' and no resolution or density target"
                            ),
                        ));
                    }
                }
            } else {
                2048
            };
            sets.push(Set {
                id,
                size,
                padding: (size / 512).max(2),
            });
        }
        let mut groups: Vec<Vec<Island>> = sets.iter().map(|_| Vec::new()).collect();
        for mut chart in islands(parts, &projected, local)? {
            let cage = match shapes.get(chart.part) {
                Some(Shape::Subdiv { cage }) => Some(cage),
                Some(Shape::ControlCage { cage }) => Some(cage.as_ref()),
                _ => None,
            };
            if let Some(cage) = cage
                && let Some((_, scale)) = cage.chart_density.iter().find(|(k, _)| *k == chart.key)
            {
                chart.density_scale *= *scale;
            }
            // A fillet can meet the area-based density target and still fit
            // between all four MSAA samples. Budget one full texel across
            // the minor axis at the requested density, preserving aspect.
            if let Some(target) = config.and_then(|b| b.target_px_per_mm) {
                let width = chart.extent.y * target * q(1000);
                chart.density_scale = chart.density_scale.max(width.recip());
            }
            // Keep the minor axis sampleable even if large surfaces share
            // the sheet. This uniform lower bound preserves chart aspect.
            if let Some(px) = config.and_then(|b| b.min_chart_px) {
                chart.min_scale = px / chart.extent.y;
            }
            groups[parts[chart.part].atlas].push(chart);
        }
        for (charts, set) in groups.iter_mut().zip(&mut sets) {
            let mut low = ZERO;
            if let Some(b) = config
                && let Some(target) = b.target_px_per_mm
                && !b.atlas_resolutions.contains_key(&set.id)
            {
                low = target * q(1000);
                let limit = set.size;
                set.size = [1024u32, 2048, 4096]
                    .into_iter()
                    .find(|&s| s <= limit && pack(charts, s, s / 512, low))
                    .ok_or_else(|| {
                        Error::new(
                            "atlas_density",
                            format!("{}: {target} px/mm cannot fit within {limit} px", set.id),
                        )
                        .details(json!({
                            "atlas":set.id, "max_resolution":limit, "target_px_per_mm":target
                        }))
                    })?;
                set.padding = set.size / 512;
            }
            let size = set.size;
            let padding = set.padding;
            let mut high = q(size)
                / charts
                    .iter()
                    .map(|c| c.extent.x * c.density_scale)
                    .fold(ZERO, Q::max);
            for _ in 0..128 {
                let mid = (low + high) * MID;
                if mid == low || mid == high {
                    break;
                }
                if pack(charts, size, padding, mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            if low == ZERO || !pack(charts, size, padding, low) {
                return Err(Error::new(
                    "atlas_full",
                    format!(
                        "{}: {} charts cannot fit {size}x{size}",
                        set.id,
                        charts.len()
                    ),
                ));
            }
            for chart in charts {
                let [x, y, w, h] = chart.rect_px;
                let center = V2::new(q(x) + q(w) * MID, q(y) + q(h) * MID);
                let scale = (chart.density_scale * low).max(chart.min_scale);
                for &f in &chart.faces {
                    let (key, points) = &mut projected[chart.part][f];
                    debug_assert_eq!(*key, chart.key);
                    for point in points {
                        let mut p = *point - chart.min;
                        if chart.rotate {
                            p = V2::new(chart.extent.x - p.y, p.x);
                        }
                        *point = (center + (p - chart.extent * MID) * scale) / q(size);
                    }
                }
            }
        }
        for (i, p) in parts.iter().enumerate() {
            if p.owner != i {
                let (owners, tail) = projected.split_at_mut(i);
                tail[0].copy_from_slice(&owners[p.owner]);
            }
        }
        let mut atlas = Vec::new();
        let mut metrics = Vec::new();
        let mut total = Stats::default();
        let mut set_stats: Vec<_> = sets.iter().map(|_| Stats::default()).collect();
        for (i, (part, points)) in parts.iter().zip(projected).enumerate() {
            let mut stats = Stats::default();
            let faces = parameterize(part, points, &mut stats).map_err(|e| e.part(&part.id))?;
            if part.owner == i {
                total.add(&stats);
                set_stats[part.atlas].add(&stats);
            }
            let charts = &groups[part.atlas];
            let set = &sets[part.atlas];
            let mut metrics_part = stats.report(set.size);
            if sets.len() > 1 || set.id != "main" {
                metrics_part["atlas"] = json!(set.id);
            }
            metrics_part["islands"] =
                json!(charts.iter().filter(|c| c.part == i).collect::<Vec<_>>());
            metrics.push(metrics_part);
            atlas.push(faces);
        }
        let mut records = BTreeMap::new();
        let mut texels = ZERO;
        let mut capacity = ZERO;
        for ((charts, set), stats) in groups.iter().zip(&sets).zip(&set_stats) {
            check_overlap(&atlas, parts, charts, false)?;
            // Recheck the corners actually stored by the legacy renderer.
            check_overlap(&atlas, parts, charts, true)?;
            let mut v = stats.report(set.size);
            v["islands"] = json!(charts.len());
            v["resolution"] = json!(set.size);
            v["padding_px"] = json!(set.padding);
            records.insert(&set.id, v);
            let pixels = q(set.size).powi(2);
            texels += stats.uv * pixels;
            capacity += pixels;
        }
        let mut summary = total.report(sets[0].size);
        summary["set"] = json!("TEXCOORD_0");
        summary["islands"] = json!(groups.iter().map(Vec::len).sum::<usize>());
        if sets.len() == 1 {
            summary["resolution"] = json!(sets[0].size);
            summary["padding_px"] = json!(sets[0].padding);
        }
        if sets.len() > 1 || sets[0].id != "main" {
            summary["atlases"] = json!(records);
            summary["coverage"] = json!(texels / capacity);
            summary["texels_per_meter"] = json!((texels / total.surface).sqrt());
            summary["px_per_mm"] = json!((texels / total.surface).sqrt() * (q(1) / q(1000)));
        }
        Ok(Self {
            sets,
            parts: atlas,
            metrics,
            total: summary,
        })
    }
}

#[derive(Default)]
struct Stats {
    surface: Q,
    uv: Q,
    stretch_sum: Q,
    stretch_max: Q,
}

impl Stats {
    fn add(&mut self, other: &Self) {
        self.surface += other.surface;
        self.uv += other.uv;
        self.stretch_sum += other.stretch_sum;
        self.stretch_max = self.stretch_max.max(other.stretch_max);
    }
    fn report(&self, size: u32) -> Value {
        json!({
            "surface_area":self.surface,"coverage":self.uv,
            "texels_per_meter":(self.uv/self.surface).sqrt()*q(size),
            "px_per_mm":(self.uv/self.surface).sqrt()*q(size)*(q(1)/q(1000)),
            "stretch_mean":self.stretch_sum/self.surface,"stretch_max":self.stretch_max,
            "overlap_ratio":0,"degenerate_triangles":0
        })
    }
}

fn parameterize(p: &Part, projected: Vec<(u32, [V2; 3])>, stats: &mut Stats) -> Result<Vec<Face>> {
    let mut frames = BTreeMap::new();
    for (f, (tri, &(id, uv))) in p.mesh.triangles.iter().zip(&projected).enumerate() {
        let determinant = det(uv);
        let stored = det(uv.map(|v| v.stored_uv()));
        if !stored.is_finite() || stored == ZERO || stored.signum() != determinant.signum() {
            return Err(Error::new(
                "degenerate_uv",
                format!("face {f} collapsed or flipped at storage precision"),
            ));
        }
        if determinant == ZERO || !determinant.is_finite() {
            return Err(Error::new(
                "degenerate_uv",
                format!("face {f} collapsed during atlas packing"),
            ));
        }
        if uv
            .iter()
            .any(|q| q.min_element() < ZERO || q.max_element() > ONE)
        {
            return Err(Error::new(
                "uv_out_of_range",
                format!("face {f} outside [0,1]"),
            ));
        }
        let [a, b, c] = tri.indices.map(|i| p.mesh.positions[i as usize]);
        let [s, t, u] = uv;
        let du = ((b - a) * (u.y - s.y) - (c - a) * (t.y - s.y)) / determinant;
        let dv = ((c - a) * (t.x - s.x) - (b - a) * (u.x - s.x)) / determinant;
        let area = world_area(p, tri);
        let world = p.world;
        let x = world.transform_vector3(du);
        let y = world.transform_vector3(dv);
        // Ratio of singular values of dP/dUV from the 2x2 Gram eigenvalues.
        let (xx, yy) = (x.length_squared(), y.length_squared());
        let trace = xx + yy;
        let diff = (xx - yy).hypot(TWO * x.dot(y));
        let stretch = (trace + diff) / (TWO * x.cross(y).length());
        if !stretch.is_finite() {
            return Err(Error::new(
                "degenerate_uv",
                format!("face {f} has singular derivatives"),
            ));
        }
        stats.add(&Stats {
            surface: area,
            uv: determinant.abs() * MID,
            stretch_sum: stretch * area,
            stretch_max: stretch,
        });
        let (unit_u, unit_v) = (du.normalize(), dv.normalize());
        for (k, v) in tri.indices.into_iter().enumerate() {
            let pair = frames
                .entry((id, v, uv[k].to_array(), tri.normals[k].to_array()))
                .or_insert((V3::ZERO, V3::ZERO));
            pair.0 += unit_u;
            pair.1 += unit_v;
        }
    }
    let mut faces = Vec::with_capacity(projected.len());
    for (f, (tri, (island, uv))) in p.mesh.triangles.iter().zip(projected).enumerate() {
        let mut tangent = [V4::ZERO; 3];
        for (corner, out) in tangent.iter_mut().enumerate() {
            let n = tri.normals[corner];
            let (x, y) = frames[&(
                island,
                tri.indices[corner],
                uv[corner].to_array(),
                n.to_array(),
            )];
            let t = (x - n * n.dot(x)).normalize();
            let sign = n.cross(t).dot(y);
            if !t.is_finite() || !sign.is_finite() || sign == ZERO {
                return Err(Error::new(
                    "invalid_tangent",
                    format!("face {f}, corner {corner}"),
                ));
            }
            *out = t.extend(sign.signum());
        }
        faces.push(Face {
            uv,
            tangent,
            island,
        });
    }
    Ok(faces)
}

// Disjoint chart bounds prove separation across islands. Within each chart
// test actual triangle interiors, accepting shared edges and vertices.
fn check_overlap(
    atlas: &[Vec<Face>],
    parts: &[Part],
    charts: &[Island],
    compact: bool,
) -> Result<()> {
    let corners = |face: &Face| {
        if compact {
            face.uv.map(|v| v.stored_uv())
        } else {
            face.uv
        }
    };
    let mut islands = Vec::with_capacity(charts.len());
    let mut boxes = Vec::new();
    for chart in charts {
        let faces = &atlas[chart.part];
        let mut min = V2::splat(Q::MAX);
        let mut max = V2::splat(-Q::MAX);
        boxes.clear();
        for &f in &chart.faces {
            let [a, b, c] = corners(&faces[f]);
            let low = a.min(b).min(c);
            let high = a.max(b).max(c);
            min = min.min(low);
            max = max.max(high);
            boxes.push((low, high, f));
        }
        islands.push((min, max, chart));
        boxes.sort_unstable_by(|a, b| a.0.x.cmp(&b.0.x).then(a.2.cmp(&b.2)));
        for (i, &(low, high, f)) in boxes.iter().enumerate() {
            for &(qmin, qmax, k) in &boxes[i + 1..] {
                if qmin.x >= high.x {
                    break;
                }
                if low.y < qmax.y
                    && high.y > qmin.y
                    && overlap(corners(&faces[f]), corners(&faces[k]))
                {
                    return Err(Error::new(
                        "uv_overlap",
                        format!("faces {f} and {k} overlap in {}", chart.id),
                    )
                    .details(serde_json::json!({
                        "compact":compact,
                        "triangles":([f,k]).map(|i|serde_json::json!({
                            "indices":parts[chart.part].mesh.triangles[i].indices,
                            "uv":corners(&faces[i]).map(|p|p.to_array().map(Q::compact))
                        }))
                    }))
                    .part(&parts[chart.part].id));
                }
            }
        }
    }
    islands.sort_by_key(|a| a.0.x);
    for (i, &(low, high, chart)) in islands.iter().enumerate() {
        for &(qmin, qmax, other) in &islands[i + 1..] {
            if qmin.x >= high.x {
                break;
            }
            if low.y < qmax.y && high.y > qmin.y {
                return Err(Error::new(
                    "uv_overlap",
                    format!("packed bounds of {} and {} overlap", chart.id, other.id),
                )
                .part(&parts[chart.part].id));
            }
        }
    }
    Ok(())
}

pub(crate) fn overlap(a: [V2; 3], b: [V2; 3]) -> bool {
    let separated = |p: [V2; 3], other: [V2; 3]| {
        let sign = determinant(p[0], p[1], p[2]).is_negative();
        (0..3).any(|i| {
            other.iter().all(|&v| {
                let cross = determinant(p[i], p[(i + 1) % 3], v);
                cross == bnum::types::I1024::default() || cross.is_negative() != sign
            })
        })
    };
    !separated(a, b) && !separated(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_corners_cannot_reach_a_bake_or_export() {
        let scene = crate::scene::Scene::parse(
            br#"{
            "materials":[{"id":"m","color":[24,70,92]}],
            "parts":[{"part_id":"p","material":"m","shape":{"type":"box","size":[1,2,3]}}]
        }"#,
        )
        .unwrap();
        for (point, code) in [
            (V2::ZERO, "degenerate_uv"),
            (V2::new(TWO, ZERO), "uv_out_of_range"),
        ] {
            let mut projected: Vec<_> =
                scene.uv.parts[0].iter().map(|f| (f.island, f.uv)).collect();
            projected[0].1 = [V2::ZERO, V2::Y, point];
            let error = parameterize(&scene.parts[0], projected, &mut Stats::default())
                .err()
                .unwrap();
            assert_eq!(error.code, code);
        }
    }
}
