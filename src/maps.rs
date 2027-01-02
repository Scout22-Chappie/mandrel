#[path = "linear_maps.rs"]
mod linear;
use crate::{
    error::{Error, Result},
    material::fingerprint,
    scene::Scene,
};
pub use linear::{linear_set, stripe};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, io::Cursor, path::Path};

pub const NAMES: [&str; 6] = [
    "base_color",
    "normal",
    "orm",
    "emissive",
    "geometry",
    "anisotropy",
];
pub fn names(scene: &Scene, atlas: usize) -> &'static [&'static str] {
    if scene
        .parts
        .iter()
        .any(|p| p.atlas == atlas && scene.materials[p.material].directional())
    {
        &NAMES
    } else {
        &NAMES[..5]
    }
}
pub use crate::texture_stats::Samples;
impl Samples<'_> {
    pub fn at(self, i: usize) -> crate::fixed::Q {
        crate::fixed::q(self.code(i)) / crate::fixed::q(257)
    }
}
fn depth(scene: &Scene) -> u8 {
    scene.bake.as_ref().unwrap().bit_depth
}
fn png_depth(bits: u8) -> png::BitDepth {
    if bits == 16 {
        png::BitDepth::Sixteen
    } else {
        png::BitDepth::Eight
    }
}

pub const CHANNELS: [(&str, usize, usize); 6] = [
    ("ao", 2, 0),
    ("roughness", 2, 1),
    ("metallic", 2, 2),
    ("curvature", 4, 0),
    ("thickness", 4, 1),
    ("gradient", 4, 2),
];

pub struct Maps {
    pub bit_depth: u8,
    pub linear: bool,
    rgba: Vec<bool>,
    pub images: Vec<Vec<Vec<u8>>>,
    pub key: String,
    pub coats: Vec<Option<Vec<u8>>>,
    dir: std::path::PathBuf,
    records: Value,
}

// Both local and full-scene keys include every kernel that writes map
// pixels or changes the stored measurements. Per-atlas graph parameters
// are added separately so an unrelated material does not invalidate a set.
fn kernel_key(seed: u64, shader: &[u8]) -> u64 {
    // Rotation distributes over XOR. Fold the invariant suffix once.
    static SUFFIX: std::sync::LazyLock<(u32, u64)> = std::sync::LazyLock::new(|| {
        let mut folded = 0u64;
        let modules = [
            include_bytes!("hair/fiber.hlsl").as_slice(),
            include_bytes!("hair/atlas.hlsl"),
            include_bytes!("textile.hlsl"),
            include_bytes!("noise.hlsl"),
            include_bytes!("binary.hlsl"),
            include_bytes!("channel.hlsl"),
            include_bytes!("screen_math.hlsl"),
            include_bytes!("sample_uv.hlsl"),
            include_bytes!("resolve.rs"),
            include_bytes!("skin.hlsl"),
            include_bytes!("storage.rs"),
            include_bytes!("maps.rs"),
            include_bytes!("linear_maps.rs"),
            include_bytes!("precision.rs"),
            include_bytes!("texel.rs"),
            include_bytes!("exr.rs"),
            include_bytes!("sampler.rs"),
            include_bytes!("material.rs"),
            include_bytes!("d3d.rs"),
            include_bytes!("graph_noise.hlsl"),
            include_bytes!("graph_filter.hlsl"),
            include_bytes!("graph_math.hlsl"),
            include_bytes!("compute.rs"),
            include_bytes!("material_root.hlsl"),
            include_bytes!("angle.hlsl"),
            include_bytes!("integrate.hlsl"),
            include_bytes!("bake_streams.hlsl"),
            include_bytes!("ray.hlsl"),
            include_bytes!("graph_nodes.hlsl"),
            include_bytes!("graph.hlsl"),
            include_bytes!("bake.rs"),
            include_bytes!("pad.hlsl"),
            include_bytes!("gpu_fixed.rs"),
            include_bytes!("uv_address.rs"),
            include_bytes!("uv_address.hlsl"),
            include_bytes!("trace.rs"),
            include_bytes!("graph.rs"),
            include_bytes!("graph_audit.rs"),
            include_bytes!("geodesic.rs"),
            include_bytes!("stencil.rs"),
            include_bytes!("sample.rs"),
            include_bytes!("fixed.rs"),
            include_bytes!("texture_stats.rs"),
            b"coverage-owner-rgba8-le-1",
        ];
        for code in modules {
            folded = folded.rotate_left(13) ^ fingerprint(code);
        }
        (13 * modules.len() as u32, folded)
    });
    (seed.rotate_left(13) ^ fingerprint(shader)).rotate_left(SUFFIX.0) ^ SUFFIX.1
}

