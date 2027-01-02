//! Compact Wendland C2 fields. Landmarks use model millimetres; glTF uses metres.
use crate::fixed::{INVALID, MID, Matrix3, TWO, V2, q as num};
use crate::{
    error::{Error, Result},
    scene::{Part, Scene},
};

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Warp {
    pub radius_mm: Q,
    pub landmarks: Vec<[V3; 2]>,
    #[serde(default)]
    pub curves: Vec<Vec<[V3; 2]>>,
}
fn err(m: impl Into<String>) -> Error {
    Error::new("invalid_morph", m)
}
// Wendland brushes affect only connected one-rings. Freeze the metric
// for both halves of the Taubin filter so the two passes are polynomials
// in the same operator and the low-frequency response stays near unity.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brush {
    #[serde(default)]
    projection: Projection,
    center_mm: V3,
    radii_mm: V3,
    strength: Q,
    #[serde(default)]
    depth_sigma_mm: Option<Q>,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Projection {
    #[default]
    Front,
    PositiveX,
    NegativeX,
}
impl Projection {
    // Orthogonal changes of basis preserve orientation for back-face culling.
    fn local(self, v: V3) -> V3 {
        match self {
            Self::Front => v,
            Self::PositiveX => V3::new(-v.z, v.y, v.x),
            Self::NegativeX => V3::new(v.z, v.y, -v.x),
        }
    }
    fn normal(self) -> V3 {
        match self {
            Self::Front => V3::Z,
            Self::PositiveX => V3::X,
            Self::NegativeX => -V3::X,
        }
    }
}

