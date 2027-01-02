//! Resolution hints are measurements, not a reason to change the requested
//! atlas size. Seam pairs are sampled on opposite charts of the same edge.
use crate::fixed::{q as num, *};
use crate::{
    graph::{Graph, Node},
    scene::Scene,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn metric(g: &Graph, name: &str, scale: Q) -> Option<Q> {
    match &g.nodes[name] {
        Node::LocalMm => Some(scale),
        Node::WorldMm => Some(ONE),
        Node::Combine { x, y, z } => {
            // A projection or permutation preserves units. Arbitrary scalar
            // arithmetic, repeated axes and mixed frames need a Jacobian.
            let mut source = None;
            let mut axes = [false; 3];
            for id in [x, y, z] {
                match &g.nodes[id] {
                    Node::Scalar { .. } => (),
                    Node::Component { input, axis }
                        if !axes[*axis as usize] && source.is_none_or(|s| s == input) =>
                    {
                        axes[*axis as usize] = true;
                        source = Some(input);
                    }
                    _ => return None,
                }
            }
            metric(g, source?, scale)
        }
        Node::Component { input, .. }
        | Node::Project { coord: input, .. }
        | Node::Rotate2d { coord: input, .. }
        | Node::Repeat { coord: input, .. }
        | Node::Distance { coord: input, .. } => metric(g, input, scale),
        _ => None,
    }
}
pub fn sampling(s: &Scene) -> Value {
    let mut parts = json!({});
    let view = s
        .bake
        .as_ref()
        .and_then(|b| b.observation.as_ref())
        .map(|o| num(o.height_px) / (TWO * o.distance_mm * (o.fov_y_deg.to_radians() / TWO).tan()));
    for (i, p) in s.parts.iter().enumerate() {
        let Some(g) = &s.materials[p.material].graph else {
            continue;
        };
        let density = serde_json::from_value::<Q>(s.uv.metrics[i]["px_per_mm"].clone()).unwrap();
        let scale = p
            .world
            .basis
            .0
            .into_iter()
            .map(|p| p.length())
            .min()
            .unwrap();
        let mut bands = json!({});
        for (id, n) in &g.nodes {
            let (source, feature) = match n {
                Node::Wave { input, period } => (input, (*period)),
                Node::Noise { coord, period, .. } => (coord, (*period)),
                Node::Repeat { coord, pitch, .. } => {
                    (coord, pitch.iter().copied().reduce(Q::min).unwrap())
                }
                Node::Fbm {
                    coord,
                    period,
                    lacunarity,
                    octaves,
                    ..
                } => (
                    coord,
                    (*period) / (*lacunarity).powi(i32::from(*octaves) - 1),
                ),
                Node::Voronoi { coord, period, .. } => (coord, (*period)),
                Node::Streak { coord, period, .. } => (coord, (*period) / num(4)),
                Node::PanelGrid {
                    coord,
                    groove,
                    chamfer,
                    miter,
                    notch,
                    ..
                } => (
                    coord,
                    [*miter, *notch]
                        .into_iter()
                        .filter(|x| *x > ZERO)
                        .fold((*groove).min(*chamfer), Q::min),
                ),
                Node::HexGrid {
                    coord, pitch, wall, ..
                } => (coord, (*wall).min((*pitch) - (*wall))),
                Node::Sdf2d {
                    coord,
                    size,
                    radius,
                    chamfer,
                    stroke,
                    ..
                } => (
                    coord,
                    size.iter()
                        .flatten()
                        .chain(radius)
                        .chain(chamfer)
                        .chain(stroke)
                        .copied()
                        .reduce(Q::min)
                        .unwrap(),
                ),
                Node::Stencil { coord, stroke, .. } => (coord, (*stroke)),
                Node::Tile { coord, joint, .. } => (coord, (*joint)),
                Node::SurfaceStroke {
                    radius_mm,
                    hardness,
                    ..
                } => {
                    let width = TWO * *radius_mm;
                    let mm = width * (ONE - *hardness) / (ONE + *hardness);
                    bands[id] = json!({"distance":"polyhedral_geodesic","width_mm":width,"feature_mm":mm,"texels":density*mm,"screen_pixels":view.map(|x|x*mm),"undersampled":density*mm<TWO,"minification":view.is_some_and(|x|x*mm<TWO)});
                    continue;
                }
                Node::Stroke { coord, radius, .. } => (coord, TWO * (*radius)),
                Node::Sample {
                    coord,
                    period,
                    image,
                    ..
                } => {
                    let dims = &s.graph.reports[&s.materials[p.material].id]["images"][image];
                    (
                        coord,
                        (*period) / num(dims["max_dimension"].as_u64().unwrap()),
                    )
                }
                _ => continue,
            };
            if let Some(scale) = metric(g, source, scale) {
                let mm = feature * scale;
                let texels = density * mm;
                bands[id] = json!({"feature_mm":mm,"texels":texels,"screen_pixels":view.map(|x|x*mm),
                    "undersampled":texels<TWO,"minification":view.is_some_and(|x|x*mm<TWO)})
            } else {
                bands[id] = json!({"units":"uv_or_deformed"})
            }
        }
        parts[&p.id] = json!({"px_per_mm":density,"bands":bands,"owner":s.parts[p.owner].id})
    }
    json!({"screen_px_per_mm":view,"parts":parts,"translation_independent":s.local_maps})
}

use crate::error::{Error, Result};
use std::path::Path;
#[derive(Default)]
struct Metric {
    values: Vec<Q>,
    worst: Value,
    max: Option<Q>,
}
impl Metric {
    fn push(&mut self, v: Q, at: &Value) {
        if self.max.is_none_or(|x| x < v) {
            self.max = Some(v);
            self.worst = at.clone()
        }
        self.values.push(v);
    }
    fn report(mut self) -> Value {
        self.values.sort_unstable();
        let n = self.values.len();
        json!({"status":if n==0{"unmeasured"}else{"measured"},"samples":n,"p95":self.values.get(n*95/100),"max":self.max,"worst":self.worst})
    }
}
fn basis(n: V3, t: V4) -> Matrix3 {
    let n = n.normalize();
    let x = (t.truncate() - n * n.dot(t.truncate())).normalize();
    Matrix3([x, n.cross(x) * t.w.signum(), n])
}
fn angle(a: V3, b: V3) -> Q {
    a.normalize()
        .dot(b.normalize())
        .clamp(-ONE, ONE)
        .acos()
        .to_degrees()
}
pub fn seams(
    s: &Scene,
    atlas: usize,
    coverage: &[u8],
    dir: &Path,
    domain: &str,
    read: impl Fn(usize, usize) -> Result<Q>,
) -> Result<Value> {
    let set = &s.uv.sets[atlas];
    let size = set.size as usize;
    let linear = matches!(domain, "gpu_linear" | "linear_reload");
    let table: Vec<_> =
        s.uv.parts
            .iter()
            .enumerate()
            .flat_map(|(i, fs)| fs.iter().map(move |f| (i, f.island)))
            .collect();
    let mut metrics: [Metric; 6] = std::array::from_fn(|_| Metric::default());
    let mut excluded = BTreeMap::<&str, usize>::new();
    let mut uncovered = 0;
    let mut locations = vec![];
    let mut legacy = vec![];
    for (i, p) in s
        .parts
        .iter()
        .enumerate()
        .filter(|(i, p)| p.atlas == atlas && p.owner == *i && p.mesh.hair.is_none())
    {
        let mut pending = BTreeMap::<(u32, u32), (usize, usize)>::new();
        let fs = &s.uv.parts[i];
        let ts = &p.mesh.triangles;
        let boundaries = s.bake.as_ref().unwrap().material_boundaries.get(&p.id);
        for (face, tri) in ts.iter().enumerate() {
            for k in 0..3 {
                let j = (k + 1) % 3;
                let (a, b) = (tri.indices[k], tri.indices[j]);
                let Some((other, m)) = pending.remove(&(b, a)) else {
                    pending.insert((a, b), (face, k));
                    continue;
                };
                let sides = [(face, k, j), (other, (m + 1) % 3, m)];
                let islands = [fs[face].island, fs[other].island];
                let reason = if islands[0] == islands[1] {
                    Some("same_island")
                } else if boundaries.is_some_and(|e| e.contains(&[a, b]) || e.contains(&[b, a])) {
                    Some("material_boundary")
                } else if [(k, (m + 1) % 3), (j, m)]
                    .iter()
                    .any(|&(u, v)| tri.normals[u].dot(ts[other].normals[v]) < num(995) / num(1000))
                {
                    Some("hard_edge")
                } else {
                    None
                };
                if let Some(r) = reason {
                    *excluded.entry(r).or_default() += 1;
                    continue;
                }
                let n = ((fs[face].uv[k] - fs[face].uv[j]).length() * num(size) / num(4))
                    .ceil()
                    .int()
                    .max(3) as usize;
                'sample: for ix in 0..n {
                    let t = (num(ix) + MID) / num(n);
                    let mut channels = [[V3::ZERO; 3]; 2];
                    let mut heights = [ZERO; 2];
                    let mut pixels = [[0usize; 2]; 2];
                    for (side, (f, u, v)) in sides.into_iter().enumerate() {
                        let uv = &fs[f];
                        let edge = uv.uv[u].lerp(uv.uv[v], t);
                        let opp = uv.uv[3 - u - v];
                        let dir = (uv.uv[v] - uv.uv[u]).normalize().perp();
                        let inward = dir * dir.dot(opp - edge).signum();
                        let point = edge * num(size) + inward * (num(3) / num(4));
                        if point.min_element() < ZERO || point.max_element() >= num(size) {
                            *excluded.entry("outside").or_default() += 1;
                            uncovered += 1;
                            continue 'sample;
                        }
                        let [x, y] = point.to_array().map(|q| q.int() as usize);
                        pixels[side] = [x, y];
                        let h = 4 * (y * size + x);
                        let addr = u32::from_le_bytes(coverage[h..h + 4].try_into().unwrap());
                        let reason = if addr >> 28 == 0 {
                            Some("blank_or_padding")
                        } else {
                            let (owner, island) = table[(addr as usize & 0xfffffff) - 1];
                            if owner != i {
                                Some("other_part")
                            } else if island != uv.island {
                                Some("other_island")
                            } else {
                                None
                            }
                        };
                        if let Some(reason) = reason {
                            *excluded.entry(reason).or_default() += 1;
                            uncovered += 1;
                            continue 'sample;
                        }
                        for (c, channel) in channels[side].iter_mut().enumerate() {
                            *channel = V3::new(read(c, h)?, read(c, h + 1)?, read(c, h + 2)?);
                        }
                        let ns = ts[f].normals.map(|n| (p.normal_matrix * n).normalize());
                        let tang = uv.tangent.map(|x| {
                            p.world
                                .transform_vector3(x.truncate())
                                .normalize()
                                .extend(x.w * p.parity)
                        });
                        let frame = basis(ns[u].lerp(ns[v], t), tang[u].lerp(tang[v], t));
                        channels[side][1] = frame * (channels[side][1] * TWO - V3::splat(ONE));
                        if linear && s.height_atlas(atlas) {
                            heights[side] = read(5, h + 3)?
                        }
                    }
                    let at =
                        json!({"part":p.id,"islands":islands,"edge":[a,b],"texels":pixels,"t":t});
                    let [[c, n, o], [d, m, r]] = channels;
                    let delta = (o - r).abs();
                    let base = (c - d).abs().element_sum() / num(3);
                    if !linear {
                        legacy.push(base * num(255))
                    }
                    let degrees = angle(n, m);
                    if !degrees.is_finite() {
                        return Err(
                            Error::new("invalid_seam_normal", "undefined sampled normal")
                                .details(at),
                        );
                    }
                    for (k, val) in [base, delta.x, delta.y, delta.z, degrees]
                        .into_iter()
                        .enumerate()
                    {
                        metrics[k].push(val, &at)
                    }
                    if linear && s.height_atlas(atlas) {
                        metrics[5].push((heights[0] - heights[1]).abs(), &at)
                    }
                    locations.push((
                        pixels,
                        base.max(delta.max_element()).max(degrees / num(180)),
                    ));
                }
            }
        }
        *excluded.entry("open_edge").or_default() += pending.len();
    }
    legacy.sort_unstable();
    let mut out = json!({"domain":domain,"samples":locations.len(),"uncovered":uncovered,"excluded":excluded,"p95_abs_srgb8":legacy.get(legacy.len()*95/100),"max_abs_srgb8":legacy.last(),"status":if locations.is_empty(){"unmeasured"}else{"measured"}});
    for (key, metric) in [
        "base_color",
        "ao",
        "roughness",
        "metallic",
        "normal_deg",
        "height_mm",
    ]
    .into_iter()
    .zip(metrics)
    {
        out[key] = metric.report()
    }
    if !locations.is_empty() && domain.starts_with("gpu_") {
        let mut pixels = vec![0u8; size * size * 3];
        for (points, v) in locations {
            for [x, y] in points {
                let at = 3 * (y * size + x);
                pixels[at] = (v.min(ONE) * num(255)).round().int() as u8;
                pixels[at + 1] = 255 - pixels[at];
            }
        }
        let file = set.file("seams");
        let path = dir.join(&file);
        let mut png = png::Encoder::new(
            std::fs::File::create(&path).map_err(|e| Error::file(&path, e))?,
            set.size,
            set.size,
        );
        png.set_color(png::ColorType::Rgb);
        let fail = |e: png::EncodingError| Error::new("seam_png", e.to_string());
        let mut writer = png.write_header().map_err(fail)?;
        writer.write_image_data(&pixels).map_err(fail)?;
        writer.finish().map_err(fail)?;
        out["locations"] = json!(file);
    }
    Ok(out)
}