fn manifest_data(bytes: &[u8]) -> Result<Value> {
    let parsed =
        crate::studio::strict_json(bytes).map_err(|e| Error::new("invalid_manifest", e.message))?;
    crate::storage::project_input(parsed).map_err(|e| Error::new("invalid_manifest", e.message))
}
// Translation-independent only for scenes that explicitly request
// per-part occlusion. All other projects retain full scene invalidation.
fn resource_keys(s: &Scene) -> Vec<String> {
    let _perf = crate::perf::span("resources_ns");
    let bounds = s.bake_bounds();
    let mut seed = fingerprint(
        &serde_json::to_vec(&(
            &s.bake,
            [bounds.min, bounds.max].map(|v| v.to_array().map(|x| x.0.to_le_bytes())),
        ))
        .unwrap(),
    );
    seed = kernel_key(seed, crate::bake::surface_shader(s).as_ref());
    let mut hashes = vec![seed; s.uv.sets.len()];
    for (i, p) in s.parts.iter().enumerate() {
        let m = &s.materials[p.material];
        let h = &mut hashes[p.atlas];
        let mut add = |bytes: &[u8]| {
            for &x in bytes {
                *h = (*h ^ u64::from(x)).wrapping_mul(0x100000001b3)
            }
        };
        let mut material = json!(m);
        for node in material["graph"]["nodes"]
            .as_object_mut()
            .unwrap()
            .values_mut()
        {
            if node["op"] == "image" {
                node.as_object_mut().unwrap().remove("path");
            }
        }
        add(&serde_json::to_vec(&(
            &p.id,
            i,
            p.owner,
            material,
            s.graph.reports.get(&m.id),
            &s.uv.sets[p.atlas].id,
        ))
        .unwrap());
        let world = s.bake_world(p);
        for v in world.basis.0.into_iter().chain([world.origin]) {
            for x in v.to_array() {
                add(&x.0.to_le_bytes());
            }
        }
        for v in &p.mesh.positions {
            for x in v.to_array() {
                add(&x.0.to_le_bytes())
            }
        }
        for (t, face) in p.mesh.triangles.iter().zip(&s.uv.parts[i]) {
            add(&crate::quality_gate::owner(s, i, face.island).to_le_bytes());
            for x in t
                .indices
                .into_iter()
                .chain([t.feature, u32::from(t.machined)])
            {
                add(&x.to_le_bytes())
            }
            for x in t.normals.iter().flat_map(|v| v.to_array()) {
                add(&x.0.to_le_bytes())
            }
            for x in face
                .uv
                .iter()
                .flat_map(|v| v.to_array())
                .chain(face.tangent.iter().flat_map(|v| v.to_array()))
            {
                add(&x.0.to_le_bytes())
            }
        }
    }
    hashes.iter().map(|v| format!("{v:016x}")).collect()
}
pub struct Keys {
    resources: Vec<String>,
    full: String,
}
impl Keys {
    pub fn new(scene: &Scene) -> Self {
        let resources = if scene.local_maps {
            resource_keys(scene)
        } else {
            Vec::new()
        };
        let full = key_for(scene, &resources);
        Self { resources, full }
    }
}
pub fn cached(s: &Scene, dir: &Path, adapter: &Value, keys: &Keys) -> Result<Vec<Option<Value>>> {
    let mut records = vec![None; s.uv.sets.len()];
    let path = dir.join("manifest.json");
    if let Some(policy) = &s.bake.as_ref().unwrap().precision {
        // Evidence jobs always render a fresh readback. Normal jobs can
        // reuse only a complete revision on the same physical adapter.
        if !policy.evidence && path.try_exists().map_err(|e| Error::file(&path, e))? {
            let manifest = manifest_data(&crate::script::read(&path)?)?;
            if manifest["key"] == keys.full
                && manifest["precision_version"] == 1
                && &manifest["adapter"] == adapter
            {
                for (slot, set) in records.iter_mut().zip(&s.uv.sets) {
                    let row = record(&manifest, set);
                    if row["statistics"]["covered_texels"].as_u64().is_none() {
                        return Err(Error::new("invalid_manifest", &set.id));
                    }
                    *slot = Some(
                        json!({"maps":row["maps"],"resolution":row["resolution"],"statistics":row["statistics"],"reused":true}),
                    );
                }
                Maps::load_manifest(s, dir, manifest, keys.full.clone())?;
            }
        }
        return Ok(records);
    }
    if s.local_maps && path.try_exists().map_err(|e| Error::file(&path, e))? {
        let manifest = manifest_data(&crate::script::read(&path)?)?;
        if manifest["bit_depth"] == depth(s) && &manifest["adapter"] == adapter {
            for (i, (set, k)) in s.uv.sets.iter().zip(&keys.resources).enumerate() {
                if manifest["resources"][&set.id] != *k {
                    continue;
                }
                let r = record(&manifest, set);
                let maps = r["maps"]
                    .as_object()
                    .ok_or_else(|| Error::new("invalid_manifest", &set.id))?;
                for name in names(s, i)
                    .iter()
                    .chain(CHANNELS.iter().map(|c| &c.0))
                    .copied()
                    .chain(s.coat_atlas(i).then_some("clearcoat"))
                    .chain(s.alpha_atlas(i).then_some("opacity"))
                {
                    read_checked(r, &dir.join(set.file(name)), name)?;
                }
                let label_path = dir.join(set.file("owners"));
                let bytes = fs::read(&label_path).map_err(|e| Error::file(&label_path, e))?;
                if r["statistics"]["owner_map"]["fingerprint"]
                    != format!("{:016x}", fingerprint(&bytes))
                {
                    return Err(Error::new(
                        "invalid_map",
                        format!("{} differs from its bake manifest", label_path.display()),
                    ));
                }
                records[i] = Some(
                    json!({"maps":maps,"resolution":r["resolution"],"statistics":r["statistics"],"reused":true}),
                );
            }
            if records.iter().all(Option::is_some) {
                // Every channel and owner has already passed read_checked.
                validate_layout(s, &path, &manifest, &keys.full)?;
            }
        }
    }
    Ok(records)
}
fn key(scene: &Scene) -> String {
    Keys::new(scene).full
}
fn key_for(scene: &Scene, resources: &[String]) -> String {
    if scene.local_maps {
        return format!(
            "local-2-{:016x}",
            fingerprint(resources.join("-").as_bytes())
        );
    }
    // An unchanged JSON file can still produce a different UV layout,
    // cutter finish or recess after a kernel change.
    let mut layout =
        0xcbf29ce484222325u64 ^ fingerprint(&serde_json::to_vec(&scene.graph.reports).unwrap());
    let triangles = scene.parts.iter().flat_map(|p| &p.mesh.triangles);
    for (face, tri) in scene.uv.parts.iter().flatten().zip(triangles) {
        for x in face
            .uv
            .iter()
            .flat_map(|v| v.to_array())
            .chain(face.tangent.iter().flat_map(|v| v.to_array()))
            .flat_map(|v| v.0.to_le_bytes())
            .chain(tri.feature.to_le_bytes())
            .chain([u8::from(tri.machined)])
        {
            layout = (layout ^ u64::from(x)).wrapping_mul(0x100000001b3);
        }
    }
    format!(
        "{:016x}-{:016x}-{layout:016x}",
        scene.fingerprint,
        kernel_key(0, &crate::bake::compute_source(scene))
    )
}