pub fn fair(
    triangles: &[crate::mesh::Triangle],
    points: &mut [V3],
    brushes: &[Brush],
) -> Result<()> {
    if brushes.iter().any(|b| {
        b.radii_mm.min_element() <= ZERO
            || !(ZERO..=ONE).contains(&b.strength)
            || b.depth_sigma_mm
                .is_some_and(|s| !((num(2) / num(10))..=num(12)).contains(&s))
    }) {
        return Err(err(
            "expected positive fairing radii, normalized strength and depth sigma 0.2..12 mm",
        ));
    }
    let mut links = vec![Vec::new(); points.len()];
    for t in triangles {
        let id = t.indices.map(|j| j as usize);
        for k in 0..3 {
            let [i, j, h] = [id[k], id[(k + 1) % 3], id[(k + 2) % 3]];
            let a = points[i] - points[h];
            let b = points[j] - points[h];
            let area = a.cross(b).length();
            if area == ZERO {
                return Err(err(format!("degenerate fairing triangle {id:?}")));
            }
            let cot = a.dot(b) / area;
            links[i].push((j, cot));
            links[j].push((i, cot));
        }
    }
    let mut active = vec![];
    for (i, ring) in links.iter_mut().enumerate() {
        let weight = brushes
            .iter()
            .map(|b| {
                let t = ((-b.center_mm + points[i] * num(1000)) / b.radii_mm).length_squared();
                b.strength * kernel(t)
            })
            .fold(ZERO, Q::max);
        if weight == ZERO {
            continue;
        }
        ring.sort_unstable_by_key(|v| v.0);
        // Sum opposite cotangents before projecting negative (non-Delaunay)
        // weights to zero. The normalized stencil has spectrum in [0,2].
        ring.dedup_by(|a, b| {
            if a.0 == b.0 {
                b.1 += a.1;
                true
            } else {
                false
            }
        });
        let sum = ring.iter().map(|v| v.1.max(ZERO)).sum::<Q>();
        if sum <= ZERO {
            return Err(err(format!("isolated fairing vertex {i}")));
        }
        for (_, a) in ring {
            *a = (*a).max(ZERO) * weight / sum;
        }
        active.push(i);
    }
    let mut delta = vec![V3::ZERO; active.len()];
    // Paired forward/backward steps damp L² without uniform shrinkage.
    for _ in 0..36 {
        for scale in [(num(54) / num(100)), -(num(555) / num(1000))] {
            for (&i, step) in active.iter().zip(&mut delta) {
                *step = links[i]
                    .iter()
                    .map(|&(j, a)| a * (points[j] - points[i]))
                    .sum::<V3>();
            }
            for (&i, d) in active.iter().zip(&delta) {
                points[i] += scale * *d;
            }
        }
    }
    for b in brushes {
        if let Some(sigma) = b.depth_sigma_mm {
            smooth_depth(triangles, points, b, sigma)?;
        }
    }
    Ok(())
}
// Depth quadrature over the visible sheet in brush coordinates. The posterior socket wall
// can share XY with a cheek vertex, so front-facing triangles alone do
// not isolate a feature. Uniform quadrature removes the effect of loop
// density. 2G(s) - G(sqrt(2)s) reproduces second-order relief.
fn smooth_depth(
    triangles: &[crate::mesh::Triangle],
    points: &mut [V3],
    b: &Brush,
    sigma: Q,
) -> Result<()> {
    let step = sigma * (num(125) / num(1000));
    let local = |p| b.projection.local(p);
    let extent = local(b.radii_mm).abs().truncate() + V2::splat(num(5) * sigma);
    let origin = local(b.center_mm).truncate() - extent;
    let dims = (TWO * extent / step).to_array().map(Q::ceil);
    if dims
        .iter()
        .any(|&d| !d.is_finite() || d <= ZERO || d > num(2048))
    {
        return Err(err("projected brush exceeds 2048 samples per axis"));
    }
    let [w, h] = dims.map(|d| d.int() as usize);
    let xy = |p: V3| (p.truncate() - origin) / step;
    let mut depth = vec![INVALID; w * h];
    for t in triangles {
        let [a, b, c] = t.indices.map(|i| local(points[i as usize] * num(1000)));
        let [p, q, r] = [a, b, c].map(xy);
        let u = q - p;
        let v = r - p;
        let d = u.perp_dot(v);
        if d <= ZERO {
            continue;
        }
        let [left, top] = p.min(q).min(r).to_array().map(|a| a.ceil().int().max(0));
        let [right, bottom] = p.max(q).max(r).to_array().map(Q::int);
        for y in top..=bottom.min(h as i128 - 1) {
            for x in left..=right.min(w as i128 - 1) {
                let (x, y) = (x as usize, y as usize);
                let offset = V2::new(num(x), num(y)) - p;
                let s = offset.perp_dot(v) / d;
                let t = u.perp_dot(offset) / d;
                if s >= ZERO && t >= ZERO && s + t <= ONE {
                    depth[y * w + x] =
                        depth[y * w + x].max(a.z + s * (b.z - a.z) + t * (c.z - a.z));
                }
            }
        }
    }
    let gaussian = (0..=40)
        .map(|v| (-(num(25) / num(100)) * (num(v) / num(8)).powi(2)).exp())
        .collect::<Vec<_>>();
    let mut filtered = vec![ZERO; w * h];
    for (i, &at) in depth.iter().enumerate() {
        if !at.is_finite() {
            continue;
        }
        let (x, y) = (i % w, i / w);
        if x < 39 || y < 39 || x + 39 >= w || y + 39 >= h {
            continue;
        }
        let mut z = [ZERO; 2];
        let mut mass = [ZERO; 2];
        for j in y - 39..=y + 39 {
            for k in x - 39..=x + 39 {
                let e = depth[j * w + k] - at;
                if !e.is_finite() || e.abs() > num(5) * sigma {
                    continue;
                }
                let weight = gaussian[j.abs_diff(y)] * gaussian[k.abs_diff(x)];
                for (l, a) in [weight * weight, weight].into_iter().enumerate() {
                    mass[l] += a;
                    z[l] += a * e;
                }
            }
        }
        filtered[i] = at + (TWO * z[0] / mass[0] - z[1] / mass[1]);
    }
    for v in points {
        let p = *v * num(1000);
        let r = ((p - b.center_mm) / b.radii_mm).length_squared();
        if r >= ONE {
            continue;
        }
        let p = local(p);
        let a = xy(p);
        let i = a.y.int() as usize * w + a.x.int() as usize;
        let ids = [i, i + 1, i + w, i + w + 1];
        if ids.iter().any(|&k| !depth[k].is_finite()) {
            continue;
        }
        let interp = |values: &[Q]| {
            let [x, y, z, t] = ids.map(|k| values[k]);
            let f = a - a.floor();
            (x + f.x * (y - x)) * (ONE - f.y) + (z + f.x * (t - z)) * f.y
        };
        if (interp(&depth) - p.z).abs() < step {
            *v += b.projection.normal()
                * ((num(1) / num(1000)) * (interp(&filtered) - p.z) * b.strength * kernel(r * r));
        }
    }
    Ok(())
}
use crate::fixed::{ONE, Q, V3, ZERO, q};
pub struct Field {
    centers: Vec<V3>,
    coeff: Vec<V3>,
    radius: Q,
}
fn kernel(t: Q) -> Q {
    ({
        let v = (ONE - t).max(ZERO);
        (v * v) * (v * v)
    }) * (ONE + q(4) * t)
}
impl Warp {
    pub fn solve(&self) -> Result<Field> {
        let mut pairs = self.landmarks.clone();
        // Include the control stations and a midpoint on each Catmull-Rom span.
        for curve in &self.curves {
            if curve.len() < 2 {
                return Err(err(
                    "a curve requires at least two source/destination pairs",
                ));
            }
            for i in 0..curve.len() - 1 {
                let [a, b, c, d] =
                    [i.saturating_sub(1), i, i + 1, (i + 2).min(curve.len() - 1)].map(|j| curve[j]);
                pairs.push(b);
                pairs.push(std::array::from_fn(|k| {
                    ((b[k] + c[k]) * q(9) - a[k] - d[k]) / q(16)
                }));
            }
            pairs.push(*curve.last().unwrap());
        }
        let n = pairs.len();
        let radius = self.radius_mm;

        if !(1..=512).contains(&n)
            || radius <= ZERO
            || pairs.iter().flatten().any(|p| !p.is_finite())
        {
            return Err(err("expected positive radius and 1..512 finite stations"));
        }
        let centers: Vec<_> = pairs.iter().map(|p| p[0]).collect();
        let mut l = vec![ZERO; n * n];
        let mut coeff = vec![];
        for (i, &p) in centers.iter().enumerate() {
            let mut v = pairs[i][1] - p;
            for j in 0..=i {
                let a = kernel(p.distance(centers[j]) / radius)
                    - (0..j).map(|k| l[i * n + k] * l[j * n + k]).sum::<Q>();
                if i == j {
                    if a <= (q(1) / q(100000000000u128)) {
                        return Err(err(format!("singular RBF station {i} at {p:?}")));
                    }
                    l[i * n + i] = a.sqrt();
                } else {
                    l[i * n + j] = a / l[j * n + j];
                    v -= coeff[j] * l[i * n + j];
                }
            }
            coeff.push(v / l[i * n + i]);
        }
        for i in (0..n).rev() {
            let mut v = coeff[i];
            for j in i + 1..n {
                v -= coeff[j] * l[j * n + i]
            }
            coeff[i] = v / l[i * n + i];
        }
        Ok(Field {
            centers,
            coeff,
            radius,
        })
    }
}
impl Field {
    pub fn offset_q(&self, point: V3) -> V3 {
        self.centers
            .iter()
            .zip(&self.coeff)
            .map(|(x, v)| *v * kernel(point.distance(*x) / self.radius))
            .sum::<V3>()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    pub name: String,
    pub keys: Vec<[Q; 2]>,
    #[serde(default)]
    pub fields: BTreeMap<String, Warp>,
    #[serde(default)]
    pub stretch: BTreeMap<String, Stretch>,
    #[serde(default)]
    pub aperture: BTreeMap<String, Q>,
    #[serde(default)]
    pub glide: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stretch {
    pivot_mm: V3,
    scale: V3,
}
pub struct Target {
    pub name: String,
    pub keys: Vec<[Q; 2]>,
    pub dp: Vec<V3>,
    pub dn: Vec<V3>,
    pub contraction: Option<Q>,
    pub sampled: Q,
    pub rotation: Option<Matrix3>,
    pub corrective: bool,
}
impl Target {
    pub fn value(&self, x: Q) -> Q {
        let j = self.keys.partition_point(|k| k[0] < x).max(1);
        let [a, u] = self.keys[j - 1];
        if j == self.keys.len() {
            u
        } else {
            let [b, v] = self.keys[j];
            u + (v - u) * (x - a) / (b - a)
        }
    }
}
pub type Shapes = BTreeMap<String, Vec<Target>>;
pub fn compile(
    parts: &[Part],
    materials: &[crate::material::Material],
    channels: Vec<Channel>,
    mut generated: BTreeMap<String, BTreeMap<String, Vec<V3>>>,
) -> Result<Shapes> {
    let mut result = Shapes::new();
    let mut seen = std::collections::BTreeSet::new();
    for c in channels {
        crate::scene::check_id(&c.name)?;
        if !seen.insert(c.name.clone())
            || c.keys.len() < 2
            || c.keys[0][0] != ZERO
            || c.keys.windows(2).any(|k| k[0][0] >= k[1][0])
            || c.keys.iter().any(|k| !(ZERO..=ONE).contains(&k[1]))
        {
            return Err(err(format!(
                "{} requires unique name, increasing times starting at zero and normalized weights",
                c.name
            )));
        }
        let mut destinations = BTreeMap::new();
        if let Some(builtin) = generated.remove(&c.name) {
            destinations.extend(builtin);
        }
        for (id, &amount) in &c.aperture {
            let p = parts
                .iter()
                .find(|p| &p.id == id)
                .ok_or_else(|| err("unknown globe").part(id))?;
            if !(amount > ZERO && amount <= (num(6) / num(10)))
                || !materials[p.material]
                    .finish
                    .as_ref()
                    .is_some_and(|f| matches!(f.pattern, crate::material::Pattern::BeastEye))
                || result
                    .get(id)
                    .is_some_and(|targets| targets.iter().any(|m| m.contraction.is_some()))
            {
                return Err(err(
                    "expected one vertical pupil contraction in (0,0.6] per beast eye",
                )
                .part(id));
            }
            // Move the stromal UV samples tangentially on the globe. Keep
            // each radius invariant at full contraction, including the limbus.
            let center = (p.bounds.min + p.bounds.max) * MID;
            let r = (p.bounds.max.x - p.bounds.min.x) * MID;
            let mut pts = Vec::with_capacity(p.mesh.positions.len());
            for &v in &p.mesh.positions {
                let q = v - center;
                if (q.length() - r).abs() > r * (num(1) / num(1000)) {
                    return Err(err("aperture needs a spherical globe in model space").part(id));
                }
                let flex = (q.z / r).max(ZERO).powi(2);
                let u = V3::new(q.x * (ONE - amount * flex), q.y, q.z);
                pts.push(center + u.normalize() * q.length());
            }
            if destinations.insert(id.clone(), pts).is_some() {
                return Err(err("duplicate iris target").part(id));
            }
        }
        for (id, stretch) in c.stretch {
            if stretch.scale.min_element() <= ZERO
                || !stretch.scale.is_finite()
                || !stretch.pivot_mm.is_finite()
            {
                return Err(err("invalid morph scale or pivot").part(&id));
            }
            let part = parts
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| err("missing morph part").part(&id))?;
            let center = stretch.pivot_mm * (num(1) / num(1000));
            let points = part
                .mesh
                .positions
                .iter()
                .map(|p| center + ((*p) - center) * stretch.scale)
                .collect();
            if destinations.insert(id.clone(), points).is_some() {
                return Err(err("conflicting target").part(&id));
            }
        }
        for (id, w) in c.fields {
            let f = w.solve()?;
            let part = parts
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| err(format!("unknown part {id}")))?;
            if destinations
                .insert(
                    id.clone(),
                    part.mesh
                        .positions
                        .iter()
                        .map(|p| (*p) + f.offset_q((*p) * num(1000)) * (num(1) / num(1000)))
                        .collect(),
                )
                .is_some()
            {
                return Err(err(format!("conflicting target {id}")));
            }
        }
        for id in &c.glide {
            let p = parts
                .iter()
                .find(|p| &p.id == id)
                .ok_or_else(|| err("missing lid").part(id))?;
            let (origin, angle) = p
                .mesh
                .glide
                .ok_or_else(|| err("glide requires spherical membrane").part(id))?;
            if result.contains_key(id) || destinations.contains_key(id) {
                return Err(err("conflicting membrane tracks").part(id));
            }
            // glTF weights interpolate linearly. Add triangular hat functions
            // for intermediate circular arcs so no chord crosses the cornea.
            let mut times = vec![c.keys[0]];
            for pair in c.keys.windows(2) {
                let [[a, u], [b, v]] = [pair[0], pair[1]];
                let mut knots = vec![];
                for i in 1..8 {
                    let f = num(i) / num(8);
                    if (u - f) * (v - f) < ZERO {
                        knots.push([a + (b - a) * (f - u) / (v - u), f]);
                    }
                }
                knots.sort_by_key(|a| a[0]);
                times.extend(knots);
                times.push([b, v]);
            }
            let end = Matrix3::rotation_x(angle) - Matrix3::IDENTITY;
            let mut group = vec![];
            for i in 0..8 {
                let u = num(i) / num(8);
                let delta = if i == 0 {
                    end
                } else {
                    Matrix3::rotation_x(angle * u) - Matrix3::IDENTITY - end * u
                };
                let (name, keys) = if i == 0 {
                    (c.name.clone(), times.clone())
                } else {
                    (
                        format!("{}.arc{i}", c.name),
                        times
                            .iter()
                            .map(|&[t, v]| [t, (ONE - (v - u).abs() * num(8)).max(ZERO)])
                            .collect(),
                    )
                };
                group.push(Target {
                    name,
                    keys,
                    dp: p
                        .mesh
                        .positions
                        .iter()
                        .map(|&v| delta * (v - origin))
                        .collect(),
                    dn: vec![],
                    contraction: None,
                    sampled: ZERO,
                    rotation: Some(delta),
                    corrective: i != 0,
                });
            }
            result.insert(id.clone(), group);
        }
        if destinations.is_empty() && c.glide.is_empty() {
            return Err(err(format!("empty channel {}", c.name)));
        }
        for (id, q) in destinations {
            let (i, p) = parts
                .iter()
                .enumerate()
                .find(|(_, p)| p.id == id)
                .ok_or_else(|| err(format!("missing {id}")))?;
            if q.len() != p.mesh.positions.len()
                || parts
                    .iter()
                    .enumerate()
                    .any(|(k, b)| b.owner == i && k != i)
                || p.owner != i
            {
                return Err(err("morph requires independent matching topology").part(&id));
            }
            let dp: Vec<_> = q
                .iter()
                .zip(&p.mesh.positions)
                .map(|(a, b)| *a - (*b))
                .collect();
            if dp.iter().all(|v| *v == V3::ZERO) {
                return Err(err("empty displacement support").part(&id));
            }
            let normals = |pos: &[V3]| -> Result<Vec<V3>> {
                let mut ns = vec![V3::ZERO; q.len()];
                for t in &p.mesh.triangles {
                    let [a, b, d] = t.indices.map(|j| pos[j as usize]);
                    let n = (b - a)
                        .cross(d - a)
                        .try_normalize()
                        .ok_or_else(|| err("collapsed triangle").part(&id))?;
                    for j in t.indices {
                        ns[j as usize] += n
                    }
                }
                ns.into_iter()
                    .map(|n| {
                        n.try_normalize()
                            .ok_or_else(|| err("singular normal").part(&id))
                    })
                    .collect()
            };
            let dn = normals(&q)?
                .into_iter()
                .zip(normals(&p.mesh.positions.to_vec())?)
                .map(|(a, b)| a - b)
                .collect();
            let contraction = c.aperture.get(&id).copied();
            result.entry(id).or_default().push(Target {
                rotation: None,
                corrective: false,
                contraction,
                sampled: ZERO,
                name: c.name.clone(),
                keys: c.keys.clone(),
                dp,
                dn,
            });
        }
    }
    if !generated.is_empty() {
        return Err(err("missing animation keys for generated targets"));
    }
    Ok(result)
}
pub fn apply(s: &mut Scene, name: &str, w: Q) -> Result<()> {
    let mut found = false;
    for (p, uv) in s.parts.iter_mut().zip(&mut s.uv.parts) {
        if let Some(t) = s
            .morphs
            .get_mut(&p.id)
            .and_then(|v| v.iter_mut().find(|t| t.name == name))
        {
            found = true;
            if let Some((origin, angle)) = p.mesh.glide {
                if t.corrective || t.rotation.is_none() {
                    return Err(err("select the membrane driver").part(&p.id));
                }
                let u = w * num(8);
                let f = u.floor() / num(8);
                let a = Matrix3::rotation_x(angle * f);
                let b = Matrix3::rotation_x(angle * (f + (num(125) / num(1000))));
                let m = a + (b - a) * u.fract();
                for x in &mut p.mesh.positions {
                    *x = origin + m * (*x - origin);
                }
                for (tri, face) in p.mesh.triangles.iter_mut().zip(uv) {
                    for k in 0..3 {
                        let n = (m * tri.normals[k]).normalize();
                        tri.normals[k] = n;
                        let v = face.tangent[k];
                        face.tangent[k] = (m * v.truncate())
                            .reject_from_normalized(n)
                            .normalize()
                            .extend(v.w);
                    }
                }
                continue;
            }
            t.sampled = w;
            for (x, d) in p.mesh.positions.iter_mut().zip(&t.dp) {
                *x += w * *d
            }
            for (tri, f) in p.mesh.triangles.iter_mut().zip(uv) {
                for j in 0..3 {
                    let n = (tri.normals[j] + w * t.dn[tri.indices[j] as usize]).normalize();
                    tri.normals[j] = n;
                    let v = f.tangent[j];
                    f.tangent[j] = v
                        .truncate()
                        .reject_from_normalized(n)
                        .normalize()
                        .extend(v.w);
                }
            }
        }
    }
    if !found {
        return Err(err(format!("missing morph {name}")));
    }
    Ok(())
}
pub fn export(s: &Scene, doc: &mut Value, bin: &mut Vec<u8>, encoding: crate::storage::Encoding) {
    if s.morphs.is_empty() {
        return;
    }
    if doc.get("animations").is_none() {
        doc["animations"] = json!([{"name":"Expressions","channels":[],"samplers":[]}])
    }
    for (i, p) in s.parts.iter().enumerate() {
        let Some(targets) = s.morphs.get(&p.id) else {
            continue;
        };
        let mut times = targets
            .iter()
            .flat_map(|t| t.keys.iter().map(|k| k[0]))
            .collect::<Vec<_>>();
        times.sort_by(Q::cmp);
        times.dedup();
        let mut values = vec![];
        for &x in &times {
            for t in targets {
                values.push(t.value(x));
            }
        }
        let mut scalar = |v: &[Q]| {
            let off = bin.len();
            for x in v {
                encoding.store(bin, *x)
            }
            let views = doc["bufferViews"].as_array_mut().unwrap();
            let view = views.len();
            views.push(json!({"buffer":0,"byteOffset":off,"byteLength":bin.len()-off}));
            let a = doc["accessors"].as_array_mut().unwrap();
            a.push(json!({"bufferView":view,"componentType":encoding.kind(),"count":v.len(),"type":"SCALAR"}));
            a.len() - 1
        };
        let input = scalar(&times);
        let output = scalar(&values);
        doc["accessors"][input]["min"] = json!([0]);
        doc["accessors"][input]["max"] = json!([times.last().unwrap()]);
        let anim = &mut doc["animations"][0];
        let samplers = anim["samplers"].as_array_mut().unwrap();
        let index = samplers.len();
        samplers.push(json!({"input":input,"output":output,"interpolation":"LINEAR"}));
        anim["channels"]
            .as_array_mut()
            .unwrap()
            .push(json!({"sampler":index,"target":{"node":i,"path":"weights"}}));
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subdiv::Cage;
    #[test]
    fn bilateral_depth_brush_preserves_orientation_and_mirror_symmetry() {
        let mut m = crate::mesh::Mesh::default();
        for s in [ONE, -ONE] {
            for j in 0..=24 {
                for i in 0..=24 {
                    let bump = if j == 12 { num(9) / num(10000) } else { ZERO };
                    let k = m.positions.len() as u32;
                    m.positions.push(V3::new(
                        s * ((num(6) / num(100)) + bump),
                        (num(j) - num(12)) * (num(1) / num(1000)),
                        s * (num(12) - num(i)) * (num(1) / num(1000)),
                    ));
                    if i * j > 0 {
                        for t in [[k - 26, k - 25, k], [k - 26, k, k - 1]] {
                            m.triangle(t, [V3::X * s; 3]);
                        }
                    }
                }
            }
        }
        for (projection, s) in [(Projection::PositiveX, ONE), (Projection::NegativeX, -ONE)] {
            let b = Brush {
                projection,
                center_mm: V3::X * (s * num(60)),
                radii_mm: V3::splat(num(10)),
                strength: ONE,
                depth_sigma_mm: Some(num(3)),
            };
            let mut points = m.positions.clone();
            smooth_depth(&m.triangles, &mut points, &b, num(3)).unwrap();
            m.positions = points;
            if s > ZERO {
                assert_eq!(
                    m.positions[937].x,
                    -((num(6) / num(100)) + (num(9) / num(10000)))
                );
            }
        }
        let a = m.positions[312];
        assert!(a.x > (num(6) / num(100)) && a.x < (num(604) / num(10000)));
        assert!((a.x + m.positions[937].x).abs() < (num(1) / num(10000000u128)));
        assert_eq!(a.y, ZERO);
        assert_eq!(a.z, ZERO);
    }
    #[test]
    fn taubin_damps_alternating_relief_without_shrinking_the_patch() {
        use crate::mesh::Mesh;
        let mut m = Mesh::default();
        for y in 0..=32 {
            for x in 0..=32 {
                let h = if (x + y) % 2 == 0 {
                    num(8) / num(100)
                } else {
                    -(num(8) / num(100))
                };
                m.positions
                    .push(V3::new(num(x) - num(16), num(y) - num(16), h) * (num(1) / num(1000)));
                if x * y > 0 {
                    let i = y * 33 + x;
                    for t in [[i - 34, i - 33, i], [i - 34, i, i - 1]] {
                        m.triangle(t, [V3::Z; 3]);
                    }
                }
            }
        }
        let original = m.positions[0];
        let mut points = m.positions.clone();
        fair(
            &m.triangles,
            &mut points,
            &[Brush {
                center_mm: V3::ZERO,
                radii_mm: V3::splat(num(14)),
                strength: num(88) / num(100),
                depth_sigma_mm: None,
                projection: Projection::Front,
            }],
        )
        .unwrap();
        m.positions = points;
        assert_eq!(m.positions[0], original);
        for p in &m.positions {
            if p.truncate().length() < (num(5) / num(1000)) {
                assert!(p.z.abs() < (num(1) / num(100000)));
            }
        }
        let span = m.positions[16 * 33 + 21].x - m.positions[16 * 33 + 11].x;
        assert!((span - (num(1) / num(100))).abs() < (num(1) / num(1000000u128)));
    }
    #[test]
    fn compact_c2_interpolates_curve_and_rejects_duplicate_station() {
        let warp = Warp {
            radius_mm: q(15),
            landmarks: vec![[V3::ZERO, V3::Y]],
            curves: vec![vec![
                [V3::X * q(3), V3::X * q(3) + V3::Z],
                [V3::X * q(6), V3::X * q(6) + V3::Y],
            ]],
        };
        let field = warp.solve().unwrap();
        assert!(field.offset_q(V3::ZERO).distance(V3::Y) < (q(1) / q(1000000u128)));
        assert!(field.offset_q(V3::X * q(3)).distance(V3::Z) < (q(1) / q(1000000u128)));
        assert_eq!(field.offset_q(V3::X * q(21)), V3::ZERO);
        assert!(field.offset_q(V3::X * (q(2099) / q(100))).length() < (q(1) / q(100000000u128)));
        let mut bad = warp;
        bad.landmarks.push(bad.landmarks[0]);
        assert!(bad.solve().is_err());
    }
    #[test]
    fn warp_preserves_closed_connectivity_and_finite_smooth_normals() {
        let mut cage:Cage=serde_json::from_value(json!({
 "positions":[[crate::exact::decimal(-1,2),crate::exact::decimal(-1,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(1,2),crate::exact::decimal(-1,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(1,2),crate::exact::decimal(1,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(-1,2),crate::exact::decimal(1,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(-1,2),crate::exact::decimal(-1,2),crate::exact::decimal(1,2)],[crate::exact::decimal(1,2),crate::exact::decimal(-1,2),crate::exact::decimal(1,2)],[crate::exact::decimal(1,2),crate::exact::decimal(1,2),crate::exact::decimal(1,2)],[crate::exact::decimal(-1,2),crate::exact::decimal(1,2),crate::exact::decimal(1,2)]],
 "faces":[[1,[0,3,2,1]],[2,[4,5,6,7]],[3,[4,7,3,0]],[4,[1,2,6,5]],[5,[0,1,5,4]],[6,[2,3,7,6]]],"levels":4})).unwrap();
        let a = cage.build().unwrap();
        cage.warps.push(Warp {
            radius_mm: q(12),
            landmarks: vec![[V3::Z * q(8), V3::Z * q(10)]],
            curves: vec![],
        });
        let b = cage.build().unwrap();
        let (_, volume, ..) = b
            .inspect(
                crate::fixed::Affine::IDENTITY,
                crate::fixed::Matrix3::IDENTITY,
            )
            .unwrap();
        assert!(volume > crate::fixed::ZERO && a.positions != b.positions);
        for (t, q) in a.triangles.iter().zip(b.triangles) {
            assert_eq!(t.indices, q.indices);
            assert!(
                q.normals
                    .iter()
                    .all(|n| n.dot(q.normals[0]) > num(91) / num(100))
            );
        }
    }
}
