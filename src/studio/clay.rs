use super::*;
use crate::{
    cli::Adapter,
    d3d::{self, Gpu, compile},
};
use windows::{Win32::Graphics::Direct3D11::ID3D11ComputeShader, core::s};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    keys: Vec<Key>,
    camera: Camera,
    size: [usize; 2],
    adapter: Adapter,
    sheet: PathBuf,
    mask: Option<Mask>,
    pose: Option<glb::Pose>,
}
pub(super) fn png(path: &Path, [w, h]: [usize; 2], rgba: &[u8]) -> Result<()> {
    if path.extension().is_none_or(|x| x != "png") {
        return Err(bad("expected .png output"));
    }
    // Cache only lossless compression. The full fresh readback is compared,
    // including dimensions. No projection, draw, or audit is skipped.
    struct Encoded {
        size: [usize; 2],
        rgba: Vec<u8>,
        png: Vec<u8>,
    }
    const LIMIT: usize = 16 * 1024 * 1024;
    thread_local! {static ENCODED:std::cell::RefCell<std::collections::VecDeque<Encoded>>=const{std::cell::RefCell::new(std::collections::VecDeque::new())};}
    if let Some(result) = ENCODED.with_borrow(|cache| {
        cache
            .iter()
            .find(|e| e.size == [w, h] && e.rgba == rgba)
            .map(|e| output(path, &e.png))
    }) {
        return result;
    }
    let buf = encode([w, h], rgba)?;
    output(path, &buf)?;
    let cost = rgba.len() + buf.capacity();
    if cost <= LIMIT {
        ENCODED.with_borrow_mut(|cache| {
            let mut used = cache
                .iter()
                .map(|e| e.rgba.len() + e.png.capacity())
                .sum::<usize>();
            while cache.len() >= 8 || used + cost > LIMIT {
                let old = cache.pop_front().unwrap();
                used -= old.rgba.len() + old.png.capacity();
            }
            cache.push_back(Encoded {
                size: [w, h],
                rgba: rgba.to_vec(),
                png: buf,
            });
        });
    }
    Ok(())
}
pub(super) fn encode([w, h]: [usize; 2], rgba: &[u8]) -> Result<Vec<u8>> {
    let mut buf = vec![];
    let mut encoder = png::Encoder::new(&mut buf, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().map_err(bad)?;
    writer.write_image_data(rgba).map_err(bad)?;
    writer.finish().map_err(bad)?;
    Ok(buf)
}
// One immediate context on the calling stdio/CLI thread. Shader source,
// entry points, compile options and target formats are fixed in this binary.
// Switching adapter replaces the entire device-bound pipeline.
pub(super) struct Pipeline {
    pub(super) gpu: Gpu,
    pub(super) cs: ID3D11ComputeShader,
}
thread_local! {static LAST:std::cell::RefCell<Option<std::rc::Rc<Pipeline>>>=const {std::cell::RefCell::new(None)};}
// Release COM objects while the CLI thread is still running. TLS destructors
// on Windows may run under the loader lock after the driver has shut down.
pub(crate) struct DeviceScope;
impl Drop for DeviceScope {
    fn drop(&mut self) {
        LAST.with_borrow_mut(Option::take);
    }
}
pub(super) fn pipeline(adapter: Adapter) -> Result<std::rc::Rc<Pipeline>> {
    LAST.with_borrow_mut(|cache| {
        if let Some(p) = cache
            && p.gpu.info.requested == adapter
        {
            return Ok(p.clone());
        }
        let gpu = Gpu::new(adapter)?;
        let code = compile(
            include_bytes!("clay.hlsl"),
            s!("clay.hlsl"),
            s!("main"),
            s!("cs_5_0"),
        )?;
        d3d::integer_instructions(&gpu, &code)?;
        let cs = gpu.compute(&code)?;
        let p = std::rc::Rc::new(Pipeline { gpu, cs });
        *cache = Some(p.clone());
        Ok(p)
    })
}
impl Review {
    pub fn render(self, src: &glb::Source, changes: &Changes) -> Result<Value> {
        self.draw(src, changes, false, 1, None, None)
    }
    fn draw(
        self,
        src: &glb::Source,
        changes: &Changes,
        audit: bool,
        scale: usize,
        capture: Option<&mut Vec<u8>>,
        viewport: Option<[usize; 4]>,
    ) -> Result<Value> {
        let [w, h] = self.size;
        let vp = viewport.unwrap_or([w, h, 0, 0]);
        let [vw, vh, _, _] = vp;
        if vw > 32767 || vh > 32767 {
            return Err(bad("viewport exceeds D3D11 coordinate range"));
        }
        if self.keys.is_empty()
            || self.keys.len() > 0xffffff
            || !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || !audit && !self.camera.calibrated
        {
            return Err(bad(
                "review needs keys, 1..4096 dimensions and calibrated camera",
            ));
        }
        let mut cam = self.camera.projection()?;
        cam.focal *= crate::fixed::q(scale);
        cam.principal *= crate::fixed::q(scale);
        let mut vertices = vec![];
        let mut snap = ZERO;
        let mut near = Q::MAX;
        let mut far = -Q::MAX;
        let mut meshes = vec![];
        for &key in &self.keys {
            let g = if let Some(pose) = &self.pose {
                pose.evaluate(src, changes, key)?
            } else {
                let mut g = src.geometry(key, changes)?;
                let world = src.world(key.node)?;
                for p in &mut g.points {
                    *p = world.transform_point3(*p)
                }
                g
            };
            for (i, p) in g.points.iter().enumerate() {
                if g.removed.contains(&i) {
                    continue;
                }
                let z = cam.back.dot(cam.origin - *p);
                near = near.min(z);
                far = far.max(z);
            }
            meshes.push(g)
        }
        let margin = ((far - near) * (num(2) / num(100))).max(num(1) / num(1000));
        near -= if cam.perspective {
            margin.min(near * MID)
        } else {
            margin
        };
        far += margin;
        for (index, g) in meshes.into_iter().enumerate() {
            let mut normals = vec![V3::ZERO; g.points.len()];
            for &f in &g.faces {
                let n = normal(&g.points, f);
                for i in f {
                    normals[i] += n;
                }
            }
            let mut projected = vec![];
            for (i, (&pt, n)) in g.points.iter().zip(normals).enumerate() {
                if g.removed.contains(&i) {
                    projected.push(scan::Vertex::default());
                    continue;
                }
                let p = cam.project(pt)?.0;
                let z = cam.back.dot(cam.origin - pt);
                let (d, divisor) = if cam.perspective {
                    (far * (z - near) / (far - near) / z, z)
                } else {
                    ((z - near) / (far - near), ONE)
                };
                let n = V3::new(cam.right.dot(n), -cam.down.dot(n), cam.back.dot(n))
                    .normalize_or_zero();
                projected.push(scan::Vertex::new(p, d, divisor, n, index + 1, &mut snap)?);
            }
            for f in g.faces {
                for i in f {
                    vertices.push(projected[i])
                }
            }
        }
        let pipeline = pipeline(self.adapter)?;
        let gpu = &pipeline.gpu;
        let targets = scan::dispatch(gpu, &pipeline.cs, &vertices, self.size, vp)?;
        let mut sheet = vec![0; w * h * 16];
        let mut coverage = 0;
        let mut silhouette = Value::Null;
        for (i, t) in targets.iter().enumerate() {
            let pixels = gpu.read_texture(t)?;
            if i == 1 {
                coverage = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|c| c[3] != 0)
                    .count();
                if let Some(mask) = &self.mask {
                    silhouette = mask.compare(&pixels, [w, h])?
                }
            }
            for (y, row) in pixels.chunks_exact(w * 4).enumerate() {
                let start = ((y + h * (i / 2)) * 2 + i % 2) * w * 4;
                sheet[start..start + w * 4].copy_from_slice(row);
            }
        }
        if coverage == 0 && capture.is_none() {
            return Err(bad("no visible triangles; check camera and keys"));
        }
        let cross = if audit {
            crosscheck(&vertices, &sheet, w, h, vp, snap)?
        } else {
            Value::Null
        };
        if !self.sheet.as_os_str().is_empty() {
            png(&self.sheet, [2 * w, 2 * h], &sheet)?
        }
        let result = json!({"adapter":gpu.info,"raster":cross,"supersample":scale,"draw_fingerprint":scan::hash(&vertices),"readback_fingerprint":super::artifact::hash(&sheet),"pose":self.pose,"coverage":coverage,"silhouette":silhouette,"order":["clay","silhouette","depth","part_id"],"parts":self.keys,"near_far_mm":[near,far],"sheet":self.sheet});
        if let Some(out) = capture {
            *out = sheet;
        }
        Ok(result)
    }
}