fn read_checked(records: &Value, path: &Path, name: &str) -> Result<Vec<u8>> {
    let _perf = crate::perf::span("map_read_ns");
    let bytes = fs::read(path).map_err(|e| Error::file(path, e))?;
    if records["maps"][name]["fingerprint"] != format!("{:016x}", fingerprint(&bytes)) {
        return Err(Error::new(
            "invalid_map",
            format!("{} differs from its bake manifest", path.display()),
        ));
    }
    Ok(bytes)
}

fn validate_layout(scene: &Scene, path: &Path, manifest: &Value, key: &str) -> Result<()> {
    if (scene.bake.as_ref().unwrap().precision.is_none() && manifest["bit_depth"] != depth(scene))
        || scene.bake.as_ref().unwrap().precision.is_some() != (manifest["precision_version"] == 1)
        || manifest["key"] != key
        || scene
            .uv
            .sets
            .iter()
            .any(|s| record(manifest, s)["resolution"] != s.size)
    {
        return Err(Error::new(
            "stale_bake",
            format!(
                "{}: model or kernel changed, run bake again",
                path.display()
            ),
        ));
    }
    Ok(())
}
impl Maps {
    // Embedded PNGs have no bake directory. Use the normal decode, linearization,
    // mip generation and texture upload path, with a key over the actual bytes.
    #[cfg(all(test, feature = "hardware-tests"))]
    pub(crate) fn embedded_rgb8(images: Vec<Vec<Vec<u8>>>) -> Self {
        let hash = images.iter().flatten().fold(fingerprint(&[]), |h, png| {
            crate::material::extend_fingerprint(h, png)
        });
        Self {
            bit_depth: 8,
            linear: false,
            rgba: vec![false; images.len()],
            coats: vec![None; images.len()],
            images,
            key: format!("embedded-{hash:016x}"),
            dir: Default::default(),
            records: Value::Null,
        }
    }

