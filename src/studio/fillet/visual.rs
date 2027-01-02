//! Physical D3D11 comparisons. Framing and heat scales are shared between revisions.
use super::*;
use crate::{cli::Adapter, d3d};
use windows::core::s;

const SHADER: &str = concat!(
    include_str!("../clay.hlsl"),
    include_str!("../../screen_math.hlsl"),
    include_str!("../../optics.hlsl"),
    include_str!("../../angle.hlsl"),
    "\n#define t0 t4\n",
    include_str!("../../radiance.hlsl"),
    "\n#undef t0\n",
    include_str!("visual.hlsl"),
);
const PLANES: [&[&str]; 4] = [
    &["macro", "wireframe", "world_normal"],
    &["zebra", "metal"],
    &["curvature", "radius_error"],
    &["normal_deviation", "displacement"],
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    directory: PathBuf,
    size: Option<usize>,
    adapter: Option<Adapter>,
}

struct Mesh {
    g: Geometry,
    normals: Vec<V3>,
    authored: bool,
    mirrored: bool,
    starts: Vec<usize>,
}
impl Mesh {
    fn read(rev: &Revision, key: Key) -> Result<Self> {
        let g = overview::world_geometry(rev, key)?;
        let mirrored = rev.src()?.world(key.node)?.basis.determinant() < ZERO;
        let stream = normals::world_normals(rev, key)?;
        let authored = stream.is_some();
        let normals = stream.unwrap_or_else(|| {
            let mut area = vec![V3::ZERO; g.points.len()];
            for &f in &g.faces {
                let n = normal(&g.points, f);
                for i in f {
                    area[i] += if mirrored { -n } else { n };
                }
            }
            for n in &mut area {
                *n = n.normalize_or_zero();
            }
            area
        });
        Ok(Self {
            g,
            normals,
            authored,
            mirrored,
            starts: vec![0],
        })
    }
    fn assembled(rev: &Revision, keys: &[Key]) -> Result<Self> {
        let mut result = Self::read(rev, keys[0])?;
        for &key in &keys[1..] {
            let mut part = Self::read(rev, key)?;
            if result.mirrored != part.mirrored {
                for face in &mut part.g.faces {
                    face.swap(1, 2);
                }
            }
            let base = result.g.points.len();
            result.starts.push(base);
            result.g.points.extend(part.g.points);
            result
                .g
                .faces
                .extend(part.g.faces.into_iter().map(|f| f.map(|v| base + v)));
            result
                .g
                .removed
                .extend(part.g.removed.into_iter().map(|v| base + v));
            result.normals.extend(part.normals);
            result.authored &= part.authored;
        }
        Ok(result)
    }
    fn previous(&self, id: usize, prior: &Self) -> Option<usize> {
        let part = self.starts.partition_point(|&v| v <= id) - 1;
        let source = prior.starts[part] + (id - self.starts[part]);
        let end = prior
            .starts
            .get(part + 1)
            .copied()
            .unwrap_or(prior.g.points.len());
        (source < end && !prior.g.removed.contains(&source)).then_some(source)
    }
}

fn radial(s: &Section, p: V3) -> V3 {
    let d = p - s.center;
    d - s.axis * d.dot(s.axis)
}

// A new row has no source vertex ID. Measure the distance to the original
// station polyline rather than inventing a correspondence by row number.
fn displacement(p: V3, id: Option<usize>, original: &Geometry, section: &Section) -> Q {
    if let Some(i) = id {
        return p.distance(original.points[i]);
    }
    if section.ids.len() == 2 {
        return section
            .ids
            .iter()
            .map(|&i| p.distance(original.points[i]))
            .min()
            .unwrap();
    }
    section
        .ids
        .windows(2)
        .map(|pair| {
            let a = original.points[pair[0]];
            let line = original.points[pair[1]] - a;
            let d = line.length_squared();
            let t = if d == ZERO {
                ZERO
            } else {
                ((p - a).dot(line) / d).clamp(ZERO, ONE)
            };
            p.distance_squared(a + line * t)
        })
        .min()
        .unwrap()
        .sqrt()
}

