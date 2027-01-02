//! Single-pass draw estimates over all mesh nodes, with shared resident resources.
use super::*;
mod strataweave;

pub(super) fn strataweave(src: &Source, meta: &Value) -> Result<Value> {
    strataweave::report(src, meta)
}

#[derive(Default, Serialize)]
struct Metrics {
    triangles: u64,
    vertices: u64,
    unique_triangles: u64,
    unique_vertices: u64,
    submeshes: usize,
    material_slots: usize,
    textures: usize,
    max_texture_width: u32,
    max_texture_height: u32,
    max_texture_dimension: u32,
    gpu_bytes: u64,
    bones: usize,
    max_influences_per_vertex: usize,
    morph_targets: usize,
    instances: u64,
    draw_calls: u64,
}

// Keep discovery and validation tied to the serialized counters. Unlike a
// platform preset, omitted limits never restrict their corresponding metrics.
pub(super) fn schema() -> Value {
    let mut properties = json!(Metrics::default());
    for limit in properties.as_object_mut().unwrap().values_mut() {
        *limit = json!({"type":"integer","minimum":0,"maximum":u64::MAX});
    }
    let mut schema = json!({"type":"object","additionalProperties":false});
    schema["properties"] = properties;
    schema
}

#[derive(Default, Serialize)]
struct Gpu {
    vertex_bytes: u64,
    index_bytes: u64,
    transform_bytes: u64,
    joint_palette_bytes: u64,
    morph_weight_bytes: u64,
    texture_bytes: u64,
}

#[derive(Clone, Default)]
struct MeshUse {
    nodes: u64,
    instances: u64,
    // Every active joint index must fit even the smallest palette bound to this mesh.
    smallest_skin: Option<(usize, usize)>,
}

fn accumulate(total: &mut u64, count: u64, scale: u64) -> Result<()> {
    *total = count
        .checked_mul(scale)
        .and_then(|n| total.checked_add(n))
        .ok_or_else(|| unsupported("runtime budget exceeds 64-bit counters"))?;
    Ok(())
}

fn mesh_uses(
    src: &Source,
    metrics: &mut Metrics,
    gpu: &mut Gpu,
    attributes: &mut BTreeSet<usize>,
) -> Result<Vec<MeshUse>> {
    let doc = &src.doc;
    let mut meshes = vec![MeshUse::default(); array(&doc["meshes"])?.len()];
    let mut skins = BTreeSet::new();
    let mut bones = BTreeSet::new();
    for (id, node) in array(&doc["nodes"])?.iter().enumerate() {
        let instancing = node["extensions"].get("EXT_mesh_gpu_instancing");
        let Some(mesh) = node.get("mesh") else {
            if instancing.is_some() || node.get("skin").is_some() {
                return Err(error(format!("node {id}: skin or instancing without mesh")));
            }
            continue;
        };
        let usage = &mut meshes[number(mesh, "mesh")?];
        let mut count = 1;
        if let Some(ext) = instancing {
            // scene::validate established a common, positive row count. We budget
            // one composed matrix rather than both the original TRS and the matrix.
            for (name, value) in ext["attributes"].as_object().unwrap() {
                let accessor = number(value, name)?;
                count = field(&doc["accessors"][accessor], "count")? as u64;
                if name.starts_with('_') {
                    attributes.insert(accessor);
                }
            }
        }
        usage.nodes += 1;
        usage.instances += count;
        metrics.instances += count;
        if let Some(skin) = node.get("skin") {
            let skin = number(skin, "skin")?;
            let joints = array(&doc["skins"][skin]["joints"])?;
            let binding = (joints.len(), skin);
            usage.smallest_skin = Some(usage.smallest_skin.map_or(binding, |s| s.min(binding)));
            if skins.insert(skin) {
                gpu.joint_palette_bytes += 64 * joints.len() as u64;
                for joint in joints {
                    bones.insert(number(joint, "joint")?);
                }
            }
        }
    }
    metrics.bones = bones.len();
    accumulate(&mut gpu.transform_bytes, metrics.instances, 64)?;
    Ok(meshes)
}