    pub fn load(scene: &Scene, dir: &Path) -> Result<Self> {
        let path = dir.join("manifest.json");
        let bytes = fs::read(&path).map_err(|e| Error::file(&path, e))?;
        let manifest = manifest_data(&bytes)?;
        Self::load_manifest(scene, dir, manifest, key(scene))
    }
    fn load_manifest(scene: &Scene, dir: &Path, manifest: Value, key: String) -> Result<Self> {
        validate_layout(scene, &dir.join("manifest.json"), &manifest, &key)?;
        let load = |set: &crate::uv::Set, name: &str| -> Result<Vec<u8>> {
            let row = record(&manifest, set);
            let path = if scene.bake.as_ref().unwrap().precision.is_some() {
                let m = &row["maps"][name];
                let kind: crate::precision::Sample =
                    serde_json::from_value(m["sample"].clone()).map_err(crate::precision::bad)?;
                let hash = m["fingerprint"]
                    .as_str()
                    .filter(|v| v.len() == 16 && v.bytes().all(|c| c.is_ascii_hexdigit()))
                    .ok_or_else(|| crate::precision::bad("invalid fingerprint"))?;
                let file = linear::file(set, name, kind, hash);
                if m["file"] != file || manifest["precision_version"] != 1 {
                    return Err(crate::precision::bad(format!(
                        "invalid map metadata {name}"
                    )));
                }
                let bytes = read_checked(row, &dir.join(file), name)?;
                let n = if NAMES.contains(&name) || name == "clearcoat" {
                    4
                } else {
                    1
                };
                if m["channels"] != n || m["bytes"] != bytes.len() {
                    return Err(crate::precision::bad(format!(
                        "channel count or size mismatch for {name}"
                    )));
                }
                linear::validate(&bytes, kind, set.size, n, name)?;
                return Ok(bytes);
            } else {
                dir.join(set.file(name))
            };
            read_checked(row, &path, name)
        };
        let mut images = Vec::new();
        for (i, set) in scene.uv.sets.iter().enumerate() {
            if scene.bake.as_ref().unwrap().precision.is_some() {
                let row = record(&manifest, set);
                let height = scene.height_atlas(i);
                for name in CHANNELS
                    .iter()
                    .map(|c| c.0)
                    .chain(height.then_some("height_mm"))
                    .chain((scene.alpha_atlas(i) || scene.fiber_atlas(i)).then_some("opacity"))
                {
                    load(set, name)?;
                }
                let owners = &row["statistics"]["owner_map"];
                let hash = owners["fingerprint"]
                    .as_str()
                    .filter(|v| v.len() == 16 && v.bytes().all(|c| c.is_ascii_hexdigit()))
                    .ok_or_else(|| crate::precision::bad("invalid owner fingerprint"))?;
                let file = linear::file(set, "owners", crate::precision::Sample::Unorm8, hash);
                if owners["file"] != file
                    || format!(
                        "{:016x}",
                        fingerprint(&crate::script::read(&dir.join(file))?)
                    ) != hash
                {
                    return Err(crate::precision::bad("owner map mismatch"));
                }
            }
            images.push(
                names(scene, i)
                    .iter()
                    .map(|name| load(set, name))
                    .collect::<Result<_>>()?,
            );
        }
        let coats = scene
            .uv
            .sets
            .iter()
            .enumerate()
            .map(|(k, set)| {
                scene
                    .coat_atlas(k)
                    .then(|| load(set, "clearcoat"))
                    .transpose()
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            bit_depth: depth(scene),
            linear: scene.bake.as_ref().unwrap().precision.is_some(),
            rgba: (0..scene.uv.sets.len())
                .map(|i| scene.fiber_atlas(i) || scene.alpha_atlas(i))
                .collect(),
            coats,
            images,
            key,
            dir: dir.into(),
            records: manifest,
        })
    }

    pub fn copy_obj_maps(&self, dest: &Path, scene: &Scene) -> Result<()> {
        fs::create_dir_all(dest).map_err(|e| Error::file(dest, e))?;
        let same = fs::canonicalize(dest).map_err(|e| Error::file(dest, e))?
            == fs::canonicalize(&self.dir).map_err(|e| Error::file(&self.dir, e))?;
        for (i, set) in scene.uv.sets.iter().enumerate() {
            if self.linear {
                let row = record(&self.records, set);
                for (name, m) in row["maps"].as_object().unwrap() {
                    let file = m["file"]
                        .as_str()
                        .ok_or_else(|| crate::precision::bad("missing map file"))?;
                    if Path::new(file).file_name().and_then(|s| s.to_str()) != Some(file) {
                        return Err(crate::precision::bad("invalid relative texture filename"));
                    }
                    let bytes = read_checked(row, &self.dir.join(file), name)?;
                    if !same {
                        crate::precision::atomic(&dest.join(file), &bytes)?;
                    }
                }
                continue;
            }
            for name in [
                "base_color",
                "normal",
                "ao",
                "roughness",
                "metallic",
                "emissive",
            ] {
                let src = self.dir.join(set.file(name));
                let owned;
                let bytes = if let Some(index) = NAMES.iter().position(|&n| n == name) {
                    &self.images[i][index]
                } else {
                    owned = read_checked(record(&self.records, set), &src, name)?;
                    &owned
                };
                if !same {
                    let path = dest.join(set.file(name));
                    fs::write(&path, bytes).map_err(|e| Error::file(&path, e))?;
                }
            }
        }
        Ok(())
    }

