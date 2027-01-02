//! Atlas staging, linear delivery and content-addressed publication.
use super::*;
use crate::precision::{Image, Sample, UNIT, atomic, bad};
use crate::uv::Set;
pub fn stripe(size: u32, budget: Option<u64>) -> Result<u32> {
    // Full 2x UV address grid, six output planes, coverage, a FLOAT transfer
    // and one mapped staging plane. All atlas sides are powers of two >=256.
    let side = u64::from(size);
    let grid = 16 * side * side;
    let row = (side * 16).next_multiple_of(256) * 8 + (side * 4).next_multiple_of(256);
    let mut h = size;
    while grid + row * u64::from(h) > budget.unwrap_or(u64::MAX) {
        h /= 2;
        if h < 4 {
            return Err(bad(format!(
                "atlas texture budget requires at least {} bytes",
                grid + 4 * row
            )));
        }
    }
    Ok(h)
}
pub(super) fn file(set: &Set, name: &str, sample: Sample, hash: &str) -> String {
    format!(
        "{}.{hash}.{}",
        set.file(name).strip_suffix(".png").unwrap(),
        sample.ext()
    )
}
pub(super) fn validate(bytes: &[u8], kind: Sample, size: u32, n: usize, name: &str) -> Result<()> {
    let img = Image::decode(bytes)?;
    if img.w != size || img.h != size || img.n != n || img.kind != kind || img.origin != [0, 0] {
        return Err(bad(format!(
            "{name}: expected {size} square {n} channels {kind:?}"
        )));
    }
    Ok(())
}
fn raw(word: &[u8]) -> Result<i64> {
    Sample::Float32
        .fixed(u32::from_le_bytes(word.try_into().unwrap()))
        .ok_or_else(|| bad("invalid GPU sample"))
}
fn unpack(data: &[u8]) -> Result<Vec<[i64; 4]>> {
    data.as_chunks::<16>()
        .0
        .iter()
        .map(|p| {
            let [r, g, b, a] = p.as_chunks::<4>().0 else {
                unreachable!()
            };
            Ok([raw(r)?, raw(g)?, raw(b)?, raw(a)?])
        })
        .collect()
}
// Only the old distribution/quality metrics use this proxy. Never use
// these clipped codes as the source for a master or a precision decision.
pub(super) fn quality_bytes(pixels: &[[i64; 4]], index: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(pixels.len() * 8);
    let starts = matches!(index, 0 | 3).then(|| crate::resolve::thresholds(16));
    for p in pixels {
        for (c, &v) in p.iter().enumerate() {
            let v = v.clamp(0, UNIT);
            let code = if c < 3
                && let Some(table) = &starts
            {
                table.partition_point(|&a| a <= (v >> 1) as u32) - 1
            } else {
                Sample::Unorm16.encode(v).unwrap() as usize
            };
            bytes.extend((code as u16).to_le_bytes())
        }
    }
    Ok(bytes)
}
// Only original covered texels can donate. Compute once across the entire
// atlas after joining bands, using the subpixel coverage centroid.
fn dilate(maps: &mut [Vec<u8>], coverage: &[u8], set: &Set) {
    let side = set.size as usize;
    let pad = set.padding as usize;
    let mask = |i: usize| coverage[i * 4 + 3] >> 4;
    let mut best = vec![u32::MAX; side * side];
    for i in 0..side * side {
        let m = mask(i);
        if m == 0 {
            continue;
        }
        let (x, y) = (i % side, i / side);
        if x > 0
            && x + 1 < side
            && y > 0
            && y + 1 < side
            && [i - 1, i + 1, i - side, i + side]
                .iter()
                .all(|&j| mask(j) != 0)
        {
            continue;
        }
        let center = |bits: u8| (6 * (m & bits).count_ones() / m.count_ones()) as i32 - 3;
        for v in y.saturating_sub(pad)..=(y + pad).min(side - 1) {
            for u in x.saturating_sub(pad)..=(x + pad).min(side - 1) {
                let j = v * side + u;
                if mask(j) != 0 {
                    continue;
                }
                let d = ((12 * (x as i32 - u as i32) + center(10)).pow(2)
                    + (12 * (y as i32 - v as i32) + center(12)).pow(2))
                    as u32;
                if d < best[j] {
                    best[j] = d;
                    for map in &mut *maps {
                        map.copy_within(i * 16..i * 16 + 16, j * 16)
                    }
                }
            }
        }
    }
}
pub fn linear_set(
    scene: &Scene,
    dir: Option<&Path>,
    atlas: usize,
    coverage: &[u8],
    mut planes: Vec<Vec<u8>>,
    band: u32,
    shader: u64,
) -> Result<Value> {
    let set = &scene.uv.sets[atlas];
    let policy = scene.bake.as_ref().unwrap().precision.as_ref().unwrap();
    let alpha = scene.fiber_atlas(atlas) || scene.alpha_atlas(atlas);
    let height = scene.height_atlas(atlas);
    // Check physical data before making the legacy display proxy.
    for (i, (status, mask)) in planes[1]
        .as_chunks::<16>()
        .0
        .iter()
        .zip(coverage.as_chunks::<4>().0)
        .enumerate()
    {
        if mask[3] >> 4 != 0 && raw(&status[12..])? == UNIT / 2 {
            return Err(Error::new(
                "gpu_range",
                format!(
                    "atlas {} material evaluation or projected normal outside domain, texel [{},{}]",
                    set.id,
                    i % set.size as usize,
                    i / set.size as usize
                ),
            ));
        }
    }
    let mut diagnostics = Vec::new();
    for (k, plane) in planes.iter().enumerate().take(names(scene, atlas).len()) {
        diagnostics.push(quality_bytes(&unpack(plane)?, k)?);
    }
    let Some(dir) = dir else {
        return check_readback(scene, atlas, coverage, &diagnostics);
    };
    let mut stats = audit(scene, atlas, coverage, &diagnostics)?;
    fs::create_dir_all(dir).map_err(|e| Error::file(dir, e))?;
    if !scene.graph.code.is_empty() {
        stats["seams"] =
            crate::graph_audit::seams(scene, atlas, coverage, dir, "gpu_linear", |k, i| {
                Ok(crate::fixed::q(raw(&planes[k][4 * i..4 * i + 4])?) / crate::fixed::q(UNIT))
            })?;
        stats["seams"]["display_proxy"] =
            crate::graph_audit::seams(scene, atlas, coverage, dir, "display_proxy", |k, i| {
                Ok(Samples {
                    data: &diagnostics[k],
                    wide: true,
                }
                .at(i)
                    / crate::fixed::q(255))
            })?;
    }
    drop(diagnostics);
    stats["distribution_domain"] = json!("legacy display proxy only");
    let side = u64::from(set.size);
    let levels = set.padding.ilog2() + 1;
    let chain: u64 = (0..levels).map(|level| 16 * (side >> level).pow(2)).sum();
    stats["allocation_bytes"] = json!({"bake_textures":16*side*side+132*side*u64::from(band),"cpu_raw_planes":100*side*side,"mip_chain_per_map":chain,"mip_levels":levels,"upload_copies":2,"scope":"logical resources, excludes allocator, BVH and compiler"});
    stats["compute"] = json!({"dxil":format!("{shader:016x}"),"graph":"Q31.32","output":"R32G32B32A32_UINT","readback":"R32G32B32A32_FLOAT","rows":band,"dilation":"nearest coverage centroid"});
    fs::create_dir_all(dir).map_err(|e| Error::file(dir, e))?;
    if policy.evidence {
        for (name, bytes) in NAMES
            .iter()
            .copied()
            .zip(planes.iter().map(Vec::as_slice))
            .chain([("coverage", coverage)])
        {
            let file = format!("{}.{name}.{:016x}.raw", set.id, fingerprint(bytes));
            atomic(&dir.join(&file), bytes)?;
            stats["readback"][name] = json!(file);
        }
    }
    dilate(&mut planes, coverage, set);
    let mut records = BTreeMap::new();
    let mut save = |name: &str, values: &[[i64; 4]], n: usize| -> Result<()> {
        let (kind, mut report) = policy.select(name, values, set.size, n)?;
        let image = Image::quantize(set.size, set.size, n, kind, values)?;
        let data = image.encode(name)?;
        let hash = format!("{:016x}", fingerprint(&data));
        let filename = file(set, name, kind, &hash);
        atomic(&dir.join(&filename), &data)?;
        let mut lo = [i64::MAX; 4];
        let mut hi = [i64::MIN; 4];
        for (p, m) in values.iter().zip(coverage.as_chunks::<4>().0) {
            if m[3] >> 4 != 0 {
                for c in 0..n {
                    lo[c] = lo[c].min(p[c]);
                    hi[c] = hi[c].max(p[c]);
                }
            }
        }
        report["domain"] = json!("GPU binary32 to storage");
        report["min_q32"] = json!(&lo[..n]);
        report["max_q32"] = json!(&hi[..n]);
        report["file"] = json!(filename);
        report["fingerprint"] = json!(hash);
        report["channels"] = json!(n);
        report["bytes"] = json!(data.len());
        report["space"] = json!(if matches!(name, "base_color" | "emissive") {
            "linear_srgb"
        } else {
            "data"
        });
        report["unit"] = json!(if name == "height_mm" {
            "mm"
        } else {
            "relative"
        });
        report["alpha"] = json!(if n == 1 {
            "absent"
        } else if name == "base_color" {
            "straight"
        } else {
            "data"
        });
        records.insert(name.to_owned(), report);
        Ok(())
    };
    for (k, name) in names(scene, atlas).iter().copied().enumerate() {
        let mut values = unpack(&planes[k])?;
        for p in &mut values {
            if k != 0 || !alpha {
                p[3] = UNIT
            }
        }
        save(name, &values, 4)?;
        for (label, _, channel) in CHANNELS
            .into_iter()
            .filter(|&(_, j, _)| j == k)
            .chain((k == 0 && alpha).then_some(("opacity", 0, 3)))
        {
            let mono: Vec<_> = values.iter().map(|p| [p[channel], 0, 0, UNIT]).collect();
            save(label, &mono, 1)?;
        }
    }
    if scene.coat_atlas(atlas) {
        let mut coat = Vec::new();
        for (g, e) in planes[4]
            .as_chunks::<16>()
            .0
            .iter()
            .zip(planes[3].as_chunks::<16>().0)
        {
            coat.push([raw(&g[12..])?, raw(&e[12..])?, 0, UNIT]);
        }
        save("clearcoat", &coat, 4)?;
    }
    if height {
        let mut values = unpack(&planes[5])?;
        for p in &mut values {
            p[0] = p[3];
        }
        save("height_mm", &values, 1)?;
    }
    // Reopen the published maps only after releasing the six GPU
    // readback planes (1.5 GiB at 4096 square).
    drop(planes);
    if !scene.graph.code.is_empty() && stats["seams"]["samples"] != 0 {
        let mut loaded = BTreeMap::new();
        for (k, n) in [
            (0, "base_color"),
            (1, "normal"),
            (2, "orm"),
            (5, "height_mm"),
        ] {
            if k == 5 && !height {
                continue;
            }
            let path = dir.join(records[n]["file"].as_str().unwrap());
            loaded.insert(
                k,
                Image::decode(&fs::read(&path).map_err(|e| Error::file(&path, e))?)?,
            );
        }
        stats["seams"]["reload"] =
            crate::graph_audit::seams(scene, atlas, coverage, dir, "linear_reload", |k, i| {
                let img = &loaded[&k];
                Ok(crate::fixed::q(
                    img.kind
                        .fixed(img.pixels[i / 4][if k == 5 { 0 } else { i % 4 }])
                        .ok_or_else(|| bad("invalid reloaded seam sample"))?,
                ) / crate::fixed::q(UNIT))
            })?;
    }
    let owners: Vec<_> = labels(scene, coverage)
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let data = encode(8, set.size, png::ColorType::Rgba, false, &owners)?;
    let hash = format!("{:016x}", fingerprint(&data));
    let filename = file(set, "owners", Sample::Unorm8, &hash);
    atomic(&dir.join(&filename), &data)?;
    stats["owner_map"] = json!({"file":filename,"encoding":"rgba8_le","fingerprint":hash});
    Ok(json!({"resolution":set.size,"maps":records,"statistics":stats}))
}
impl Maps {
    pub fn linear_values(&self, atlas: usize, index: usize, size: u32) -> Result<Vec<[i64; 4]>> {
        let mut values = Image::decode(&self.images[atlas][index])?.values(NAMES[index])?;
        if values.len() != size as usize * size as usize {
            return Err(bad("atlas shape changed"));
        }
        if matches!(index, 1 | 2)
            && let Some(coat) = &self.coats[atlas]
        {
            for (p, c) in values
                .iter_mut()
                .zip(Image::decode(coat)?.values("clearcoat")?)
            {
                p[3] = c[index - 1];
            }
        }
        Ok(values)
    }
    pub fn meta(&self, set: &Set, name: &str) -> &Value {
        &record(&self.records, set)["maps"][name]
    }
}