// Compare the visible raster (including occlusions and holes) independently of
// user-selected chains. Sample locations are pixel centres, not grid corners.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mask {
    image: PathBuf,
    threshold: crate::fixed::Q,
    tolerance_px: crate::fixed::Q,
    overlay: PathBuf,
    heatmap: PathBuf,
}
// Median split over pixel indices. Pixel centres have the same offset on
// each axis, so ranking and pruning need only exact integer differences.
type Pixel = [usize; 2];
fn split_pixels(p: &mut [Pixel], axis: usize) {
    if p.is_empty() {
        return;
    }
    let (left, _, right) = p.select_nth_unstable_by_key(p.len() / 2, |v| (v[axis], v[1 - axis]));
    split_pixels(left, 1 - axis);
    split_pixels(right, 1 - axis);
}
fn nearest_pixel(p: &[Pixel], target: Pixel, axis: usize, best: &mut (u128, Pixel)) {
    if p.is_empty() {
        return;
    }
    let (l, r) = p.split_at(p.len() / 2);
    let (&v, r) = r.split_first().unwrap();
    let delta = |i: usize| (v[i].abs_diff(target[i]) as u128).pow(2);
    *best = (*best).min((delta(0) + delta(1), v));
    let (a, b) = if target[axis] < v[axis] {
        (l, r)
    } else {
        (r, l)
    };
    nearest_pixel(a, target, 1 - axis, best);
    if delta(axis) <= best.0 {
        nearest_pixel(b, target, 1 - axis, best)
    }
}
impl Mask {
    fn compare(&self, rgba: &[u8], [w, h]: [usize; 2]) -> Result<Value> {
        use crate::fixed::{MID, ONE, V2, ZERO, q};
        let (x, y, reference, _) = crate::sample::read(&self.image, false, None)?;
        if (x, y) != (w, h) || !(ZERO..=ONE).contains(&self.threshold) || self.tolerance_px <= ZERO
        {
            return Err(bad(
                "reference mask needs matching dimensions, linear threshold 0..1 and positive tolerance_px",
            ));
        }
        let target = reference
            .iter()
            .map(|p| crate::sample::luminance(p) >= self.threshold)
            .collect::<Vec<_>>();
        let rendered = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3] != 0)
            .collect::<Vec<_>>();
        let edge = |mask: &[bool]| {
            (0..mask.len())
                .filter(|&i| {
                    mask[i]
                        && (i % w == 0
                            || i % w == w - 1
                            || i < w
                            || i >= w * (h - 1)
                            || !mask[i - w]
                            || !mask[i + w]
                            || !mask[i - 1]
                            || !mask[i + 1])
                })
                .map(|i| [i % w, i / w])
                .collect::<Vec<_>>()
        };
        let a = edge(&rendered);
        let b = edge(&target);
        if a.is_empty() || b.is_empty() {
            return Err(bad("empty silhouette"));
        }
        let mut overlay = vec![];
        let mut heat = vec![0; rgba.len()];
        let (mut common, mut union) = (0, 0);
        for (&r, &t) in rendered.iter().zip(&target) {
            common += usize::from(r && t);
            union += usize::from(r || t);
            overlay.extend(match (r, t) {
                (true, true) => [180, 180, 190, 255],
                (false, true) => [240, 44, 47, 255],
                (true, false) => [24, 110, 255, 255],
                _ => [0, 0, 0, 0],
            })
        }
        let mut errors = vec![];
        let mut worst = (ZERO, V2::ZERO, V2::ZERO);
        let centre = |[x, y]: Pixel| V2::new(q(x) + MID, q(y) + MID);
        let mut sum = ZERO;
        for (src, dst, reverse) in [(&a, &b, false), (&b, &a, true)] {
            let mut tree = dst.clone();
            split_pixels(&mut tree, 0);
            for &pos in src {
                let mut nearest = (u128::MAX, [0, 0]);
                nearest_pixel(&tree, pos, 0, &mut nearest);
                let d2 = q(nearest.0);
                sum += d2;
                let d = d2.sqrt();
                let (p, q) = (centre(pos), centre(nearest.1));
                errors.push(d);
                if d > worst.0 {
                    worst = if reverse {
                        (d, q, p - q)
                    } else {
                        (d, p, q - p)
                    }
                }
                let k = if d >= self.tolerance_px {
                    255
                } else {
                    (crate::fixed::q(255) * d / self.tolerance_px).floor().int() as u8
                };
                let i = 4 * (pos[1] * w + pos[0]);
                heat[i..i + 4].copy_from_slice(&[k, 255 - k, 30, 255])
            }
        }
        png(&self.overlay, [w, h], &overlay)?;
        png(&self.heatmap, [w, h], &heat)?;
        errors.sort_unstable();
        let n = errors.len();
        Ok(
            json!({"iou":q(common)/q(union),"boundary_samples":n,"rms_px":(sum/q(n)).sqrt(),
            "median_px":(errors[(n-1)/2]+errors[n/2])*MID,"max_px":worst.0,"worst_px":worst.1,
            "correction_px":worst.2,"coverage":q(errors.partition_point(|d|*d<=self.tolerance_px))/q(n)}),
        )
    }
}