// Material splits often reuse the same full set of skin streams. Its value
// range depends on the palette length, not the material or the joint names.
type InfluenceCache = BTreeMap<(Option<usize>, Vec<usize>), usize>;

fn max_influences(
    src: &Source,
    attributes: &Value,
    vertices: usize,
    skin: Option<(usize, usize)>,
    cache: &mut InfluenceCache,
) -> Result<usize> {
    let mut streams = BTreeMap::new();
    for (name, index) in attributes.as_object().unwrap() {
        if name.starts_with("JOINTS_") || name.starts_with("WEIGHTS_") {
            streams.insert(
                format!("/attributes/{name}"),
                src.stream(number(index, name)?)?,
            );
        }
    }
    if streams.is_empty() {
        return match skin {
            Some((_, id)) => Err(error(format!("skin {id}: missing JOINTS/WEIGHTS"))),
            None => Ok(0),
        };
    }
    let sets = stream::skin_sets(&streams)?;
    let key = (
        skin.map(|(len, _)| len),
        streams.values().map(|s| s.id).collect(),
    );
    let entry = match cache.entry(key) {
        std::collections::btree_map::Entry::Occupied(entry) => return Ok(*entry.get()),
        std::collections::btree_map::Entry::Vacant(entry) => entry,
    };
    let mut active = Vec::with_capacity(sets.len() * 4);
    let mut maximum = 0;
    for vertex in 0..vertices {
        stream::influences(&sets, &[], None, vertex, &mut active)?;
        active.sort_unstable_by_key(|&(joint, _)| joint);
        if active.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(error(format!("vertex {vertex}: repeated nonzero joint")));
        }
        if let Some((len, id)) = skin
            && let Some(&(joint, _)) = active.last()
            && joint >= len
        {
            return Err(error(format!(
                "vertex {vertex}: joint {joint} outside skin {id}"
            )));
        }
        maximum = maximum.max(active.len());
    }
    entry.insert(maximum);
    Ok(maximum)
}

fn triangles(p: &Value, count: usize) -> Result<u64> {
    let mode = p.get("mode").map_or(Ok(4), |v| number(v, "mode"))?;
    Ok(match mode {
        0 => 0,
        1 if count.is_multiple_of(2) => 0,
        2 | 3 if count >= 2 => 0,
        4 => count / 3, // divisibility checked by scene::validate
        5 | 6 if count >= 3 => count - 2,
        _ => {
            return Err(error(format!(
                "incomplete primitive mode {mode} with {count} elements"
            )));
        }
    } as u64)
}

fn geometry(src: &Source, metrics: &mut Metrics, gpu: &mut Gpu) -> Result<()> {
    let mut attributes = BTreeSet::new();
    let mut positions = BTreeSet::new();
    let mut indices = BTreeSet::new();
    let mut influence_cache = InfluenceCache::new();
    let uses = mesh_uses(src, metrics, gpu, &mut attributes)?;
    for (mesh, usage) in uses.iter().enumerate().filter(|(_, u)| u.nodes != 0) {
        let primitives = array(&src.doc["meshes"][mesh]["primitives"])?;
        let morphs = list(&primitives[0], "targets")?.len();
        metrics.morph_targets += morphs;
        metrics.submeshes += primitives.len();
        accumulate(
            &mut metrics.draw_calls,
            primitives.len() as u64,
            usage.nodes,
        )?;
        accumulate(&mut gpu.morph_weight_bytes, 4 * morphs as u64, usage.nodes)?;
        for (id, p) in primitives.iter().enumerate() {
            let targets = list(p, "targets")?;
            for map in std::iter::once(&p["attributes"]).chain(targets) {
                for accessor in map.as_object().unwrap().values() {
                    attributes.insert(number(accessor, "attribute")?);
                }
            }
            let position = field(&p["attributes"], "POSITION")?;
            let vertices = field(&src.doc["accessors"][position], "count")?;
            if positions.insert(position) {
                metrics.unique_vertices += vertices as u64;
            }
            let elements = if let Some(v) = p.get("indices") {
                let index = number(v, "indices")?;
                indices.insert(index);
                field(&src.doc["accessors"][index], "count")?
            } else {
                vertices
            };
            let faces = triangles(p, elements)?;
            metrics.unique_triangles += faces;
            accumulate(&mut metrics.triangles, faces, usage.instances)?;
            accumulate(&mut metrics.vertices, vertices as u64, usage.instances)?;
            let influences = max_influences(
                src,
                &p["attributes"],
                vertices,
                usage.smallest_skin,
                &mut influence_cache,
            )
            .map_err(|mut e| {
                e.message = format!("mesh {mesh} primitive {id}: {}", e.message);
                e
            })?;
            metrics.max_influences_per_vertex = metrics.max_influences_per_vertex.max(influences);
        }
    }
    // Estimate the repacked runtime streams, not the much wider MGB backing store.
    for id in attributes {
        let s = src.stream(id)?;
        let stride = if s.is_continuous() {
            4 * s.components
        } else {
            s.size.next_multiple_of(4)
        };
        gpu.vertex_bytes += (stride * s.count) as u64;
    }
    for id in indices {
        let s = src.stream(id)?;
        gpu.index_bytes += (s.size.max(2) * s.count) as u64;
    }
    Ok(())
}

