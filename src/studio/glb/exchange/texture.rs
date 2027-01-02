use super::*;
use crate::texel::UNIT;
use Sample::*;
mod basis;
mod bptc;
mod etc1s;
mod gpu_file;
mod raster;
#[derive(Deserialize, Clone)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Operation {
    FlipNormalY,
    Channel {
        index: usize,
    },
    PackOrm {
        roughness: PathBuf,
        metallic: PathBuf,
    },
    SrgbToLinear,
    LinearToSrgb,
    Mipmaps,
}
fn dimensions(w: u32, h: u32) -> Result<usize> {
    let count = u64::from(w) * u64::from(h);
    if count == 0 || count > 16777216 {
        return Err(unsupported(format!("image dimensions {w}x{h}")));
    }
    Ok(count as usize)
}
pub(super) fn decode_image(b: &[u8]) -> Result<Image> {
    if b.starts_with(b"\xabKTX") {
        let mut levels = gpu_file::read_images("ktx2", b)?;
        return Ok(levels.swap_remove(0));
    }
    let (w, h, n, data) = if b.starts_with(&[255, 216]) {
        use zune_jpeg::{JpegDecoder, zune_core::bytestream::ZCursor};
        let mut decoder = JpegDecoder::new(ZCursor::new(b));
        decoder.decode_headers().map_err(error)?;
        let info = decoder.info().unwrap();
        let (w, h) = (u32::from(info.width), u32::from(info.height));
        dimensions(w, h)?;
        let pixels = decoder.decode().map_err(error)?;
        let n = if pixels.len() == (w * h) as usize {
            1
        } else {
            3
        };
        (w, h, n, pixels)
    } else if b.starts_with(b"RIFF") {
        let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).map_err(error)?;
        if d.is_animated() {
            return Err(unsupported("animated WebP"));
        }
        let (w, h) = d.dimensions();
        let n = if d.has_alpha() { 4 } else { 3 };
        let mut data = vec![0; dimensions(w, h)? * n];
        d.read_image(&mut data).map_err(error)?;
        (w, h, n, data)
    } else {
        return Image::decode(b);
    };
    if data.len() != dimensions(w, h)? * n {
        return Err(error("unexpected image channel count"));
    }
    let pixels = data
        .chunks_exact(n)
        .map(|p| {
            [
                p[0] as u32,
                p.get(1).copied().unwrap_or(0) as u32,
                p.get(2).copied().unwrap_or(0) as u32,
                p.get(3).copied().unwrap_or(255) as u32,
            ]
        })
        .collect();
    Ok(Image {
        w,
        h,
        n,
        kind: Unorm8,
        origin: [0; 2],
        pixels,
    })
}
pub(super) fn load_image(path: &Path, inputs: &mut Inputs) -> Result<Vec<Image>> {
    let f = ext(path)?;
    if !TEXTURES.contains(&f) {
        return Err(unsupported(format!("texture input .{f}")));
    }
    let input = crate::perf::span("exchange_texture_input_ns");
    let b = inputs.read(path)?;
    drop(input);
    let _decode = crate::perf::span("exchange_texture_decode_ns");
    Ok(vec![match f {
        "png" | "jpg" | "jpeg" | "webp" | "exr" => {
            let ok = match f {
                "exr" => b.starts_with(&crate::texel::MAGIC),
                "jpg" | "jpeg" => scene::mime(&b)? == "image/jpeg",
                "webp" => scene::mime(&b)? == "image/webp",
                _ => scene::mime(&b)? == "image/png",
            };
            if !ok {
                return Err(error(format!("image encoding mismatch for .{f}")));
            }
            decode_image(&b)?
        }
        "bmp" | "tga" | "tif" | "tiff" | "hdr" => raster::read_image(f, &b)?,
        "dds" | "ktx2" => return gpu_file::read_images(f, &b),
        "basis" => return basis::read_images(&b),
        _ => return Err(unsupported(format!("texture input .{f}"))),
    }])
}
fn single(p: &Path, inputs: &mut Inputs) -> Result<Image> {
    let mut levels = load_image(p, inputs)?;
    if levels.len() != 1 {
        return Err(unsupported("packing multiple mip levels"));
    }
    Ok(levels.pop().unwrap())
}
pub(super) fn pack(paths: &[Option<PathBuf>; 3], inputs: &mut Inputs) -> Result<Image> {
    let mut out: Option<Image> = None;
    for (c, path) in paths.iter().enumerate() {
        let Some(path) = path else { continue };
        let img = single(path, inputs)?;
        let dst = out.get_or_insert_with(|| Image {
            w: img.w,
            h: img.h,
            n: 3,
            kind: img.kind,
            origin: img.origin,
            pixels: vec![[img.kind.one(); 4]; img.pixels.len()],
        });
        if (dst.w, dst.h, dst.kind, dst.origin) != (img.w, img.h, img.kind, img.origin) {
            return Err(error("ORM shape, origin or sample mismatch"));
        }
        for (a, p) in dst.pixels.iter_mut().zip(img.pixels) {
            a[c] = p[0]
        }
    }
    out.ok_or_else(|| error("no ORM inputs"))
}
pub(super) fn channel(img: &mut Image, c: usize) -> Result<()> {
    if c >= img.n {
        return Err(error(format!("missing channel {c}")));
    }
    for p in &mut img.pixels {
        *p = [p[c], 0, 0, img.kind.one()]
    }
    img.n = 1;
    Ok(())
}
fn flip(img: &mut Image) -> Result<()> {
    if img.n < 2 {
        return Err(error("normal map needs green"));
    }
    let k = img.kind;
    for p in &mut img.pixels {
        p[1] = if matches!(k, Unorm8 | Unorm16) {
            k.one() - p[1]
        } else {
            let x = k.fixed(p[1]).ok_or_else(|| error("normal range"))?;
            if !(0..=UNIT).contains(&x) {
                return Err(error("expected biased normal"));
            }
            k.encode(UNIT - x).ok_or_else(|| error("normal encoding"))?
        }
    }
    Ok(())
}
pub(super) fn gamma(img: &mut Image, linear: bool) -> Result<()> {
    if !matches!(img.kind, Unorm8 | Unorm16) || img.n < 3 {
        return Err(unsupported("color transfer requires UNORM RGB(A)"));
    }
    let max = img.kind.one();
    let mut lut = vec![None; max as usize + 1];
    for p in &mut img.pixels {
        for c in &mut p[..3] {
            *c = *lut[*c as usize].get_or_insert_with(|| {
                let code = (*c * (65535 / max)) as u16;
                let x = if linear {
                    crate::sample::linear(code)
                } else {
                    crate::sample::encode_srgb(crate::sample::unit(code))
                };
                (x * num(max)).round().int() as u32
            })
        }
    }
    Ok(())
}
pub(super) fn quantize(img: &mut Image, k: Sample) -> Result<u64> {
    if img.kind == k {
        return Ok(0);
    }
    let mut worst = 0;
    for (i, p) in img.pixels.iter_mut().enumerate() {
        for x in &mut p[..img.n] {
            let v = img
                .kind
                .fixed(*x)
                .ok_or_else(|| error(format!("Q31.32 range pixel {i}")))?;
            if img.kind == Float32 && img.kind.encode(v) != Some(*x) && *x != 1 << 31 {
                return Err(error(format!("inexact Q31.32 source pixel {i}")));
            }
            *x = k
                .encode(v)
                .ok_or_else(|| error(format!("{k:?} range pixel {i}")))?;
            let back = k.fixed(*x).ok_or_else(|| error("texture readback range"))?;
            worst = worst.max(back.abs_diff(v));
        }
        if img.n != 4 {
            p[3] = k.one()
        }
    }
    img.kind = k;
    Ok(worst)
}
fn mip(img: &Image) -> Result<Image> {
    if img.w > 65535 || img.h > 65535 {
        return Err(unsupported("mipmap axis exceeds 65535"));
    }
    let (w, h) = ((img.w / 2).max(1), (img.h / 2).max(1));
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0i128; 4];
            let mut count = 0;
            for j in y * img.h / h..(y + 1) * img.h / h {
                for i in x * img.w / w..(x + 1) * img.w / w {
                    let p = img.pixels[(j * img.w + i) as usize];
                    for c in 0..img.n {
                        sum[c] += i128::from(
                            img.kind
                                .fixed(p[c])
                                .ok_or_else(|| error("mipmap Q31.32 range"))?,
                        )
                    }
                    count += 1;
                }
            }
            let mut px = [0, 0, 0, img.kind.one()];
            for c in 0..img.n {
                px[c] = img
                    .kind
                    .encode((sum[c] / count) as i64)
                    .ok_or_else(|| error("mipmap sample range"))?
            }
            pixels.push(px)
        }
    }
    Ok(Image {
        w,
        h,
        kind: img.kind,
        n: img.n,
        origin: [0; 2],
        pixels,
    })
}
fn encode(img: &Image, f: &str, srgb: bool) -> Result<Vec<u8>> {
    if f == img.kind.ext() {
        return img.encode(if srgb {
            "srgb"
        } else if img.n == 1 {
            "data"
        } else {
            "linear_srgb"
        });
    }
    if matches!(f, "bmp" | "tga" | "hdr" | "tif" | "tiff") {
        return raster::write_image(f, img);
    }
    if img.kind != Unorm8 {
        return Err(unsupported(format!("{f} with {:?}", img.kind)));
    }
    let data = img
        .pixels
        .iter()
        .flat_map(|p| p[..img.n].iter().map(|&x| x as u8))
        .collect::<Vec<_>>();
    let mut b = vec![];
    match f {
        "jpg" | "jpeg" if matches!(img.n, 1 | 3) => {
            jpeg_encoder::Encoder::new(&mut b, 95)
                .encode(
                    &data,
                    img.w.try_into().map_err(error)?,
                    img.h.try_into().map_err(error)?,
                    if img.n == 1 {
                        jpeg_encoder::ColorType::Luma
                    } else {
                        jpeg_encoder::ColorType::Rgb
                    },
                )
                .map_err(error)?;
        }
        "webp" => {
            use image_webp::ColorType;
            image_webp::WebPEncoder::new(&mut b)
                .encode(
                    &data,
                    img.w,
                    img.h,
                    match img.n {
                        1 => ColorType::L8,
                        3 => ColorType::Rgb8,
                        _ => ColorType::Rgba8,
                    },
                )
                .map_err(error)?
        }
        _ => return Err(unsupported(format!("output .{f} for {} channels", img.n))),
    }
    Ok(b)
}
pub(super) fn convert(job: &Job, inputs: &mut Inputs) -> Result<Package> {
    if job.input.is_dir() {
        return discover(job, inputs);
    }
    let mut p = Package::new(&job.output);
    let f = ext(&job.output)?;
    if !TEXTURES.contains(&f) {
        return Err(unsupported(format!("texture output .{f}")));
    }
    let (mut images, ops) = if let [
        Operation::PackOrm {
            roughness,
            metallic,
        },
        ops @ ..,
    ] = job.operations.as_slice()
    {
        let image = pack(
            &[
                Some(job.input.clone()),
                Some(roughness.clone()),
                Some(metallic.clone()),
            ],
            inputs,
        )?;
        p.loss("channels", "ORM uses the first channel from each input");
        (vec![image], ops)
    } else {
        (load_image(&job.input, inputs)?, job.operations.as_slice())
    };
    let mut srgb = false;
    p.report["source_sample"] = json!(images[0].kind);
    p.loss(
        "metadata",
        "pixel exchange only; metadata, profiles and original compression not retained",
    );
    for op in ops {
        match op {
            Operation::PackOrm { .. } => return Err(error("pack_orm must be first")),
            Operation::Mipmaps => {
                if images.len() != 1 {
                    return Err(error("mips already present"));
                }
                while images.last().is_some_and(|x| x.w > 1 || x.h > 1) {
                    images.push(mip(images.last().unwrap())?)
                }
                p.loss(
                    "mipmaps",
                    "mips use a box average in the supplied numeric space",
                )
            }
            _ => {
                for img in &mut images {
                    match op {
                        Operation::Channel { index } => {
                            channel(img, *index)?;
                            p.loss("channels", format!("kept only channel {index}"))
                        }
                        Operation::FlipNormalY => flip(img)?,
                        Operation::SrgbToLinear | Operation::LinearToSrgb => {
                            srgb = matches!(op, Operation::LinearToSrgb);
                            gamma(img, !srgb)?;
                            p.loss("color_transfer", "color transfer rounded to UNORM")
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
    if let Some(kind) = job.sample {
        let mut worst = 0;
        for image in &mut images {
            worst = worst.max(quantize(image, kind)?)
        }
        p.report["max_error_q32"] = json!(worst);
        if worst != 0 {
            p.loss("sample", "sample quantization")
        }
    }
    let img = &images[0];
    p.report["sample"] = json!(img.kind);
    p.report["channels"] = json!(img.n);
    p.report["levels"] = json!(images.iter().map(|v| [v.w, v.h]).collect::<Vec<_>>());
    if f != "exr" && img.origin != [0, 0] {
        p.loss("origin", "EXR origin omitted")
    }
    let encoding = crate::perf::span("exchange_texture_encode_ns");
    let out = if matches!(f, "dds" | "ktx2" | "basis") {
        if job.compression.as_deref() == Some("bc5") {
            p.loss("channels", "BC5 stores RG only, blue is omitted")
        }
        if f != "basis" && img.n == 3 && job.compression.is_none() {
            p.report["channel_expansion"] = json!("RGB to opaque RGBA")
        }
        let codec = job
            .compression
            .as_deref()
            .or((f == "basis").then_some("uastc"));
        if let Some(c) = codec {
            p.report["compression"] = json!(c);
            if !matches!(c, "zstd" | "zlib") {
                p.loss("compression", format!("{c} block quantization"))
            }
        }
        gpu_file::write_images(f, &images, codec, srgb)?
    } else if f == "exr"
        && images.len() == 1
        && matches!(img.kind, Float16 | Float32)
        && let Some(codec) = job.compression.as_deref()
    {
        let mode = match codec {
            "rle" => 1,
            "zips" => 2,
            "zip" => 3,
            _ => return Err(unsupported("EXR compression requires rle, zips or zip")),
        };
        p.report["compression"] = json!(codec);
        crate::texel::exr::write(img, if img.n == 1 { "data" } else { "linear_srgb" }, mode)?
    } else {
        if job.compression.is_some() || images.len() != 1 {
            return Err(unsupported(
                "mip chains require DDS, KTX2 or Basis; check compression and output sample type",
            ));
        }
        if matches!(f, "jpg" | "jpeg" | "hdr") {
            p.loss("compression", format!("{f} lossy encoding"))
        }
        encode(img, f, srgb)?
    };
    drop(encoding);
    p.report["precision"] = json!({"domain":"sample conversion Q31.32","max_error_q32":p.report["max_error_q32"],
        "includes_compression":false});
    p.report["attributes"] =
        json!({"preserved":["base_dimensions"],"output_channels":img.n,"levels":images.len()});
    Ok(p.finish(&job.output, out))
}

fn discover(job: &Job, inputs: &mut Inputs) -> Result<Package> {
    if ext(&job.output)? != "json"
        || job.sample.is_some()
        || !job.operations.is_empty()
        || job.compression.is_some()
    {
        return Err(error(
            "directory discovery expects a JSON output without pixel options",
        ));
    }
    let mut sets = BTreeMap::<(String, u32), BTreeMap<String, PathBuf>>::new();
    let mut skipped = vec![];
    for entry in std::fs::read_dir(&job.input).map_err(error)? {
        let p = entry.map_err(error)?.path();
        if !ext(&p).is_ok_and(|f| TEXTURES.contains(&f)) || !p.is_file() {
            skipped.push(p);
            continue;
        }
        let name = p
            .file_stem()
            .unwrap()
            .to_str()
            .ok_or_else(|| error("filename"))?
            .to_ascii_lowercase();
        let (stem, tile) = match name.rsplit_once('.') {
            Some((s, n)) if n.len() == 4 && n.bytes().all(|x| x.is_ascii_digit()) => {
                let t = n.parse::<u32>().map_err(error)?;
                if t < 1001 {
                    return Err(error("invalid UDIM"));
                }
                (s, t)
            }
            _ => (name.as_str(), 0),
        };
        let Some((base, key)) = [
            "base_color",
            "basecolor",
            "albedo",
            "normal",
            "ao",
            "metallic",
            "roughness",
            "orm",
            "emissive",
            "opacity",
            "height",
            "clearcoat",
            "anisotropy",
            "transmission",
        ]
        .iter()
        .find_map(|&k| {
            stem.strip_suffix(k)
                .and_then(|x| x.strip_suffix(['_', '.', '-']))
                .map(|s| (s, k))
        }) else {
            skipped.push(p);
            continue;
        };
        let key = match key {
            "albedo" | "basecolor" => "base_color",
            _ => key,
        };
        if sets
            .entry((base.to_owned(), tile))
            .or_default()
            .insert(key.into(), p)
            .is_some()
        {
            return Err(error(format!("duplicate {base}.{tile}.{key}")));
        }
    }
    if sets.is_empty() {
        return Err(error("no named texture set"));
    }
    let mut pkg = Package::new(&job.output);
    let mut records = vec![];
    for ((name, tile), maps) in sets {
        let mut record = json!({"name":name,"udim":if tile==0{None}else{Some(tile)},"maps":maps});
        let components = ["ao", "roughness", "metallic"];
        let combine = !maps.contains_key("orm") && components.iter().all(|&k| maps.contains_key(k));
        for (k, path) in &maps {
            if !combine || !components.contains(&k.as_str()) {
                load_image(path, inputs)?;
            }
        }
        if combine {
            let image = pack(&components.map(|k| maps.get(k).cloned()), inputs)?;
            let file =
                job.output
                    .with_extension(format!("{}.orm.{}", records.len(), image.kind.ext()));
            pkg.files.push((file.clone(), image.encode("orm")?));
            record["maps"]["orm"] = json!(file);
            pkg.loss("channels", format!("{name} ORM packed from red channels"))
        }
        records.push(record)
    }
    skipped.sort();
    pkg.report["skipped"] = json!(skipped);
    pkg.report["sets"] = json!(records.len());
    let data=serde_json::to_vec_pretty(&json!({"sets":records,"space":{"base_color":"sRGB","emissive":"sRGB","others":"data"},"orm":["ao","roughness","metallic"]})).map_err(error)?;
    Ok(pkg.finish(&job.output, data))
}
// A preset provides separate renderer bindings. The glTF itself always keeps
// its specified channel order, coordinate system and +Y normal convention.
pub(super) fn preset(pkg: &mut Package, name: &str, path: &Path, src: &Source) -> Result<()> {
    if src.doc["asset"].get("textureContract").is_some() {
        return Err(unsupported(
            "preset requires standard images; convert linear MGB to GLB first",
        ));
    }
    let (model, dx, scale, layout) = match name {
        "blender" => ("Principled BSDF", false, 1, "split"),
        "maya" => ("standardSurface", false, 100, "split"),
        "3ds_max" => ("Physical Material", true, 100, "split"),
        "substance_painter" => ("PBR metallic roughness", true, 1, "split"),
        "unity" => ("HDRP Lit", false, 1, "mask"),
        "unreal_engine" => ("Default Lit", true, 100, "orm"),
        "godot" => ("ORMMaterial3D", false, 1, "orm"),
        "three_js" => ("MeshStandardMaterial", false, 1, "split"),
        _ => return Err(unsupported(format!("preset {name}"))),
    };
    let mut bindings = vec![];
    let mut cache = BTreeMap::<(usize, String), PathBuf>::new();
    for mat in list(&src.doc, "materials")? {
        let p = &mat["pbrMetallicRoughness"];
        let mut out = json!({"material":mat,"maps":{}});
        let mr = &p["metallicRoughnessTexture"];
        let occ = &mat["occlusionTexture"];
        for (binding, role) in [
            (&p["baseColorTexture"], "base_color"),
            (&mat["normalTexture"], "normal"),
            (mr, "metallic_roughness"),
            (occ, "ao"),
            (&mat["emissiveTexture"], "emissive"),
        ] {
            if binding.is_null() {
                continue;
            }
            let idx = field(binding, "index")?;
            let primary = match role {
                "metallic_roughness" if layout == "split" => "metallic".to_owned(),
                "metallic_roughness" => format!(
                    "{}_{}",
                    layout,
                    occ.get("index")
                        .map_or_else(|| "none".to_owned(), ToString::to_string)
                ),
                _ => role.to_owned(),
            };
            if cache.contains_key(&(idx, primary.clone())) {
                let mut roles = vec![primary.as_str()];
                if primary == "metallic" {
                    roles.push("roughness")
                }
                for key in roles {
                    let file = &cache[&(idx, key.into())];
                    out["maps"][key] = json!({"file":file.file_name().unwrap().to_str(),"space":if matches!(key,"base_color"|"emissive"){"sRGB"}else{"data"}});
                }
                continue;
            }
            let data = static_mesh::map_bytes(src, binding)?;
            let mut save = |key: &str, b: Vec<u8>, suffix: &str| -> Result<()> {
                let file = path.with_extension(format!("{name}.{idx}.{key}.{suffix}"));
                if cache.insert((idx, key.into()), file.clone()).is_none() {
                    pkg.files.push((file.clone(), b))
                }
                out["maps"][key] = json!({"file":file.file_name().unwrap().to_str(),"space":if matches!(key,"base_color"|"emissive"){"sRGB"}else{"data"}});
                Ok(())
            };
            match role {
                "normal" if dx => {
                    let mut img = decode_image(data)?;
                    flip(&mut img)?;
                    save(role, img.encode("normal")?, "png")?
                }
                "metallic_roughness" if layout == "split" => {
                    for (k, c) in [("metallic", 2), ("roughness", 1)] {
                        let mut img = decode_image(data)?;
                        channel(&mut img, c)?;
                        save(k, img.encode("data")?, "png")?
                    }
                }
                "metallic_roughness" => {
                    let mut img = decode_image(data)?;
                    if img.n < 3 {
                        return Err(error("expected RGB metallic roughness"));
                    }
                    let ao = if occ.is_null() || occ["index"] == idx {
                        None
                    } else {
                        Some(decode_image(static_mesh::map_bytes(src, occ)?)?)
                    };
                    if ao
                        .as_ref()
                        .is_some_and(|v| (v.w, v.h, v.kind) != (img.w, img.h, img.kind))
                    {
                        return Err(unsupported(
                            "preset requires matching AO and MR sizes and samples",
                        ));
                    }
                    let one = img.kind.one();
                    for (i, p) in img.pixels.iter_mut().enumerate() {
                        let a = if occ.is_null() {
                            one
                        } else if let Some(a) = &ao {
                            a.pixels[i][0]
                        } else {
                            p[0]
                        };
                        *p = if layout == "mask" {
                            [p[2], a, one, one - p[1]]
                        } else {
                            [a, p[1], p[2], one]
                        }
                    }
                    img.n = if layout == "mask" { 4 } else { 3 };
                    save(&primary, img.encode("data")?, "png")?
                }
                "ao" if layout != "split" && !mr.is_null() => {}
                "ao" => {
                    let mut img = decode_image(data)?;
                    channel(&mut img, 0)?;
                    save(role, img.encode("data")?, "png")?
                }
                _ if data.starts_with(b"\xabKTX") => {
                    let img = decode_image(data)?;
                    save(
                        role,
                        img.encode(if role == "normal" { "normal" } else { "srgb" })?,
                        "png",
                    )?;
                }
                _ => save(
                    role,
                    data.to_vec(),
                    match scene::mime(data)? {
                        "image/png" => "png",
                        "image/jpeg" => "jpg",
                        "image/webp" => "webp",
                        _ => "ktx2",
                    },
                )?,
            }
        }
        bindings.push(out)
    }
    let manifest = json!({"target":name,"shader":model,"units_per_metre":scale,"normal_y":if dx{"negative"}else{"positive"},"layout":layout,"mask":["metallic","ao","one","smoothness"],"orm":["ao","roughness","metallic"],"bindings":bindings});
    let file = path.with_extension(format!("{name}.json"));
    pkg.report["preset"] = json!({"target":name,"material_bindings":file});
    pkg.files
        .push((file, serde_json::to_vec_pretty(&manifest).map_err(error)?));
    Ok(())
}