struct Frame<'a> {
    mesh: Mesh,
    band: &'a Band,
    metrics: BTreeMap<usize, [Q; 4]>,
    label: &'static str,
    inward: bool,
}
impl<'a> Frame<'a> {
    fn new(mesh: Mesh, band: &'a Band, source: Option<&Self>, label: &'static str) -> Result<Self> {
        let mut metrics = BTreeMap::new();
        let points = &mesh.g.points;
        let mut directions = BTreeMap::new();
        for s in &band.sections {
            for &id in &s.ids {
                let r = if matches!(band.kind.as_str(), "variable_fillet" | "variable_radius") {
                    points[id] - s.center
                } else {
                    radial(s, points[id])
                };
                directions.insert(id, r);
            }
        }
        let mut orientation = ZERO;
        for &index in &band.faces {
            let face = mesh.g.faces[index];
            let n = normal(points, face);
            for id in face {
                if let Some(r) = directions.get(&id) {
                    orientation += n.dot(*r);
                }
            }
        }
        let inward = (orientation < ZERO) != mesh.mirrored;
        let loft = (band.kind == "curvature_blend")
            .then(|| {
                g2::Loft::new(
                    &mesh.g,
                    band,
                    Affine::IDENTITY,
                    surface::closed(&mesh.g, band),
                )
            })
            .transpose()?;
        for (j, s) in band.sections.iter().enumerate() {
            if s.ids.len() == 2 && band.kind == "recovered_plane_plane" {
                continue;
            }
            if s.ids.len() < 3 {
                return Err(Error::new(
                    "fillet_insufficient_samples",
                    "need three points for section curvature",
                )
                .details(json!({"station":j})));
            }
            for (k, &id) in s.ids.iter().enumerate() {
                let start = k.saturating_sub(1).min(s.ids.len() - 3);
                let [a, b, c] = std::array::from_fn(|i| points[s.ids[start + i]]);
                let p = points[id];
                let r = directions[&id];
                let error = (r.length() - s.radius).abs();
                let expected = loft.as_ref().map_or(r, |l| l.normal(j, s, p));
                let n = if inward { -expected } else { expected };
                let deviation = mesh.normals[id].angle_between(n).to_degrees();
                let curvature = TWO * (b - a).cross(c - a).length()
                    / (a.distance(b) * b.distance(c) * c.distance(a));
                let delta = match source {
                    None => ZERO,
                    Some(before) => displacement(
                        p,
                        mesh.previous(id, &before.mesh),
                        &before.mesh.g,
                        &before.band.sections[j],
                    ),
                };
                let values = [curvature, error, deviation, delta];
                if values.iter().any(|v| !v.is_finite()) {
                    return Err(Error::new(
                        "fillet_precision_exceeded",
                        "undefined visual measurement: check normals and coincident section points",
                    )
                    .details(json!({"stage":"visualization","station":j,"vertex":id})));
                }
                metrics.insert(id, values);
            }
        }
        // The two sides of a material seam keep independent shading slots.
        let stations: BTreeMap<_, _> = band
            .sections
            .iter()
            .enumerate()
            .flat_map(|(j, s)| s.ids.iter().map(move |&id| (points[id], (id, j))))
            .collect();
        for &index in &band.faces {
            for id in mesh.g.faces[index] {
                let Some(&(representative, j)) = stations.get(&points[id]) else {
                    continue;
                };
                if id == representative || metrics.contains_key(&id) {
                    continue;
                }
                let Some(mut row) = metrics.get(&representative).copied() else {
                    continue;
                };
                let target = loft.as_ref().map_or(directions[&representative], |l| {
                    l.normal(j, &band.sections[j], points[id])
                });
                row[2] = mesh.normals[id]
                    .angle_between(if inward { -target } else { target })
                    .to_degrees();
                if !row[2].is_finite() {
                    return Err(Error::new(
                        "fillet_attribute_conflict",
                        "undefined seam normal",
                    ));
                }
                if let Some(before) = source {
                    row[3] = displacement(
                        points[id],
                        mesh.previous(id, &before.mesh),
                        &before.mesh.g,
                        &before.band.sections[j],
                    );
                }
                metrics.insert(id, row);
            }
        }
        Ok(Self {
            mesh,
            band,
            metrics,
            label,
            inward,
        })
    }
}