impl Maps {
    pub fn auxiliary(&self, set: &Set, name: &str) -> Result<Option<Vec<u8>>> {
        let m = self.meta(set, name);
        let Some(path) = m["file"].as_str() else {
            return Ok(None);
        };
        let sample = serde_json::from_value(m["sample"].clone()).map_err(bad)?;
        if path
            != file(
                set,
                name,
                sample,
                m["fingerprint"]
                    .as_str()
                    .ok_or_else(|| bad("missing hash"))?,
            )
            || Path::new(path).file_name().and_then(|v| v.to_str()) != Some(path)
        {
            return Err(bad("invalid auxiliary binding"));
        }
        let bytes = read_checked(record(&self.records, set), &self.dir.join(path), name)?;
        validate(&bytes, sample, set.size, 1, name)?;
        Ok(Some(bytes))
    }
    pub fn adapter(&self) -> &Value {
        &self.records["adapter"]
    }
    pub fn describe(&self, img: &mut Value, set: &Set, name: &str, data: &[u8]) {
        img["mimeType"] = json!(if data.starts_with(&crate::precision::MAGIC) {
            "image/x-exr"
        } else {
            "image/png"
        });
        img["atlas"] = json!(set.id);
        img["semantic"] = json!(name);
        img["storage"] = self.meta(set, name).clone();
    }
    pub fn embedded(scene: &Scene, path: &Path) -> Result<Self> {
        crate::studio::texture_payload(path, |doc, bin| {
            let key = key(scene);
            let contract = &doc["asset"]["textureContract"];
            if contract["key"] != key || contract["version"] != 1 {
                return Err(Error::new(
                    "stale_bake",
                    "MGB texture contract or project revision mismatch",
                ));
            }
            let bindings = doc["images"]
                .as_array()
                .ok_or_else(|| bad("MGB missing images"))?;
            let mut records = json!({"adapter":contract["adapter"]});
            let mut images = vec![];
            let mut coats = vec![];
            let mut cursor = 0;
            for (i, set) in scene.uv.sets.iter().enumerate() {
                let mut group = vec![];
                let mut mask = None;
                let height = scene.height_atlas(i);
                for name in names(scene, i)
                    .iter()
                    .copied()
                    .chain(height.then_some("height_mm"))
                    .chain(scene.coat_atlas(i).then_some("clearcoat"))
                {
                    let n = if name == "height_mm" { 1 } else { 4 };
                    let image = bindings
                        .get(cursor)
                        .ok_or_else(|| bad(format!("missing embedded {name}")))?;
                    if image["atlas"] != set.id
                        || image["semantic"] != name
                        || doc["textures"][cursor]["source"] != cursor
                        || image.get("uri").is_some()
                    {
                        return Err(bad(format!("invalid embedded binding {name}")));
                    }
                    let number = |v: &Value| {
                        v.as_u64()
                            .and_then(|v| usize::try_from(v).ok())
                            .ok_or_else(|| bad(format!("invalid {name} buffer view")))
                    };
                    let view = &doc["bufferViews"][number(&image["bufferView"])?];
                    let start = number(&view["byteOffset"])?;
                    let end = start
                        .checked_add(number(&view["byteLength"])?)
                        .ok_or_else(|| bad("MGB image length overflow"))?;
                    let data = bin
                        .get(start..end)
                        .ok_or_else(|| bad(format!("truncated {name}")))?;
                    let storage = &image["storage"];
                    let kind: Sample =
                        serde_json::from_value(storage["sample"].clone()).map_err(bad)?;
                    let mime = if kind.ext() == "exr" {
                        "image/x-exr"
                    } else {
                        "image/png"
                    };
                    if view["buffer"] != 0
                        || image["mimeType"] != mime
                        || storage["channels"] != n
                        || storage["fingerprint"] != format!("{:016x}", fingerprint(data))
                    {
                        return Err(bad(format!("{name} MIME, layout or fingerprint mismatch")));
                    }
                    validate(data, kind, set.size, n, name)?;
                    let row = if set.id == "main" {
                        &mut records
                    } else {
                        &mut records["atlases"][&set.id]
                    };
                    row["maps"][name] = storage.clone();
                    if name == "clearcoat" {
                        mask = Some(data.to_vec())
                    } else if n == 4 {
                        group.push(data.to_vec())
                    }
                    cursor += 1;
                }
                images.push(group);
                coats.push(mask);
            }
            if cursor != bindings.len() {
                return Err(bad("unexpected embedded textures"));
            }
            Ok(Self {
                images,
                coats,
                key,
                linear: true,
                bit_depth: depth(scene),
                rgba: vec![true; scene.uv.sets.len()],
                dir: path.into(),
                records,
            })
        })
    }
}