    pub fn decode(&self, atlas: usize, index: usize, size: u32) -> Result<Vec<u8>> {
        if self.linear {
            return linear::quality_bytes(&self.linear_values(atlas, index, size)?, index);
        }
        let err = |e| Error::new("invalid_map", format!("{}: {e}", NAMES[index]));
        let mut decoder = png::Decoder::new(Cursor::new(&self.images[atlas][index]));
        decoder.set_transformations(png::Transformations::ALPHA);
        let mut reader = decoder.read_info().map_err(err)?;
        let info = reader.info();
        let kind = if index == 0 && self.rgba[atlas] {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        };
        if info.width != size
            || info.height != size
            || info.bit_depth != png_depth(self.bit_depth)
            || info.color_type != kind
        {
            return Err(Error::new(
                "invalid_map",
                format!(
                    "{}: expected {size}x{size} {kind:?}{}",
                    NAMES[index], self.bit_depth
                ),
            ));
        }
        let stride = (self.bit_depth / 8) as usize;
        let mut pixels = vec![0; size as usize * size as usize * 4 * stride];
        reader.next_frame(&mut pixels).map_err(err)?;
        // Keep both linear channels independent from graph opacity. The two
        // alpha lanes are unused by the runtime normal and ORM samplers.
        if matches!(index, 1 | 2)
            && let Some(mask) = &self.coats[atlas]
        {
            let mut reader = png::Decoder::new(Cursor::new(mask))
                .read_info()
                .map_err(err)?;
            let mut data = vec![0; size as usize * size as usize * 3 * stride];
            let info = reader.next_frame(&mut data).map_err(err)?;
            if info.width != size
                || info.height != size
                || info.color_type != png::ColorType::Rgb
                || info.bit_depth != png_depth(self.bit_depth)
            {
                return Err(Error::new("invalid_map", "unexpected clearcoat layout"));
            }
            for (px, a) in pixels
                .chunks_exact_mut(4 * stride)
                .zip(data.chunks_exact(3 * stride))
            {
                px[3 * stride..].copy_from_slice(&a[(index - 1) * stride..index * stride]);
            }
        }
        if stride == 2 {
            for b in pixels.as_chunks_mut::<2>().0 {
                *b = u16::from_be_bytes(*b).to_le_bytes();
            }
        }
        Ok(pixels)
    }
}

fn encode(
    bits: u8,
    size: u32,
    channels: png::ColorType,
    srgb: bool,
    data: &[u8],
) -> Result<Vec<u8>> {
    let _perf = crate::perf::span("png_ns");
    let mut bytes = Vec::new();
    let err = |e| Error::new("encode_map", format!("{e}"));
    let mut encoder = png::Encoder::new(&mut bytes, size, size);
    encoder.set_color(channels);
    encoder.set_depth(png_depth(bits));
    // The RGB maps go directly into MGB buffer views. Reduce their size
    // losslessly and keep single-channel QA extractions quick to regenerate.
    encoder.set_compression(if channels == png::ColorType::Rgb {
        png::Compression::Balanced
    } else {
        png::Compression::Fast
    });
    if srgb {
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    let mut writer = encoder.write_header().map_err(err)?;
    writer.write_image_data(data).map_err(err)?;
    writer.finish().map_err(err)?;
    Ok(bytes)
}

fn record<'a>(manifest: &'a Value, set: &crate::uv::Set) -> &'a Value {
    if set.id == "main" {
        manifest
    } else {
        &manifest["atlases"][&set.id]
    }
}