#[derive(Clone, Copy)]
struct CameraFrame {
    right: V3,
    up: V3,
    back: V3,
    center: V3,
    width: Q,
    depth: Q,
    size: usize,
}
impl CameraFrame {
    fn view(&self, v: V3) -> V3 {
        V3::new(self.right.dot(v), self.up.dot(v), self.back.dot(v))
    }
    fn project(&self, p: V3) -> (V2, Q) {
        let v = self.view(p - self.center);
        let pixel = V2::new(v.x, -v.y) / self.width + V2::splat(MID);
        (pixel * num(self.size), MID - v.z / self.depth)
    }
    fn description(&self) -> Value {
        json!({"center_mm":self.center.to_array(),"back":self.back.to_array(),"up":self.up.to_array(),"width_mm":self.width,"projection":"orthographic"})
    }
}

struct Views {
    full: CameraFrame,
    detail: CameraFrame,
    profile: CameraFrame,
    station: usize,
    scales: [Q; 4],
}
impl Views {
    fn fit(frames: &[Frame<'_>], others: &[Mesh], size: usize) -> Result<Self> {
        let source = &frames[0];
        let station = source
            .band
            .sections
            .iter()
            .enumerate()
            .max_by_key(|(i, s)| {
                (
                    s.ids
                        .iter()
                        .filter_map(|id| source.metrics.get(id).map(|m| m[1]))
                        .max(),
                    std::cmp::Reverse(i.abs_diff(source.band.sections.len() / 2)),
                )
            })
            .map(|(i, _)| i)
            .ok_or_else(|| Error::new("fillet_insufficient_samples", "no section to render"))?;
        let s = &source.band.sections[station];
        let radial = (s.normals[0] + s.normals[1]).normalize();
        let outward = if source.inward { -radial } else { radial };
        let back = (outward + s.axis / num(4)).normalize();
        let right = s.axis.cross(back).normalize();
        let up = back.cross(right);
        let mut lo = V3::splat(Q::MAX);
        let mut hi = -lo;
        for m in frames.iter().map(|f| &f.mesh).chain(others) {
            for (id, &p) in m.g.points.iter().enumerate() {
                if !m.g.removed.contains(&id) {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        let width = (hi - lo).length() * num(11) / num(10);
        let full = CameraFrame {
            right,
            up,
            back,
            center: lo + (hi - lo) * MID,
            width,
            depth: width,
            size,
        };
        let mut a = V3::splat(Q::MAX);
        let mut b = -a;
        let mut scales = [ZERO; 4];
        for f in frames {
            for &id in &f.band.sections[station].ids {
                let p = f.mesh.g.points[id];
                a = a.min(p);
                b = b.max(p);
            }
            for m in f.metrics.values() {
                for k in 0..4 {
                    scales[k] = scales[k].max(m[k]);
                }
            }
        }
        let detail = CameraFrame {
            center: a + (b - a) * MID,
            width: (b - a).length() * num(6) / num(5),
            depth: TWO * width,
            ..full
        };
        let profile = CameraFrame {
            right: s.normals[0],
            up: s.axis.cross(s.normals[0]),
            back: s.axis,
            ..detail
        };
        if !detail.width.is_finite()
            || detail.width <= ZERO
            || !back.is_finite()
            || !width.is_finite()
        {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "undefined camera for fillet section",
            ));
        }
        Ok(Self {
            full,
            detail,
            profile,
            station,
            scales,
        })
    }
}

fn q14(v: Q) -> i32 {
    (v * num(16384)).round().int() as i32
}
fn packed(v: V3) -> [i32; 4] {
    v.extend(ZERO).to_array().map(q14)
}

fn full_mesh(mesh: &Mesh, cam: CameraFrame, vertices: &mut Vec<scan::Vertex>) -> Result<()> {
    let mut snap = ZERO;
    let mut projected = Vec::with_capacity(mesh.g.points.len());
    for (id, &p) in mesh.g.points.iter().enumerate() {
        if mesh.g.removed.contains(&id) {
            projected.push(scan::Vertex::default());
            continue;
        }
        let (xy, z) = cam.project(p);
        projected.push(scan::Vertex::new(
            xy,
            z,
            ONE,
            cam.view(mesh.normals[id]),
            1,
            &mut snap,
        )?);
    }
    vertices.extend(mesh.g.faces.iter().flat_map(|f| f.map(|i| projected[i])));
    Ok(())
}

fn macro_mesh(
    f: &Frame<'_>,
    views: &Views,
    vertices: &mut Vec<scan::Vertex>,
) -> Result<Vec<[i32; 4]>> {
    let cam = views.detail;
    let mut data = Vec::from(scan::lights());
    data.extend([cam.right, cam.up, cam.back].map(packed));
    let mut snap = ZERO;
    let mut projected = BTreeMap::new();
    for &ids in &f.mesh.g.faces {
        let xy = ids.map(|i| {
            *projected
                .entry(i)
                .or_insert_with(|| cam.project(f.mesh.g.points[i]))
        });
        if (0..2)
            .any(|k| xy.iter().all(|p| p.0[k] < ZERO) || xy.iter().all(|p| p.0[k] >= num(cam.size)))
        {
            continue;
        }
        let start = data.len();
        if start + 7 > 8_388_608 {
            return Err(Error::new(
                "resource_limit",
                "fillet attributes exceed 128 MiB",
            ));
        }
        let mut tri = [scan::Vertex::default(); 3];
        for (j, (p, z)) in xy.into_iter().enumerate() {
            tri[j] = scan::Vertex::new(p, z, ONE, [V3::X, V3::Y, V3::Z][j], start, &mut snap)?;
        }
        let area = scan::edge(tri[0].xy, tri[1].xy, tri[2].xy).abs();
        if area == 0 {
            continue;
        }
        // At the snapped positions, a barycentric weight times the altitude
        // is the exact perpendicular distance to its opposite edge. Q28 cut
        // for 3/4 of a pixel, independent of mesh density or aspect ratio.
        let mut edge = [0; 4];
        for k in 0..3 {
            let [x, y] = tri[(k + 1) % 3].xy;
            let [u, v] = tri[(k + 2) % 3].xy;
            let length = num((x - u) as i128).hypot(num((y - v) as i128));
            edge[k] = ((length * num(192) / num(area)).min(ONE) * num(1 << 28))
                .round()
                .int() as i32;
        }
        edge[3] = i32::from(ids.iter().all(|id| f.metrics.contains_key(id)));
        data.push(edge);
        data.extend(ids.map(|i| packed(f.mesh.normals[i])));
        data.extend(ids.map(|id| {
            std::array::from_fn(|k| {
                if edge[3] == 0 || views.scales[k] == ZERO {
                    0
                } else {
                    q14(f.metrics[&id][k] / views.scales[k])
                }
            })
        }));
        vertices.extend(tri);
    }
    Ok(data)
}

// Draw actual ordered samples over a wider ideal circular arc, not an
// annotation of the captured image. Both strokes are depth-tested ribbons.
fn section(f: &Frame<'_>, views: &Views, vertices: &mut Vec<scan::Vertex>) -> Result<()> {
    let s = &f.band.sections[views.station];
    let cam = views.profile;
    let mut snap = ZERO;
    let mut stroke = |a: V3, b: V3, width: Q, depth: Q, color: usize| -> Result<()> {
        let a = cam.project(a).0;
        let b = cam.project(b).0;
        let Some(unit) = (b - a).try_normalize() else {
            return Ok(());
        };
        let offset = unit.perp() * width;
        for p in [
            a - offset,
            a + offset,
            b + offset,
            a - offset,
            b + offset,
            b - offset,
        ] {
            vertices.push(scan::Vertex::new(p, depth, ONE, V3::Z, color, &mut snap)?);
        }
        Ok(())
    };
    for pair in s.ids.windows(2).filter(|_| !f.metrics.is_empty()) {
        stroke(
            f.mesh.g.points[pair[0]],
            f.mesh.g.points[pair[1]],
            ONE + MID,
            MID,
            0x2520ff,
        )?;
    }
    let sweep = s.normals[0].angle_between(s.normals[1]);
    let mut a = s.center + s.normals[0] * s.radius;
    let steps = cam.size.div_ceil(4);
    for i in 1..=steps {
        let b = s.center + s.normals[0].rotate(s.axis, sweep * num(i) / num(steps)) * s.radius;
        stroke(a, b, num(3), MID + MID * MID, 0xf8b62a)?;
        a = b;
    }
    Ok(())
}

struct Capture<'a> {
    session: &'a mut Session,
    directory: &'a Path,
    size: usize,
    label: &'static str,
    images: Value,
}
impl Capture<'_> {
    fn save(&mut self, name: &str, pixels: &[u8]) -> Result<()> {
        let path = self.directory.join(format!("{}_{}.png", self.label, name));
        let coverage = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .count();
        if coverage == 0
            || (name == "radius_error"
                && !pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[3] != 0 && *p != [44, 48, 53, 255]))
        {
            return Err(Error::new(
                "fillet_not_visible",
                "no visible samples in diagnostic view",
            )
            .details(json!({"frame":self.label,"channel":name})));
        }
        self.session
            .stage(path.clone(), clay::encode([self.size; 2], pixels)?)?;
        self.images[name] =
            json!({"path":path,"coverage":coverage,"readback_fingerprint":artifact::hash(pixels)});
        Ok(())
    }
}