#[derive(Serialize)]
struct ImageBudget {
    width: u32,
    height: u32,
    levels: usize,
    storage: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample: Option<Sample>,
    gpu_bytes: u64,
}

fn image_budget(data: &[u8], mipmaps: bool) -> Result<ImageBudget> {
    // Use the exchange decoders to validate the whole payload, including level
    // lengths and compression, rather than trusting dimensions in a file header.
    let image = texture::decode_image(data)?;
    let (w, h) = (image.w, image.h);
    let mut bytes = 0;
    if data.starts_with(b"\xabKTX") {
        let levels = word(data, 40)?.max(1);
        let basis = word(data, 12)? == 0;
        for level in 0..levels {
            bytes += if basis {
                // ETC1S/UASTC are interchange encodings; estimate BC7 after transcoding.
                let blocks = |n: u32| u64::from((n >> level).max(1).div_ceil(4));
                16 * blocks(w) * blocks(h)
            } else {
                // Validated uncompressedByteLength for the native GPU format (including BC).
                let start = 80 + 24 * level + 16;
                u64::from_le_bytes(data[start..start + 8].try_into().unwrap())
            };
        }
        let format = if basis { "basis_to_bc7" } else { "ktx2_native" };
        return Ok(ImageBudget {
            width: w,
            height: h,
            levels,
            storage: format,
            sample: None,
            gpu_bytes: bytes,
        });
    }
    let channels = if image.n == 1 { 1 } else { 4 };
    let stride = channels * image.kind.bytes() as u64;
    let levels = if mipmaps {
        w.max(h).ilog2() as usize + 1
    } else {
        1
    };
    for level in 0..levels {
        bytes += u64::from((w >> level).max(1)) * u64::from((h >> level).max(1)) * stride;
    }
    Ok(ImageBudget {
        width: w,
        height: h,
        levels,
        storage: if channels == 1 { "r" } else { "rgba" },
        sample: Some(image.kind),
        gpu_bytes: bytes,
    })
}