#[allow(clippy::too_many_arguments)]
// D3D triangle setup on the 8-bit subpixel grid. Test every sample, including
// top-left ties, against the untouched four-target readback.
// The auditor visits every pixel centre in every projected bounding box.
// It does not read the span buffers or their interpolation coefficients.
fn crosscheck(
    vertices: &[scan::Vertex],
    sheet: &[u8],
    w: usize,
    h: usize,
    [_, _, sx, sy]: [usize; 4],
    snap: Q,
) -> Result<Value> {
    let mut depth = vec![scan::UNIT; w * h];
    let mut ids = vec![0u32; w * h];
    for tri in vertices.as_chunks::<3>().0 {
        let mut xy = tri.map(|v| v.xy);
        let mut z = tri.map(|v| i128::from(v.depth));
        let mut area = scan::edge(xy[0], xy[1], xy[2]);
        if area == 0 {
            continue;
        }
        if area < 0 {
            xy.swap(1, 2);
            z.swap(1, 2);
            area = -area;
        }
        let limits = |i: usize, offset: usize, size: usize| {
            let c =
                xy.map(|p| (p[i].div_euclid(256) - offset as i64).clamp(0, size as i64) as usize);
            *c.iter().min().unwrap()..(*c.iter().max().unwrap() + 1).min(size)
        };
        for y in limits(1, sy, h) {
            'sample: for x in limits(0, sx, w) {
                let (u, v) = (((x + sx) * 256 + 128) as i64, ((y + sy) * 256 + 128) as i64);
                let mut d = 0i128;
                for j in 0..3 {
                    let [ax, ay] = xy[(j + 1) % 3];
                    let [bx, by] = xy[(j + 2) % 3];
                    let e = i128::from(bx - u) * i128::from(ay - v)
                        - i128::from(by - v) * i128::from(ax - u);
                    let e = -e;
                    if e < 0 || e == 0 && (by > ay || by == ay && bx < ax) {
                        continue 'sample;
                    }
                    d += z[j] * e;
                }
                let k = y * w + x;
                let d = (d + area / 2) / area;
                if d < depth[k] {
                    depth[k] = d;
                    ids[k] = tri[0].id;
                }
            }
        }
    }
    let mut first = None;
    let mut count = 0;
    for k in 0..w * h {
        let (x, y) = (k % w, k / w);
        let i = 4 * (2 * w * y + x);
        let j = i + 8 * w * h;
        let id = u32::from_le_bytes([
            sheet[j + w * 4],
            sheet[j + w * 4 + 1],
            sheet[j + w * 4 + 2],
            0,
        ]);
        let expected = ids[k];
        let depth_u8 = (((scan::UNIT - depth[k]) * 255 + scan::UNIT / 2) / scan::UNIT) as u8;
        let alpha = if expected == 0 { 0 } else { 255 };
        if expected != id
            || [i, i + 4 * w, j, j + 4 * w]
                .iter()
                .any(|s| sheet[*s + 3] != alpha)
            || sheet[j].abs_diff(depth_u8) > 1
        {
            count += 1;
            if first.is_none() {
                first = Some(
                    json!({"pixel":[x,y],"gpu_id":id,"expected_id":expected,"gpu_depth":sheet[j],"expected_depth":depth_u8}),
                )
            }
        }
    }
    let report = json!({"samples":w*h,"mismatches":count,"first":first,"max_snap_texels":snap,"depth_unorm8_tolerance":1});
    if count != 0 {
        return Err(Error::new(
            "visibility_unresolved",
            "D3D11 coverage, ID or normalized depth differs",
        )
        .details(report));
    }
    Ok(report)
}