fn run(
    session: &mut Session,
    group: &[Key],
    frames: &[Frame<'_>],
    options: &Value,
    rim: Option<&[Value]>,
) -> Result<Value> {
    let key = group[0];
    let opts = Options::deserialize(options).map_err(bad)?;
    let size = opts.size.unwrap_or(768);
    if opts.adapter.is_some_and(|a| a != Adapter::Hardware)
        || !(128..=2048).contains(&size)
        || !opts.directory.is_dir()
    {
        return Err(bad(
            "visualization requires an existing directory, size 128..2048 and adapter hardware",
        ));
    }
    let keys = asset::keys(session.current.src()?)?;
    let others = keys
        .iter()
        .filter(|k| !group.contains(k))
        .map(|&k| Mesh::read(&session.current, k))
        .collect::<Result<Vec<_>>>()?;
    let mut views = Views::fit(frames, &others, size)?;
    if let Some(rim) = rim {
        // Rim indices are in the pre-edit assembly. Keep the same camera
        // across material ranges even if the patch adds several seam copies.
        let mesh = &frames[0].mesh;
        let point = |i: usize| mesh.g.points[rim[i % rim.len()].as_u64().unwrap() as usize];
        let center = (0..rim.len()).fold(V3::ZERO, |sum, i| sum + point(i)) / num(rim.len());
        let mut axis = V3::ZERO;
        let mut radius = ZERO;
        for i in 0..rim.len() {
            let a = point(i) - center;
            axis += a.cross(point(i + 1) - center);
            radius = radius.max(a.length());
        }
        let back = if mesh.mirrored { -axis } else { axis }.normalize();
        let right = (point(0) - center).reject_from_normalized(back).normalize();
        let up = back.cross(right);
        if !up.is_finite() || !radius.is_finite() || radius <= ZERO {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "corner rim does not define a macro view",
            ));
        }
        views.detail = CameraFrame {
            right,
            up,
            back,
            center,
            width: radius * num(5) * MID,
            ..views.detail
        };
        views.full = CameraFrame {
            right,
            up,
            back,
            ..views.full
        };
    }
    let pipeline = clay::pipeline(Adapter::Hardware)?;
    let gpu = &pipeline.gpu;
    if gpu.info.actual != Adapter::Hardware || gpu.info.name.trim().is_empty() {
        return Err(Error::new(
            "invalid_adapter",
            "expected a physical DirectX adapter",
        ));
    }
    let code = d3d::compile(
        SHADER.as_bytes(),
        s!("fillet.hlsl"),
        s!("fillet"),
        s!("cs_5_0"),
    )?;
    d3d::integer_instructions(gpu, &code)?;
    let shader = gpu.compute(&code)?;
    let sky = gpu.sky(Some(ZERO), || crate::ibl::environment(gpu, Some(ZERO)))?;
    let vp = [size, size, 0, 0];
    let [curvature, radial, normal, delta] = views.scales;
    let mut report = json!({"adapter":gpu.info,"shader":artifact::hash(SHADER.as_bytes()),"profile":"cs_5_0",
        "size":[size,size],"parts":keys,"macro_key":key,"station":views.station,
        "full_camera":views.full.description(),"macro_camera":views.detail.description(),"section_camera":views.profile.description(),
        "section":{"red":"measured polyline","blue":"circular reference"},
        "metal":{"environment":"procedural HDR studio","ggx_roughness":"3/40"},
        "heat":{"range":"blue zero to red maximum, grey outside sampled band", "section_curvature_max_per_mm":curvature,
        "absolute_radius_error_max_mm":radial,"normal_deviation_max_deg":normal,"displacement_max_mm":delta,
        "displacement":"from first frame by vertex id; added vertices to source section polyline"}});
    report["macro_primitives"] = json!(group);
    if rim.is_some() {
        report["macro_target"] = json!("joint_corner");
        report["heat"]["scope"] = json!("first incident band only; grey outside measured stations");
        report["section"]["scope"] = json!("first incident band");
    }
    if frames[0].metrics.is_empty() {
        report["section"]["before"] = json!("reference_only_no_measured_arc");
        report["heat"]["displacement"] =
            json!("retained source vertex or distance to nearest surviving contact for added rows");
    }
    for f in frames {
        let mut capture = Capture {
            session,
            directory: &opts.directory,
            size,
            label: f.label,
            images: json!({}),
        };
        let mut vertices = Vec::new();
        full_mesh(&f.mesh, views.full, &mut vertices)?;
        for m in &others {
            full_mesh(m, views.full, &mut vertices)?;
        }
        let render = |v: &[scan::Vertex], i: usize| -> Result<Vec<u8>> {
            let targets = scan::dispatch(gpu, &pipeline.cs, v, [size; 2], vp)?;
            gpu.read_texture(&targets[i])
        };
        capture.save("full", &render(&vertices, 0)?)?;
        vertices.clear();
        section(f, &views, &mut vertices)?;
        capture.save("section", &render(&vertices, 3)?)?;
        vertices.clear();
        let data = macro_mesh(f, &views, &mut vertices)?;
        let diagnostics = scan::Diagnostics {
            data: &data,
            sky: sky.clone(),
            planes: PLANES.map(|names| names.len() as u32),
        };
        let targets = scan::draw(gpu, &shader, &vertices, [size; 2], vp, Some(diagnostics))?;
        for (target, names) in targets.iter().zip(PLANES) {
            let pixels = gpu.read_texture(target)?;
            for (&name, plane) in names.iter().zip(pixels.chunks_exact(size * size * 4)) {
                if f.metrics.is_empty()
                    && matches!(
                        name,
                        "curvature" | "radius_error" | "normal_deviation" | "displacement"
                    )
                {
                    capture.images[name] = json!({"status":"absent_source_profile"});
                } else {
                    capture.save(name, plane)?;
                }
            }
        }
        report[f.label] = json!({"images":capture.images,"normals":if f.mesh.authored {"NORMAL"} else {"area_weighted_geometry"}});
    }
    Ok(report)
}