fn textures(
    src: &Source,
    metrics: &mut Metrics,
    gpu: &mut Gpu,
    mut decoded: Option<&mut [u64]>,
) -> Result<Vec<Value>> {
    let doc = &src.doc;
    let textures = list(doc, "textures")?;
    metrics.textures = textures.len();
    let mut images = BTreeMap::<usize, (bool, Vec<usize>)>::new();
    for (id, texture) in textures.iter().enumerate() {
        let source = texture["extensions"]
            .get("KHR_texture_basisu")
            .or_else(|| texture["extensions"].get("EXT_texture_webp"))
            .unwrap_or(texture);
        let image = field(source, "source")?;
        let mipmaps = if let Some(sampler) = texture.get("sampler") {
            let sampler = &doc["samplers"][number(sampler, "sampler")?];
            match sampler.get("minFilter").map(Value::as_u64) {
                None | Some(Some(9984..=9987)) => true,
                Some(Some(9728 | 9729)) => false,
                _ => return Err(error(format!("texture {id}: invalid sampler minFilter"))),
            }
        } else {
            true
        };
        let (mips, bindings) = images.entry(image).or_default();
        *mips |= mipmaps;
        bindings.push(id);
    }
    let mut dimensions = Vec::with_capacity(images.len());
    // The target validates the complete container, even fallback and unused
    // images. Share the decode with the independent Mandrel GPU estimate.
    if let Some(sizes) = &decoded {
        for id in 0..sizes.len() {
            images.entry(id).or_default();
        }
    }
    for (image, (mips, bindings)) in images {
        let view = &doc["bufferViews"][field(&doc["images"][image], "bufferView")?];
        let data = slice(src.payload(), offset(view)?, field(view, "byteLength")?)?;
        let budget = image_budget(data, mips).map_err(|mut e| {
            e.message = format!("embedded image {image}: {}", e.message);
            e
        })?;
        if let Some(sizes) = &mut decoded {
            // The engine expands the base level to RGBA8 or RGBA32F,
            // including 16-bit PNGs. Supported KTX2 decodes to RGBA8.
            let stride = match budget.sample {
                Some(Sample::Unorm8) | None => 4,
                Some(_) => 16,
            };
            sizes[image] = u64::from(budget.width) * u64::from(budget.height) * stride;
            if bindings.is_empty() {
                continue;
            }
        }
        metrics.max_texture_width = metrics.max_texture_width.max(budget.width);
        metrics.max_texture_height = metrics.max_texture_height.max(budget.height);
        gpu.texture_bytes += budget.gpu_bytes;
        let mut info = json!(budget);
        info["image"] = json!(image);
        info["textures"] = json!(bindings);
        dimensions.push(info);
    }
    metrics.max_texture_dimension = metrics.max_texture_width.max(metrics.max_texture_height);
    Ok(dimensions)
}

pub(super) fn inspect(src: &Source, options: &Value) -> Result<Value> {
    measure(src, options, None)
}

fn measure(src: &Source, options: &Value, decoded: Option<&mut [u64]>) -> Result<Value> {
    let limits = options
        .as_object()
        .ok_or_else(|| error("runtime budget must be an object of integer maxima"))?;
    if !limits.is_empty() {
        let keys = json!(Metrics::default());
        for (name, value) in limits {
            if keys.get(name).is_none() {
                return Err(error(format!("unknown runtime budget metric {name}")));
            }
            if !value.is_u64() {
                return Err(error(format!(
                    "runtime budget {name}: expected a nonnegative integer maximum"
                )));
            }
        }
    }
    let mut metrics = Metrics {
        material_slots: list(&src.doc, "materials")?.len(),
        ..Metrics::default()
    };
    let mut gpu = Gpu::default();
    geometry(src, &mut metrics, &mut gpu)?;
    let dimensions = textures(src, &mut metrics, &mut gpu, decoded)?;
    for bytes in [
        gpu.vertex_bytes,
        gpu.index_bytes,
        gpu.transform_bytes,
        gpu.joint_palette_bytes,
        gpu.morph_weight_bytes,
        gpu.texture_bytes,
    ] {
        accumulate(&mut metrics.gpu_bytes, bytes, 1)?;
    }
    let metrics = serde_json::to_value(metrics).map_err(error)?;
    let mut violations = Vec::new();
    for (name, value) in limits {
        let actual = metrics[name].as_u64().unwrap();
        let limit = value.as_u64().unwrap();
        if actual > limit {
            violations.push(json!({"metric":name,"actual":actual,"limit":limit}));
        }
    }
    let mut report = json!({"gpu_breakdown":gpu,"passed":violations.is_empty()});
    report["metrics"] = metrics;
    report["texture_dimensions"] = Value::Array(dimensions);
    report["violations"] = Value::Array(violations);
    Ok(report)
}