pub(super) fn plan(
    [width, height]: [usize; 2],
    scale: usize,
    tile: Option<usize>,
) -> Result<[usize; 3]> {
    if !matches!(scale, 1 | 2 | 4 | 8) {
        return Err(bad("expected supersample 1,2,4,8"));
    }
    let (w, h) = (width * scale, height * scale);
    let side = tile.unwrap_or(if w.max(h) > 4096 { 2048 } else { 4092 });
    if !(32..=4092).contains(&side) {
        return Err(bad("tile_px must be in 32..4092 including supersampling"));
    }
    if w * h > 67_108_864 || w.max(h) > 32767 {
        return Err(Error::new("alignment_budget_exhausted","review exceeds D3D11 viewport or per-channel sample budget")
        .details(json!({"size":[w,h],"samples":w*h,"limit":67108864,"max_dimension":32767,"readback_bytes":w*h*16})));
    }
    Ok([w, h, side])
}
pub(super) fn tiles(
    rev: &Revision,
    adapter: Adapter,
    path: Option<&Path>,
    [w, h, tile]: [usize; 3],
    scale: usize,
) -> Result<Value> {
    let keys = blockout::keys(rev.src()?)?;
    let camera = rev.view.camera()?;
    let mut sheet = path.map(|_| vec![0u8; 16 * w * h]);
    let mut records = vec![];
    let (mut overlap, mut coverage, mut intersection, mut union) = (0usize, 0usize, 0usize, 0usize);
    // A stripe holds four RGBA planes. Retain the two-pixel halo on both
    // sides of the next horizontal seam. No full-frame allocation for audits.
    let rows = tile.min((2_097_152 / w).max(32));
    let mut stripe = vec![[[0u8; 4]; 4]; w * (rows + 4).min(h)];
    let mut hashes = [0xcbf29ce484222325u64; 4];
    let mut max_snap = ZERO;
    for y in (0..h).step_by(rows) {
        let sy = y.saturating_sub(2);
        let th = (y + rows + 2).min(h) - sy;
        for x in (0..w).step_by(tile) {
            let sx = x.saturating_sub(2);
            let tw = (x + tile + 2).min(w) - sx;
            let mut buf = vec![];
            let mut report = Review {
                keys: keys.clone(),
                camera: camera.clone(),
                size: [tw, th],
                adapter,
                sheet: PathBuf::new(),
                mask: None,
                pose: None,
            }
            .draw(
                rev.src()?,
                &rev.changes,
                true,
                scale,
                Some(&mut buf),
                Some([w, h, sx, sy]),
            )?;
            report["origin_texels"] = json!([sx, sy]);
            report["size_texels"] = json!([tw, th]);
            max_snap = max_snap.max(report["raster"]["max_snap_texels"].fixed_value().unwrap());
            for j in 0..th {
                for i in 0..tw {
                    let pixel = &mut stripe[j * w + sx + i];
                    let seen = (x > 0 && i < 4) || (y > 0 && j < 4);
                    for (ch, old) in pixel.iter_mut().enumerate() {
                        let start = 4 * ((j + th * (ch / 2)) * 2 * tw + i + tw * (ch % 2));
                        let sample = &buf[start..start + 4];
                        if !seen {
                            old.copy_from_slice(sample);
                        } else if (ch == 1 || ch == 3) && sample != old
                            || ch == 2 && sample[0].abs_diff(old[0]) > 1
                        {
                            return Err(Error::new(
                                "visibility_unresolved",
                                format!("tile disagreement at {},{} channel {ch}", sx + i, sy + j),
                            ));
                        }
                    }
                    overlap += usize::from(seen);
                }
            }
            records.push(report);
        }
        for gy in y..(y + rows).min(h) {
            let py = (num(gy) + MID) / num(scale);
            let mut events = vec![];
            for l in rev.view.lines.values().filter(|l| l.required && l.closed) {
                for (p, q) in subpixel::segments(&l.points_px, true) {
                    if (p.y > py) != (q.y > py) {
                        events.push(p.x + (py - p.y) * (q.x - p.x) / (q.y - p.y));
                    }
                }
            }
            events.sort();
            let mut j = 0;
            for x in 0..w {
                while j < events.len() && events[j] < (num(x) + MID) / num(scale) {
                    j += 1;
                }
                let pixel = &stripe[(gy - sy) * w + x];
                let model = pixel[1][3] != 0;
                coverage += usize::from(model);
                intersection += usize::from(model && j % 2 == 1);
                union += usize::from(model || j % 2 == 1);
                for (ch, sample) in pixel.iter().enumerate() {
                    hashes[ch] = crate::material::extend_fingerprint(hashes[ch], sample);
                    if let Some(out) = &mut sheet {
                        let dst = 4 * ((gy + h * (ch / 2)) * 2 * w + x + w * (ch % 2));
                        out[dst..dst + 4].copy_from_slice(sample);
                    }
                }
            }
        }
        if y + rows < h {
            let first = (y + rows - 2 - sy) * w;
            stripe.copy_within(first..th * w, 0);
        }
    }
    if coverage == 0 {
        return Err(bad("no visible samples"));
    }
    if let (Some(p), Some(buf)) = (path, &sheet) {
        png(p, [2 * w, 2 * h], buf)?;
    }
    let mut r = records[0].clone();
    r["tiles"] = Value::Array(records);
    r["origin_texels"] = json!([0, 0]);
    r["size_texels"] = json!([w, h]);
    r["coverage"] = json!(coverage);
    r["iou"] = json!(num(intersection) / num(union));
    r["overlap_samples"] = json!(overlap);
    r["raster"]["samples"] = json!(w * h);
    r["raster"]["max_snap_texels"] = json!(max_snap);
    r["sheet"] = json!(path);
    r["plane_fingerprints"] = json!(hashes.map(|x| format!("{x:016x}")));
    r["readback_fingerprint"] = json!(artifact::hash(
        &hashes
            .into_iter()
            .flat_map(u64::to_le_bytes)
            .collect::<Vec<_>>()
    ));
    r["fingerprint_layout"] = json!("fnv64-le-of-rgba-plane-hashes");
    Ok(r)
}
pub(super) fn zoom(report: &Value, overlay: &Path, path: &Path) -> Result<Value> {
    let worst = report["curves"]
        .as_array()
        .and_then(|a| a.iter().find(|l| l["id"] == report["worst_id"]))
        .ok_or_else(|| bad("missing worst region"))?;
    let a = &worst["redline_to_model"];
    let b = &worst["model_to_redline"];
    let point = if a["lower_px"].fixed_value() > b["lower_px"].fixed_value() {
        &a["worst_px"]
    } else {
        &b["worst_px"]
    };
    let p: V2 = serde_json::from_value(point.clone()).map_err(bad)?;
    let file = std::fs::File::open(overlay).map_err(|e| Error::file(overlay, e))?;
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .map_err(bad)?;
    let mut bytes = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| bad("overlay dimensions"))?
    ];
    let frame = reader.next_frame(&mut bytes).map_err(bad)?;
    let mut enlarged = vec![0; 512 * 512 * 4];
    for y in 0..512 {
        for x in 0..512 {
            let i = p.x.floor().int() as i32 + x / 8 - 32;
            let j = p.y.floor().int() as i32 + y / 8 - 32;
            if i >= 0 && j >= 0 && i < frame.width as i32 && j < frame.height as i32 {
                let at = (j as usize * frame.width as usize + i as usize) * 4;
                let dst = (y * 512 + x) as usize * 4;
                enlarged[dst..dst + 4].copy_from_slice(&bytes[at..at + 4]);
            }
        }
    }
    png(path, [512; 2], &enlarged)?;
    Ok(json!({"path":path,"center_px":point,"scale":8,"id":worst["id"]}))
}