pub(super) fn render(
    session: &mut Session,
    key: Key,
    band: &Band,
    options: &Value,
) -> Result<Value> {
    joint(session, None, &[key], band, options, None)
}

pub(super) fn compare(
    before: &Revision,
    before_band: &Band,
    session: &mut Session,
    key: Key,
    band: &Band,
    options: &Value,
) -> Result<Value> {
    joint(
        session,
        Some((before, before_band)),
        &[key],
        band,
        options,
        None,
    )
}

pub(super) fn joint(
    session: &mut Session,
    before: Option<(&Revision, &Band)>,
    keys: &[Key],
    band: &Band,
    options: &Value,
    rim: Option<&[Value]>,
) -> Result<Value> {
    let mesh = Mesh::assembled(&session.current, keys)?;
    if let Some((before, prior)) = before {
        let original = Frame::new(Mesh::assembled(before, keys)?, prior, None, "before")?;
        let repaired = Frame::new(mesh, band, Some(&original), "after")?;
        run(session, keys, &[original, repaired], options, rim)
    } else {
        let frame = Frame::new(mesh, band, None, "current")?;
        run(session, keys, &[frame], options, rim)
    }
}

#[cfg(all(test, feature = "hardware-tests"))]
#[test]
fn fillet_hardware_comparison() {
    let _scope = crate::studio::DeviceScope;
    let output = std::env::var_os("MANDREL_FILLET_OUTPUT").map(PathBuf::from);
    let directory = output.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("mandrel-fillet-{}", std::process::id()))
    });
    std::fs::create_dir_all(&directory).unwrap();
    let mut session = super::tests::fixture(num(5), 16, 5, ONE / num(10));
    let response = session
        .run(json!([{
            "op":"repair_fillet","key":{"node":0,"primitive":0},"scope":"selection",
            "max_displacement_mm":ONE / num(5),"chord_tolerance_mm":ONE / num(100),
            "visualization":{"adapter":"hardware","directory":directory,"size":512}
        }]))
        .unwrap();
    let result = &response["results"][0];
    let report = &result["visualization"];
    assert_eq!(report["adapter"]["actual"], "hardware");
    assert!(
        !report["adapter"]["name"]
            .as_str()
            .unwrap()
            .trim()
            .is_empty()
    );
    for frame in ["before", "after"] {
        for name in [
            "full",
            "macro",
            "section",
            "wireframe",
            "world_normal",
            "zebra",
            "metal",
            "curvature",
            "radius_error",
            "normal_deviation",
            "displacement",
        ] {
            let image = &report[frame]["images"][name];
            let bytes = std::fs::read(image["path"].as_str().unwrap()).unwrap();
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; 512 * 512 * 4];
            let info = reader.next_frame(&mut pixels).unwrap();
            assert_eq!(
                (info.width, info.height, info.color_type),
                (512, 512, png::ColorType::Rgba)
            );
            assert_eq!(artifact::hash(&pixels), image["readback_fingerprint"]);
            let colors: BTreeSet<_> = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .filter(|c| c[3] != 0)
                .collect();
            assert!(!colors.is_empty(), "{frame} {name} empty");
            match name {
                "zebra" => assert_eq!(colors.len(), 2, "{frame}: alternating reflections"),
                "section" => assert_eq!(colors.len(), 2, "{frame}: actual and ideal profiles"),
                "world_normal" | "metal" => {
                    assert!(colors.len() > 32, "{frame} {name} lacks shading")
                }
                "displacement" if frame == "before" => assert!(colors.contains(&[0, 0, 255, 255])),
                "displacement" => assert!(colors.iter().any(|p| p[0] > 200 && p[2] == 0)),
                _ => {}
            }
        }
    }
    for name in ["radius_error", "wireframe", "displacement", "section"] {
        assert_ne!(
            report["before"]["images"][name]["readback_fingerprint"],
            report["after"]["images"][name]["readback_fingerprint"],
            "{name}"
        );
    }
    eprintln!("fillet diagnostics: {}", report["adapter"]);
    if output.is_some() {
        crate::studio::output(
            &directory.join("report.json"),
            &serde_json::to_vec_pretty(result).unwrap(),
        )
        .unwrap();
    } else {
        std::fs::remove_dir_all(directory).unwrap();
    }
}