fn audit(scene: &Scene, atlas: usize, coverage: &[u8], maps: &[Vec<u8>]) -> Result<Value> {
    let mut table = Vec::new();
    for (i, p) in scene.uv.parts.iter().enumerate() {
        for (face, uv) in p.iter().enumerate() {
            table.push((i, face, uv.island));
        }
    }
    let mut hits = vec![0usize; table.len()];
    let mut stencil = vec![0usize; scene.parts.len()];
    let mut marks = vec![0usize; scene.parts.len()];
    let mut covered = 0;
    let mut boundary = 0;
    let mut subpixels = 0u64;
    let size = scene.uv.sets[atlas].size as usize;
    let views: Vec<_> = maps
        .iter()
        .map(|m| Samples {
            data: m,
            wide: depth(scene) == 16,
        })
        .collect();
    let mut low = [[u16::MAX; 3]; 6];
    let mut high = [[0u16; 3]; 6];
    let byte = |x: u16| ((u32::from(x) + 128) / 257) as u8;
    for (pixel, &id) in coverage.as_chunks::<4>().0.iter().enumerate() {
        let packed = u32::from_le_bytes(id);
        if packed == 0 {
            continue;
        }
        let samples = (packed >> 28).count_ones();
        subpixels += u64::from(samples);
        boundary += usize::from(samples != 4);
        let f = (packed & 0x0fff_ffff) as usize;
        let (part, face, _) = table[f - 1];
        debug_assert_eq!(scene.parts[part].atlas, atlas);
        let alpha = pixel * 4 + 3;
        let status = byte(views[1].code(alpha));
        if status != 255 {
            let reason = match status {
                0 => "high surface missed inside projection cage",
                32 => "clearcoat or clearcoat_roughness outside [0,1]",
                64 => "thickness ray missed the back surface",
                _ => "invalid projected normal",
            };
            return Err(Error::new(
                "bake_miss",
                format!(
                    "{reason}, face {face}, texel [{},{}]",
                    pixel % size,
                    pixel / size
                ),
            )
            .part(&scene.parts[part].id));
        }
        stencil[part] += usize::from(views[0].code(alpha) > 0);
        marks[part] += usize::from(views[2].code(alpha) > 0);
        covered += 1;
        hits[f - 1] += 1;
        for (k, map) in views.iter().enumerate() {
            for c in 0..3 {
                let value = map.code(4 * pixel + c);
                low[k][c] = value.min(low[k][c]);
                high[k][c] = value.max(high[k][c]);
            }
        }
    }
    let mut by_part = vec![BTreeMap::new(); scene.parts.len()];
    for ((part, _, key), hits) in table.into_iter().zip(hits) {
        *by_part[part].entry(key).or_insert(0usize) += hits;
    }
    let mut parts = BTreeMap::new();
    for (i, p) in scene.parts.iter().enumerate() {
        if p.atlas != atlas {
            continue;
        }
        if p.owner != i {
            parts.insert(&p.id, json!({"shared_with":scene.parts[p.owner].id}));
            continue;
        }
        if let Some((key, _)) = by_part[i].iter().find(|(_, n)| **n == 0) {
            return Err(Error::new(
                "uncovered_island",
                format!("uv0/{key} has no texels at {size}px"),
            )
            .part(&p.id));
        }
        if let Some(d) = &p.decal
            && stencil[i] == 0
        {
            return Err(
                Error::new("decal_miss", format!("{} did not hit the surface", d.id)).part(&p.id),
            );
        }
        if let Some(g) = &p.graduations
            && marks[i] == 0
        {
            return Err(
                Error::new("graduation_miss", format!("{} did not hit the grip", g.id)).part(&p.id),
            );
        }
        let count = by_part[i].values().sum::<usize>();
        parts.insert(
            &p.id,
            json!({"covered_texels":count,"islands":by_part[i].len(),
            "decal_texels":stencil[i],"graduation_texels":marks[i],"high_hits":if p.high.is_some() {count} else {0}}),
        );
    }
    let mut ranges = BTreeMap::new();
    for (k, name) in names(scene, atlas).iter().copied().enumerate() {
        let normalized = crate::sample::unit;
        ranges.insert(name, json!({"min_rgb8":low[k].map(byte),"max_rgb8":high[k].map(byte),
        "min_rgb16":low[k],"max_rgb16":high[k],"min":low[k].map(normalized),"max":high[k].map(normalized)}));
    }
    Ok(
        json!({"covered_texels":covered,"samples_per_texel":4,"boundary_texels":boundary,"covered_samples":subpixels,"coverage":crate::fixed::q(subpixels)/crate::fixed::q(4*size*size),
        "parts":parts,"ranges":ranges}),
    )
}