// Render a full-resolution region with the same projection, sample grid,
// occluders and near/far planes as an uncropped diagnostic frame.
pub(super) fn crop(
    rev: &Revision,
    adapter: Adapter,
    [x, y, w, h]: [usize; 4],
    path: &Path,
) -> Result<Value> {
    let image = rev.view.reference()?;
    let [width, height] = image.size;
    if !(1..=4096).contains(&w)
        || !(1..=4096).contains(&h)
        || x.checked_add(w).is_none_or(|n| n > width)
        || y.checked_add(h).is_none_or(|n| n > height)
    {
        return Err(bad(
            "crop requires x,y,w,h in original image and 1..4096 dimensions",
        ));
    }
    let current = alignment::Reference::open(image.id.clone(), image.image.clone())?;
    if current.fingerprint != image.fingerprint {
        return Err(Error::new(
            "changed_dependency",
            "reference changed before crop",
        ));
    }
    let mut tile = vec![];
    let frame = Review {
        keys: blockout::keys(rev.src()?)?,
        camera: rev.view.camera()?.clone(),
        size: [w, h],
        adapter,
        sheet: PathBuf::new(),
        mask: None,
        pose: None,
    }
    .draw(
        rev.src()?,
        &rev.changes,
        true,
        1,
        Some(&mut tile),
        Some([width, height, x, y]),
    )?;
    let mut output = vec![0u8; 8 * w * h];
    for i in 0..h {
        let src = 4 * ((i + y) * width + x);
        let dst = 8 * w * i;
        output[dst..dst + 4 * w].copy_from_slice(&image.rgba[src..src + 4 * w]);
        output[dst + 4 * w..dst + 8 * w].copy_from_slice(&tile[dst..dst + 4 * w]);
    }
    png(path, [2 * w, h], &output)?;
    Ok(
        json!({"path":path,"region_px":[x,y,w,h],"order":["original","clay"],"render":frame,"verified":false}),
    )
}
pub(super) fn contact_sheet(frames: &[Value], size: usize, path: &Path) -> Result<Vec<Value>> {
    // Downsample only the contact sheet. Full diagnostic PNGs are kept.
    let side = size.min(512);
    let width = side * 2;
    let band = side + 18;
    let mut out = vec![0u8; 4 * width * band * 2];
    let mut sources = vec![];
    let glyphs = [
        [2u8, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
    ];
    for (i, frame) in frames.iter().enumerate() {
        let source = Path::new(frame["sheet"].as_str().unwrap());
        let data = crate::script::read(source)?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .map_err(bad)?;
        let mut img = vec![0; size * size * 16];
        let info = reader.next_frame(&mut img).map_err(bad)?;
        if info.width as usize != size * 2
            || info.height as usize != size * 2
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
            || artifact::hash(&img) != frame["readback_fingerprint"]
        {
            return Err(Error::new(
                "post_save_mismatch",
                "review image differs from readback",
            ));
        }
        let base = (i / 2) * band * width + i % 2 * side;
        for (y, &bits) in glyphs[i].iter().enumerate() {
            for x in 0..3 {
                if bits & (4 >> x) != 0 {
                    for j in 0..2 {
                        for k in 0..2 {
                            let off = (base + (3 + y * 2 + j) * width + 5 + x * 2 + k) * 4;
                            out[off..off + 4].copy_from_slice(&[242, 193, 48, 255]);
                        }
                    }
                }
            }
        }
        for y in 0..side {
            for x in 0..side {
                let src = 4
                    * (2 * size * ((2 * y + 1) * size / (2 * side))
                        + (2 * x + 1) * size / (2 * side));
                let dst = 4 * (base + (18 + y) * width + x);
                out[dst..dst + 4].copy_from_slice(&img[src..src + 4]);
            }
        }
        sources.push(json!({"number":i+1,"source":source,"coverage":frame["coverage"],"readback":frame["readback_fingerprint"]}));
    }
    png(path, [width, band * 2], &out)?;
    Ok(sources)
}

#[cfg(test)]
#[test]
fn nearest_pixel_matches_exhaustive_distance_with_ties() {
    for seed in [3u64, 811, 0x121c12455] {
        let mut state = seed;
        let mut random = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for n in [1, 2, 17, 138, 599] {
            let mut tree = (0..n)
                .map(|_| [random() % 71, random() % 53])
                .collect::<Vec<_>>();
            split_pixels(&mut tree, 0);
            for _ in 0..126 {
                let target = [random() % 93, random() % 71];
                let mut result = (u128::MAX, [0, 0]);
                nearest_pixel(&tree, target, 0, &mut result);
                let exact = tree
                    .iter()
                    .map(|&[x, y]| {
                        let a = x as i128 - target[0] as i128;
                        let b = y as i128 - target[1] as i128;
                        ((a * a + b * b) as u128, [x, y])
                    })
                    .min()
                    .unwrap();
                assert_eq!(result, exact);
            }
        }
    }
}

// No reference image, annotation, bindings or review mask enter this path.
pub(super) struct Exposure {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    pub ids: Vec<u32>,
    pub info: Value,
}
pub(super) fn expose(
    src: &glb::Source,
    changes: &Changes,
    camera: &Camera,
    pose: Option<&glb::Pose>,
    [w, h, tile]: [usize; 3],
    scale: usize,
) -> Result<Exposure> {
    let keys = blockout::keys(src)?;
    let mut rgba = vec![0; w * h * 4];
    let mut ids = vec![0; w * h];
    let mut tiles = vec![];
    for y in (0..h).step_by(tile) {
        for x in (0..w).step_by(tile) {
            let (tw, th) = (tile.min(w - x), tile.min(h - y));
            let mut buf = vec![];
            let report = Review {
                keys: keys.clone(),
                camera: camera.clone(),
                size: [tw, th],
                adapter: Adapter::Hardware,
                sheet: PathBuf::new(),
                mask: None,
                pose: pose.cloned(),
            }
            .draw(
                src,
                changes,
                true,
                scale,
                Some(&mut buf),
                Some([w, h, x, y]),
            )?;
            for j in 0..th {
                for i in 0..tw {
                    let k = (y + j) * w + x + i;
                    let a = 4 * (j * 2 * tw + i);
                    let b = a + 4 * tw;
                    let c = b + 8 * tw * th;
                    let id = u32::from_le_bytes(buf[c..c + 4].try_into().unwrap()) & 0xffffff;
                    if (id != 0) != (buf[b + 3] != 0) {
                        return Err(bad("inconsistent D3D mask and ID"));
                    }
                    ids[k] = id;
                    rgba[k * 4..k * 4 + 4].copy_from_slice(&buf[a..a + 4]);
                }
            }
            tiles.push(json!({"origin":[x,y],"size":[tw,th],"raster":report["raster"],"hash":report["readback_fingerprint"]}));
        }
    }
    let info = json!({"tiles":tiles,"adapter":pipeline(Adapter::Hardware)?.gpu.info,"shader":artifact::hash(include_bytes!("clay.hlsl")),"profile":"cs_5_0","parts":keys});
    Ok(Exposure {
        size: [w, h],
        rgba,
        ids,
        info,
    })
}