fn labels(scene: &Scene, coverage: &[u8]) -> Vec<u32> {
    let table: Vec<_> = scene
        .uv
        .parts
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            p.iter()
                .map(move |f| crate::quality_gate::owner(scene, i, f.island))
        })
        .collect();
    coverage
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&pixel| {
            let id = u32::from_le_bytes(pixel) & 0x0fff_ffff;
            if id == 0 { 0 } else { table[id as usize - 1] }
        })
        .collect()
}
pub fn check_readback(
    scene: &Scene,
    atlas: usize,
    coverage: &[u8],
    maps: &[Vec<u8>],
) -> Result<Value> {
    let mut stats = audit(scene, atlas, coverage, maps)?;
    stats["atlas"] = json!(scene.uv.sets[atlas].id);
    let owners = labels(scene, coverage);
    stats["quality"] = crate::quality_gate::texture(scene, atlas, maps, &owners)?;
    Ok(stats)
}
fn network_order(pixels: &[u8]) -> Vec<u8> {
    let mut out = pixels.to_vec();
    let mut remaining = out.as_mut_slice();
    #[cfg(target_arch = "x86_64")]
    if remaining.len() >= 256 && std::arch::is_x86_feature_detected!("avx2") {
        // Each full block is disjoint and valid for an unaligned 32-byte
        // load/store. The shuffle exchanges only bytes within each word.
        let (blocks, tail) = remaining.as_chunks_mut::<32>();
        unsafe { swap_blocks(blocks) }
        remaining = tail;
    }
    for word in remaining.as_chunks_mut::<2>().0 {
        word.swap(0, 1);
    }
    out
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn swap_blocks(blocks: &mut [[u8; 32]]) {
    use std::arch::x86_64::*;
    let mask = _mm256_setr_epi8(
        1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14, 1, 0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10,
        13, 12, 15, 14,
    );
    for block in blocks {
        unsafe {
            let p = block.as_mut_ptr().cast();
            let data = _mm256_loadu_si256(p);
            _mm256_storeu_si256(p, _mm256_shuffle_epi8(data, mask));
        }
    }
}
pub fn write_set(
    scene: &Scene,
    dir: &Path,
    atlas: usize,
    coverage: &[u8],
    maps: &[Vec<u8>],
) -> Result<Value> {
    let mut stats = audit(scene, atlas, coverage, maps)?;
    let bake = scene.bake.as_ref().unwrap();
    stats["ao_radius"] = json!(
        bake.atlas_ao_radius
            .get(&scene.uv.sets[atlas].id)
            .copied()
            .unwrap_or(bake.ao_radius)
    );
    if !scene.graph.code.is_empty() {
        fs::create_dir_all(dir).map_err(|e| Error::file(dir, e))?;
        stats["seams"] =
            crate::graph_audit::seams(scene, atlas, coverage, dir, "gpu_unorm", |k, i| {
                Ok(Samples {
                    data: &maps[k],
                    wide: depth(scene) == 16,
                }
                .at(i)
                    / crate::fixed::q(255))
            })?;
    }
    let set = &scene.uv.sets[atlas];
    fs::create_dir_all(dir).map_err(|e| Error::file(dir, e))?;
    // Keep owner labels separate from the PBR channel set. Zero is padding.
    let owner_file = set.file("owners");
    let bytes = labels(scene, coverage)
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    let data = encode(8, set.size, png::ColorType::Rgba, false, &bytes)?;
    let output = dir.join(&owner_file);
    fs::write(&output, &data).map_err(|e| Error::file(&output, e))?;
    stats["owner_map"] = json!({"file":owner_file,"encoding":"rgba8_le","bytes":data.len(),
        "fingerprint":format!("{:016x}",fingerprint(&data))});
    let mut records = BTreeMap::new();
    let bits = depth(scene);
    let stride = (bits / 8) as usize;
    let mut save = |name: &str, srgb: bool, kind: png::ColorType, pixels: &[u8]| -> Result<()> {
        let be;
        let bytes = if stride == 2 {
            be = network_order(pixels);
            encode(bits, set.size, kind, srgb, &be)?
        } else {
            encode(bits, set.size, kind, srgb, pixels)?
        };
        let path = dir.join(set.file(name));
        fs::write(&path, &bytes).map_err(|e| Error::file(&path, e))?;
        records.insert(
            name.to_owned(),
            json!({"file":set.file(name),"fingerprint":format!("{:016x}",fingerprint(&bytes)),
            "bytes":bytes.len(),"color_space":if srgb {"sRGB"}else{"linear"}}),
        );
        Ok(())
    };
    for (k, name) in names(scene, atlas).iter().copied().enumerate() {
        if k == 0 && (scene.fiber_atlas(atlas) || scene.alpha_atlas(atlas)) {
            save(name, true, png::ColorType::Rgba, &maps[0])?;
            let alpha: Vec<u8> = maps[0]
                .chunks_exact(4 * stride)
                .flat_map(|p| &p[3 * stride..])
                .copied()
                .collect();
            save(
                if scene.fiber_atlas(atlas) {
                    "fiber_alpha"
                } else {
                    "opacity"
                },
                false,
                png::ColorType::Grayscale,
                &alpha,
            )?;
            continue;
        }
        let rgb: Vec<u8> = maps[k]
            .chunks_exact(4 * stride)
            .flat_map(|p| &p[..3 * stride])
            .copied()
            .collect();
        save(name, k == 0 || k == 3, png::ColorType::Rgb, &rgb)?;
    }
    if scene.coat_atlas(atlas) {
        let mut coat = Vec::with_capacity(maps[4].len() / 4 * 3);
        for (g, e) in maps[4]
            .chunks_exact(4 * stride)
            .zip(maps[3].chunks_exact(4 * stride))
        {
            coat.extend_from_slice(&g[3 * stride..]);
            coat.extend_from_slice(&e[3 * stride..]);
            coat.extend_from_slice(&[0u8; 2][..stride]);
        }
        save("clearcoat", false, png::ColorType::Rgb, &coat)?;
    }
    for (name, k, channel) in CHANNELS {
        let mono: Vec<u8> = maps[k]
            .chunks_exact(4 * stride)
            .flat_map(|p| &p[channel * stride..(channel + 1) * stride])
            .copied()
            .collect();
        save(name, false, png::ColorType::Grayscale, &mono)?;
    }
    if !scene.graph.code.is_empty() && stats["seams"]["samples"] != 0 {
        let rgb = names(scene, atlas)[..3]
            .iter()
            .map(|name| crate::sample::encoded(&dir.join(set.file(name))).map(|v| v.2))
            .collect::<Result<Vec<_>>>()?;
        stats["seams"]["reload"] =
            crate::graph_audit::seams(scene, atlas, coverage, dir, "png_reload", |k, i| {
                Ok(crate::fixed::q(rgb[k][i / 4][i % 4]) / crate::fixed::q(65535))
            })?;
    }
    Ok(json!({"resolution":set.size,"maps":records,"statistics":stats}))
}

pub fn publish(
    scene: &Scene,
    dir: &Path,
    adapter: Value,
    sets: Vec<Value>,
    keys: &Keys,
) -> Result<Value> {
    let mut manifest = json!({"bit_depth":depth(scene),"key":keys.full,"settings":scene.bake,"adapter":adapter,"atlas_count":sets.len()});
    if !scene.pose.values.is_empty() {
        manifest["params"] = json!(scene.pose.values);
    }
    if scene.local_maps {
        let mut reuse = Vec::new();
        for ((set, key), r) in scene.uv.sets.iter().zip(&keys.resources).zip(&sets) {
            manifest["resources"][&set.id] = json!(key);
            if r["reused"] == true {
                reuse.push(&set.id)
            }
        }
        manifest["reused_atlases"] = json!(reuse);
    }
    if scene.bake.as_ref().unwrap().precision.is_some() {
        manifest["reused_atlases"] = json!(
            scene
                .uv
                .sets
                .iter()
                .zip(&sets)
                .filter(|(_, r)| r["reused"] == true)
                .map(|(set, _)| &set.id)
                .collect::<Vec<_>>()
        );
    }
    let mut total = 0u64;
    for (set, mut output) in scene.uv.sets.iter().zip(sets) {
        total += output["statistics"]["covered_texels"].as_u64().unwrap();
        if set.id == "main" {
            for field in ["resolution", "maps", "statistics"] {
                manifest[field] = output[field].take();
            }
        } else {
            manifest["atlases"][&set.id] = output;
        }
    }
    manifest["covered_texels"] = json!(total);
    let path = dir.join("manifest.json");
    if scene.bake.as_ref().unwrap().precision.is_some() {
        manifest.as_object_mut().unwrap().remove("bit_depth");
        manifest["settings"]
            .as_object_mut()
            .unwrap()
            .remove("bit_depth");
        manifest["precision_version"] = json!(1);
        manifest["source_images"] = json!(scene.graph.reports);
        manifest["working_space"] = json!({"name":"linear_srgb","primaries_xy_1e5":[[64000,33000],[30000,60000],[15000,6000]],"white_xy_1e5":[31270,32900],"acescg_to_linear_srgb_1e8":crate::precision::AP1_TO_SRGB});
        manifest["packing"] = json!({"base_color":["red","green","blue","opacity"],"orm":["ao","roughness","metallic","one"],"geometry":["curvature","thickness","gradient","one"],"clearcoat":["factor","roughness","zero","one"],"normal":"tangent_xyz_01","height_mm":"R"});
    }
    crate::precision::atomic(&path, &crate::storage::project_bytes(manifest.clone())?)?;
    Ok(manifest)
}

#[test]
fn perf_word_order_tail() {
    let data: Vec<_> = (0..2050).map(|i| i as u8).collect();
    for n in (0..=2048).step_by(2) {
        let slice = &data[1..1 + n];
        let expected: Vec<_> = slice
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[1], p[0]])
            .collect();
        assert_eq!(network_order(slice), expected);
    }
}
